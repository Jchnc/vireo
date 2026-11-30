//! `vireo.languages` and `vireo.diagnostics`, and the call of a provider.
//!
//! A provider is a function the interface asks through [`provide`]: it gets the document and
//! the place or range in question, and answers by returning a value, by calling the `reply` it
//! is given, or, when it waits for something with `vireo.await`, by returning after it. What
//! it answers is read by [`Provided::parse`], so the interface only sees checked values.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use mlua::{Error, Function, Lua, Result, Table, Value};
use ropey::Rope;
use serde_json::Value as Json;

use super::convert::{lua_to_json, position_to_lua};
use super::{Env, Registry};
use crate::host::Request;
use crate::languages::{
    Document, Provided, ProviderInfo, ProviderKind, ProviderRequest, Query, Selector,
    TIMEOUT_RANGE_MS, parse_diagnostics,
};
use crate::snapshot::Position;

/// Largest document `ctx.doc.text()` returns; `line` reads any size.
const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;

/// Most diagnostics one `set` may hold.
const MAX_DIAGNOSTICS: usize = 5_000;

/// The longest name of a diagnostics collection.
const MAX_NAME_CHARS: usize = 64;

/// The longest word `ctx.word` holds.
const MAX_WORD_CHARS: usize = 128;

/// The pause before an inline completion is asked for after typing, unless `delay_ms` says
/// another.
const DEFAULT_DELAY: Duration = Duration::from_millis(250);

/// A question for a provider, with where to send the answer.
pub(crate) struct ProvideJob {
    /// The provider, by the id it was registered under.
    pub provider: u64,
    /// What it provides.
    pub kind: ProviderKind,
    /// What it is asked.
    pub request: ProviderRequest,
    /// When the answer stops being wanted.
    pub deadline_at: Instant,
    /// Where the answer goes.
    pub reply: oneshot::Sender<std::result::Result<Provided, String>>,
}

fn strings(value: Value, what: &str) -> Result<Vec<String>> {
    let wrong = || Error::runtime(format!("{what} must be text or a list of text"));
    match value {
        Value::Nil => Ok(Vec::new()),
        Value::String(text) => Ok(vec![text.to_str()?.to_owned()]),
        Value::Table(list) => list
            .sequence_values::<String>()
            .collect::<Result<Vec<_>>>()
            .map_err(|_| wrong()),
        _ => Err(wrong()),
    }
}

/// A selector as a script writes it: a language name, a list of names, or a table with
/// `languages` and `patterns`.
fn parse_selector(value: &Value) -> Result<Selector> {
    let (languages, patterns) = match value {
        Value::Table(table) if table.raw_len() == 0 => {
            for pair in table.pairs::<String, Value>() {
                let (key, _) = pair?;
                if !["languages", "patterns"].contains(&key.as_str()) {
                    return Err(Error::runtime(format!(
                        "unknown selector key `{key}`; expected `languages` or `patterns`"
                    )));
                }
            }
            (
                strings(table.get("languages")?, "`languages`")?,
                strings(table.get("patterns")?, "`patterns`")?,
            )
        }
        other => (strings(other.clone(), "a selector")?, Vec::new()),
    };
    Selector::new(&languages, &patterns).map_err(Error::runtime)
}

/// What `options` of a registration says, checked against the kind.
struct Options {
    triggers: Vec<char>,
    deadline: Duration,
    typing: bool,
    delay: Duration,
}

fn parse_options(kind: ProviderKind, options: Option<Table>) -> Result<Options> {
    let mut parsed = Options {
        triggers: Vec::new(),
        deadline: kind.deadline(),
        typing: kind == ProviderKind::InlineCompletion,
        delay: DEFAULT_DELAY,
    };
    let Some(options) = options else {
        return Ok(parsed);
    };
    let allowed: &[&str] = match kind {
        ProviderKind::Completion | ProviderKind::SignatureHelp => &["triggers", "timeout_ms"],
        ProviderKind::InlineCompletion => &["trigger", "delay_ms", "timeout_ms"],
        _ => &["timeout_ms"],
    };
    for pair in options.pairs::<String, Value>() {
        let (key, value) = pair?;
        if !allowed.contains(&key.as_str()) {
            return Err(Error::runtime(format!(
                "unknown option `{key}` for register_{}; expected {}",
                kind.name(),
                allowed
                    .iter()
                    .map(|name| format!("`{name}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        match (key.as_str(), value) {
            ("triggers", value) => {
                for text in strings(value, "`triggers`")? {
                    let mut chars = text.chars();
                    match (chars.next(), chars.next()) {
                        (Some(c), None) => parsed.triggers.push(c),
                        _ => {
                            return Err(Error::runtime(
                                "`triggers` are single characters, such as \".\"",
                            ));
                        }
                    }
                }
            }
            ("trigger", Value::String(text)) => match &*text.to_str()? {
                "typing" => parsed.typing = true,
                "manual" => parsed.typing = false,
                _ => {
                    return Err(Error::runtime("`trigger` is \"typing\" or \"manual\""));
                }
            },
            ("trigger", _) => {
                return Err(Error::runtime("`trigger` is \"typing\" or \"manual\""));
            }
            ("delay_ms", value) => parsed.delay = millis(&value, "`delay_ms`", 0, 5_000)?,
            ("timeout_ms", value) => {
                let (least, most) = TIMEOUT_RANGE_MS;
                parsed.deadline = millis(&value, "`timeout_ms`", least, most)?;
            }
            _ => {}
        }
    }
    Ok(parsed)
}

fn millis(value: &Value, what: &str, least: u64, most: u64) -> Result<Duration> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the number is a whole number within range, checked first"
    )]
    let whole = match value {
        Value::Integer(number) => u64::try_from(*number).ok(),
        Value::Number(number) if number.fract() == 0.0 && (0.0..=1e9).contains(number) => {
            Some(*number as u64)
        }
        _ => None,
    };
    let millis = whole.ok_or_else(|| Error::runtime(format!("{what} must be a whole number")))?;
    Ok(Duration::from_millis(millis.clamp(least, most)))
}

fn register(lua: &Lua, env: &Env, providers: &Table, kind: ProviderKind) -> Result<Function> {
    let env = env.clone();
    let providers = providers.clone();
    lua.create_function(
        move |_, (selector, provider, options): (Value, Function, Option<Table>)| {
            let selector = parse_selector(&selector)?;
            let options = parse_options(kind, options)?;
            let id = env.context.token().id;
            providers.set(id, provider)?;
            env.context.shared.providers.add(
                ProviderInfo {
                    extension: env.context.id.clone(),
                    id,
                    kind,
                    triggers: options.triggers,
                    deadline: options.deadline,
                    typing: options.typing,
                    delay: options.delay,
                },
                selector,
            );
            env.context.send(Request::ProvidersChanged {
                extension: env.context.id.clone(),
            });
            Ok(())
        },
    )
}

/// `vireo.languages`: one `register_*` function for each kind of provider.
pub(super) fn languages_table(lua: &Lua, env: &Env, providers: &Table) -> Result<Table> {
    let table = lua.create_table()?;
    for kind in ProviderKind::ALL {
        table.set(
            format!("register_{}", kind.name()),
            register(lua, env, providers, kind)?,
        )?;
    }
    table.set_readonly(true);
    Ok(table)
}

/// The diagnostics collection a script made: `set` replaces the diagnostics of a file, `clear`
/// removes them.
fn collection(lua: &Lua, env: &Env, name: String) -> Result<Table> {
    let set = {
        let (env, name) = (env.clone(), name.clone());
        lua.create_function(move |_, (path, list): (String, Value)| {
            let json = match &list {
                Value::Nil => Json::Null,
                other => lua_to_json(other).map_err(Error::runtime)?,
            };
            let items = parse_diagnostics(&json).map_err(Error::runtime)?;
            if items.len() > MAX_DIAGNOSTICS {
                return Err(Error::runtime(format!(
                    "at most {MAX_DIAGNOSTICS} diagnostics can be set at once"
                )));
            }
            // The positions are of the text the script read: when that is the active editor, it
            // says which version, so that the interface can move them through later edits.
            let text = env
                .context
                .shared
                .editor()
                .filter(|snapshot| snapshot.file.as_deref() == Some(path.as_str()))
                .map(|snapshot| (snapshot.version, snapshot.text.clone()));
            env.context.send(Request::Diagnostics {
                extension: env.context.id.clone(),
                collection: name.clone(),
                file: path,
                text,
                items,
            });
            Ok(())
        })?
    };
    let clear = {
        let (env, name) = (env.clone(), name);
        lua.create_function(move |_, path: Option<String>| {
            env.context.send(Request::ClearDiagnostics {
                extension: env.context.id.clone(),
                collection: name.clone(),
                file: path,
            });
            Ok(())
        })?
    };
    let table = lua.create_table()?;
    table.set("set", set)?;
    table.set("clear", clear)?;
    table.set_readonly(true);
    Ok(table)
}

/// `vireo.diagnostics`.
pub(super) fn diagnostics_table(lua: &Lua, env: &Env) -> Result<Table> {
    let create = {
        let env = env.clone();
        lua.create_function(move |lua, name: String| {
            let valid = !name.trim().is_empty() && name.chars().count() <= MAX_NAME_CHARS;
            if !valid {
                return Err(Error::runtime(format!(
                    "a collection needs a name of 1 to {MAX_NAME_CHARS} characters"
                )));
            }
            collection(lua, &env, name)
        })?
    };
    let table = lua.create_table()?;
    table.set("create", create)?;
    table.set_readonly(true);
    Ok(table)
}

// ---- calling a provider ----

/// The character index of `position` in `rope`, clamped to the text.
fn char_at(rope: &Rope, position: Position) -> usize {
    let line = (position.line as usize).min(rope.len_lines().saturating_sub(1));
    let length = rope.line(line).len_chars();
    // A line break is not part of the line the script sees.
    let last = rope.line(line).chars().last();
    let visible = length - usize::from(matches!(last, Some('\n' | '\r')));
    rope.line_to_char(line) + (position.column as usize).min(visible)
}

/// The word that ends at `position`.
fn word_before(rope: &Rope, position: Position) -> String {
    let end = char_at(rope, position);
    let mut start = end;
    while start > 0
        && end - start < MAX_WORD_CHARS
        && (rope.char(start - 1).is_alphanumeric() || rope.char(start - 1) == '_')
    {
        start -= 1;
    }
    rope.slice(start..end).to_string()
}

/// The document as a script reads it: its facts, and functions that read its text.
fn document_table(lua: &Lua, document: &Document) -> Result<Table> {
    let table = lua.create_table()?;
    table.set("path", document.path.as_deref())?;
    table.set("language", document.language.as_deref())?;
    table.set("version", document.version)?;
    let text = {
        let rope = document.text.clone();
        lua.create_function(move |lua, (): ()| {
            if rope.len_bytes() > MAX_TEXT_BYTES {
                return Err(Error::runtime(
                    "the document is too large for `text`; read it with `line`",
                ));
            }
            lua.create_string(rope.to_string())
        })?
    };
    table.set("text", text)?;
    let line = {
        let rope = document.text.clone();
        lua.create_function(move |lua, number: i64| {
            let Some(index) = usize::try_from(number - 1)
                .ok()
                .filter(|index| *index < rope.len_lines())
            else {
                return Ok(Value::Nil);
            };
            let text = rope.line(index).to_string();
            let text = text.trim_end_matches(['\n', '\r']);
            lua.create_string(text).map(Value::String)
        })?
    };
    table.set("line", line)?;
    let count = {
        let lines = document.text.len_lines();
        lua.create_function(move |_, (): ()| Ok(lines))?
    };
    table.set("line_count", count)?;
    Ok(table)
}

fn range_table(lua: &Lua, from: Position, to: Position) -> Result<Table> {
    let table = lua.create_table_with_capacity(0, 2)?;
    table.set("from", position_to_lua(lua, from)?)?;
    table.set("to", position_to_lua(lua, to)?)?;
    Ok(table)
}

/// `ctx`, what a provider is called with.
fn context_table(lua: &Lua, request: &ProviderRequest) -> Result<Table> {
    let ctx = lua.create_table()?;
    ctx.set("doc", document_table(lua, &request.document)?)?;
    let rope = &request.document.text;
    match &request.query {
        Query::Document => {}
        Query::Position(position) => ctx.set("position", position_to_lua(lua, *position)?)?,
        Query::Completion { position, trigger } => {
            ctx.set("position", position_to_lua(lua, *position)?)?;
            ctx.set("trigger", trigger.map(String::from))?;
            ctx.set("word", word_before(rope, *position))?;
        }
        Query::Range { from, to } => ctx.set("range", range_table(lua, *from, *to)?)?,
        Query::Inline {
            position,
            automatic,
        } => {
            ctx.set("position", position_to_lua(lua, *position)?)?;
            ctx.set("automatic", *automatic)?;
        }
    }
    if let Some((tab_size, insert_spaces)) = request.indentation {
        let options = lua.create_table()?;
        options.set("tab_size", tab_size)?;
        options.set("insert_spaces", insert_spaces)?;
        ctx.set("options", options)?;
    }
    Ok(ctx)
}

/// Where the answer of one call goes, once.
struct Slot {
    kind: ProviderKind,
    reply: Mutex<Option<oneshot::Sender<std::result::Result<Provided, String>>>>,
    /// Whether the provider's function is still running on the first stretch of its call.
    running: AtomicBool,
}

impl Slot {
    fn send(&self, answer: std::result::Result<Provided, String>) {
        let sender = self
            .reply
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(sender) = sender {
            // The interface may have stopped waiting; nothing to do about that.
            let _ = sender.send(answer);
        }
    }

    fn answered(&self) -> bool {
        self.reply
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none()
    }

    fn answer(&self, value: &Value) {
        let parsed = match value {
            Value::Nil => Ok(Json::Null),
            other => lua_to_json(other),
        }
        .and_then(|json| Provided::parse(self.kind, &json));
        self.send(parsed);
    }
}

/// Asks a provider, and arranges for its answer to be sent to the job's `reply`. Returns once
/// the function has run as far as it goes without waiting; what it waits for is answered by
/// later jobs of the extension's thread.
///
/// The number of questions the script has asked tells whether the function started something
/// that will answer later.
pub(crate) fn provide(lua: &Lua, registry: &Registry, job: ProvideJob) -> Result<()> {
    let questions = || registry.context.questions();
    let ProvideJob {
        provider,
        kind,
        request,
        reply,
        ..
    } = job;
    let Some(function) = registry
        .language_providers
        .get::<Option<Function>>(provider)?
    else {
        let _ = reply.send(Err("the provider is no longer registered".to_owned()));
        return Ok(());
    };
    let slot = Arc::new(Slot {
        kind,
        reply: Mutex::new(Some(reply)),
        running: AtomicBool::new(true),
    });
    let context = context_table(lua, &request)?;
    let answer = {
        let slot = Arc::clone(&slot);
        lua.create_function(move |_, value: Value| {
            slot.answer(&value);
            Ok(())
        })?
    };
    let finish = {
        let slot = Arc::clone(&slot);
        lua.create_function(move |_, value: Value| {
            // A provider that returned nothing may be waiting for a callback; one that ended
            // after waiting, and has no answer, has nothing to offer.
            if !value.is_nil() || !slot.running.load(Ordering::Relaxed) {
                slot.answer(&value);
            }
            Ok(())
        })?
    };
    let fail = {
        let slot = Arc::clone(&slot);
        lua.create_function(move |_, message: String| {
            slot.send(Err(message));
            Ok(())
        })?
    };
    let before = questions();
    let outcome = registry
        .provide
        .call::<()>((function, context, answer, finish, fail));
    slot.running.store(false, Ordering::Relaxed);
    // What went wrong in the provider is for its author to read where the answer is read,
    // not a notice for every question; an error here is the time running out under the
    // provider's own handler.
    if let Err(error) = outcome {
        slot.send(Err(crate::worker::describe(&error)));
        return Ok(());
    }
    if !slot.answered() && questions() == before {
        slot.answer(&Value::Nil);
    }
    Ok(())
}
