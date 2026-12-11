//! The `vireo` global and the sandboxed `require` that scripts see.
//!
//! Every function that has to wait for the interface or for the disk takes a
//! callback as its last argument and calls it with `(value, error)` later,
//! on the extension's own thread. [`PRELUDE`] adds `vireo.async` and
//! `vireo.await`, which turn a chain of callbacks into straight-line code.

mod access;
mod callbacks;
mod convert;
mod debug;
mod editor;
mod explorer;
mod extensions;
mod files;
mod git;
mod json;
mod languages;
mod net;
mod storage;
mod terminals;
mod testing;
mod timers;
mod window;
mod workspace;

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use mlua::{Error, Function, Lua, Result, Table, Value, Variadic};
use serde_json::Value as Json;

pub(crate) use self::callbacks::{Env, listener, take_callback};
pub(crate) use self::convert::{json_to_lua, lua_to_json};
pub(crate) use self::debug::{
    ConfigJob, Resolution, event_name as debug_event_name, event_table as debug_event_table,
    resolve as resolve_debug_config,
};
pub(crate) use self::extensions::{Call, Pending, serve as serve_call};
pub(crate) use self::files::{Watch, kind_name};
pub(crate) use self::languages::{ProvideJob, provide};
pub(crate) use self::testing::serve as serve_test;
pub(crate) use self::timers::Timers;
use crate::contributions::Permission;
use crate::host::{EventKind, Interest, Request, RequestSink, Token};
use crate::manifest::Manifest;
use crate::profile::Profiler;
use crate::snapshot::Shared;
use crate::ui::{self, ViewRuntime};
use crate::worker::{Job, WorkerSpec};

/// Largest script or module file a VM will compile.
const MAX_SOURCE_BYTES: u64 = 4 * 1024 * 1024;

/// `vireo.async` and `vireo.await`, written in Luau: the one place a
/// coroutine is needed, so it lives here rather than in every extension.
const PRELUDE: &str = r##"
-- Runs of `call` that wait for their function to finish: thread -> done(ok, result).
local completions = {}

local function step(thread, ...)
	local ok, result = coroutine.resume(thread, ...)
	local done = completions[thread]
	if not ok then
		completions[thread] = nil
		if done then
			done(false, tostring(result))
			return
		end
		error(result, 0)
	end
	if done and coroutine.status(thread) == "dead" then
		completions[thread] = nil
		done(true, result)
	end
end

local function async(fn, ...)
	step(coroutine.create(fn), ...)
end

-- Runs `fn` as `vireo.async` does and tells `done(ok, result)` how it ended: when it returns,
-- or when it fails, however many callbacks it waited for in between.
local function call(fn, done, ...)
	local thread = coroutine.create(fn)
	completions[thread] = done
	step(thread, ...)
end

local function await(start, ...)
	if not coroutine.isyieldable() then
		error("vireo.await must be called inside vireo.async", 2)
	end
	local thread = coroutine.running()
	local count = select("#", ...)
	local args = { ... }
	args[count + 1] = function(...)
		step(thread, ...)
	end
	start(table.unpack(args, 1, count + 1))
	return coroutine.yield()
end

-- Runs a provider so that it may wait with `await`: what it returns, or the error it raises,
-- is its answer. Not part of the API scripts see.
local function provide(fn, ctx, reply, finish, fail)
	call(fn, function(ok, result)
		if ok then
			finish(result)
		else
			fail(result)
		end
	end, ctx, reply)
end

return async, await, call, provide
"##;

/// Everything the Lua-facing functions need to know about their extension.
pub(crate) struct ApiContext {
    pub id: String,
    pub name: String,
    pub version: String,
    pub declared_commands: HashSet<String>,
    pub declared_views: HashSet<String>,
    pub declared_pages: HashSet<String>,
    pub dir: PathBuf,
    pub sink: RequestSink,
    pub manifest: Manifest,
    pub shared: Arc<Shared>,
    /// What the monitor keeps of the extension.
    pub profiler: Arc<Profiler>,
    /// The queue of the thread the VM runs on, which answers go through.
    pub jobs: Sender<Job>,
    /// The requests of this extension that are running on threads of their own.
    pub in_flight: Arc<AtomicUsize>,
    /// The calls of this extension to others that have not run yet.
    pub calls: Arc<Pending>,
    next_question: AtomicU64,
}

impl ApiContext {
    pub(crate) fn new(spec: &WorkerSpec) -> Self {
        let manifest = &spec.extension.manifest;
        Self {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            declared_commands: manifest.commands.iter().map(|c| c.id.clone()).collect(),
            declared_views: manifest.views.iter().map(|v| v.id.clone()).collect(),
            declared_pages: manifest.pages.iter().map(|p| p.id.clone()).collect(),
            dir: spec.extension.dir.clone(),
            sink: Arc::clone(&spec.sink),
            manifest: manifest.clone(),
            shared: Arc::clone(&spec.shared),
            profiler: Arc::clone(&spec.profiler),
            jobs: spec.jobs.clone(),
            in_flight: Arc::new(AtomicUsize::new(0)),
            calls: Arc::default(),
            next_question: AtomicU64::new(1),
        }
    }

    pub(crate) fn send(&self, request: Request) {
        (self.sink)(request);
    }

    fn permitted(&self, permission: Permission) -> bool {
        self.manifest.has_permission(permission)
    }

    fn token(&self) -> Token {
        Token {
            extension: self.id.clone(),
            id: self.next_question.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// How many questions the script has asked so far; a call that raised it may be answered
    /// later.
    pub(crate) fn questions(&self) -> u64 {
        self.next_question.load(Ordering::Relaxed)
    }
}

/// Script-side state the worker reads when it dispatches jobs.
pub(crate) struct Registry {
    /// Command id → handler.
    pub commands: Table,
    /// Event name → list of handlers.
    pub handlers: Table,
    /// The views the script registered.
    pub views: ViewRuntime,
    /// Question id → callback waiting for its answer.
    pub pending: Table,
    /// Id → what answers an event that comes more than once: timers, terminals, progress
    /// notices.
    pub listeners: Table,
    /// Watch id → globs of the files it hears about.
    pub watches: Arc<Mutex<Vec<(u64, Watch)>>>,
    /// The table of functions the script exports to other extensions.
    pub exports: Table,
    /// Test provider id → the provider's table of functions.
    pub providers: Table,
    /// Debugger type → the function that fills in its configurations.
    pub debug_providers: Table,
    /// Debug event name → list of handlers.
    pub debug_handlers: Table,
    /// `vireo.call`, which runs a function as `vireo.async` does and says how it ended.
    pub runner: Function,
    /// What keeps the clock for `vireo.set_timeout` and `vireo.set_interval`.
    pub timers: Arc<Timers>,
    /// Provider id → the function registered with `vireo.languages`.
    pub language_providers: Table,
    /// Runs a language provider; see [`PRELUDE`].
    pub provide: Function,
    /// What the script's functions know about their extension.
    pub context: Arc<ApiContext>,
}

/// The value of a setting: what people set when it is valid, else the default
/// from the manifest. `None` when the manifest declares no such setting.
pub(crate) fn setting_value(shared: &Shared, manifest: &Manifest, key: &str) -> Option<Json> {
    let setting = manifest
        .settings
        .iter()
        .find(|setting| setting.key == key)?;
    Some(
        shared
            .setting(&manifest.id, key)
            .filter(|value| setting.accepts(value))
            .unwrap_or_else(|| setting.default_value()),
    )
}

/// Builds the global environment: `vireo`, `print`, `require`, and removes
/// everything that could reach outside the VM. Must run before
/// `Lua::sandbox`, which freezes the globals.
pub(crate) fn install(
    lua: &Lua,
    context: &Arc<ApiContext>,
    interest: &Arc<Interest>,
) -> Result<Registry> {
    let globals = lua.globals();
    let tostring: Function = globals.get("tostring")?;

    // `loadstring` is added by mlua, `debug` can inspect and patch other
    // functions' internals; neither is needed by extensions.
    globals.set("loadstring", Value::Nil)?;
    globals.set("debug", Value::Nil)?;

    let log = print_function(lua, context.id.clone(), tostring)?;
    globals.set("print", log.clone())?;

    let (run_async, run_await, runner, run_provider): (Function, Function, Function, Function) =
        lua.load(PRELUDE).eval()?;
    let registry = Registry {
        commands: lua.create_table()?,
        handlers: lua.create_table()?,
        views: ViewRuntime::new(
            &context.id,
            (
                context.declared_views.clone(),
                context.declared_pages.clone(),
            ),
            Arc::clone(&context.shared),
            Arc::clone(&context.sink),
        ),
        pending: lua.create_table()?,
        listeners: lua.create_table()?,
        watches: Arc::default(),
        exports: lua.create_table()?,
        providers: lua.create_table()?,
        debug_providers: lua.create_table()?,
        debug_handlers: debug::handler_tables(lua)?,
        runner,
        timers: Arc::new(Timers::new(context.jobs.clone())),
        language_providers: lua.create_table()?,
        provide: run_provider,
        context: Arc::clone(context),
    };
    for kind in EventKind::ALL {
        registry.handlers.set(kind.name(), lua.create_table()?)?;
    }
    registry.handlers.set("setting", lua.create_table()?)?;
    let env = Env::new(context, &registry.pending, &registry.listeners);

    let vireo = lua.create_table()?;
    vireo.set("log", log)?;
    vireo.set("async", run_async)?;
    vireo.set("await", run_await)?;
    vireo.set("extension", extension_table(lua, context)?)?;
    vireo.set(
        "commands",
        commands_table(lua, context, &registry.commands)?,
    )?;
    vireo.set("window", window::window_table(lua, &env)?)?;
    vireo.set(
        "clipboard",
        window::clipboard_table(lua, &env, context.permitted(Permission::ClipboardRead))?,
    )?;
    vireo.set("editor", editor::editor_table(lua, &env)?)?;
    vireo.set(
        "decorations",
        editor::decorations_table(lua, &env, &registry.views)?,
    )?;
    vireo.set(
        "languages",
        languages::languages_table(lua, &env, &registry.language_providers)?,
    )?;
    vireo.set("diagnostics", languages::diagnostics_table(lua, &env)?)?;
    vireo.set(
        "workspace",
        workspace::workspace_table(lua, &env, &registry, interest)?,
    )?;
    vireo.set("explorer", explorer::explorer_table(lua, &env)?)?;
    vireo.set("git", git::git_table(lua, &env)?)?;
    vireo.set("testing", testing::testing_table(lua, &env, &registry)?)?;
    vireo.set("debug", debug::debug_table(lua, &env, &registry)?)?;
    vireo.set(
        "extensions",
        extensions::extensions_table(lua, &env, &registry)?,
    )?;
    timers::install(lua, &env, &registry.timers, &vireo)?;
    vireo.set("settings", settings_table(lua, context)?)?;
    vireo.set("storage", storage::storage_table(lua, &env)?)?;
    vireo.set("json", json::json_table(lua)?)?;
    vireo.set("ui", ui::ui_table(lua)?)?;
    vireo.set("views", ui::views_table(lua, &registry.views)?)?;
    vireo.set("pages", ui::pages_table(lua, &registry.views)?)?;
    if context.permitted(Permission::Webview) {
        vireo.set("webview", ui::webview_table(lua, &registry.views)?)?;
    }
    vireo.set("on", on_function(lua, &registry.handlers, interest)?)?;
    if context.permitted(Permission::Network) {
        vireo.set("http", net::http_table(lua, &env)?)?;
    }
    if context.permitted(Permission::Process) {
        vireo.set("process", net::process_table(lua, &env)?)?;
        vireo.set("terminals", terminals::terminals_table(lua, &env)?)?;
        vireo.set("tasks", terminals::tasks_table(lua, &env)?)?;
    }
    vireo.set_readonly(true);
    globals.set("vireo", vireo)?;

    globals.set("require", require_function(lua, context)?)?;
    Ok(registry)
}

/// `print` and `vireo.log`: the arguments as one line of the log, under the extension's id.
fn print_function(lua: &Lua, id: String, tostring: Function) -> Result<Function> {
    lua.create_function(move |_, args: Variadic<Value>| {
        let mut line = String::new();
        for (index, value) in args.into_iter().enumerate() {
            if index > 0 {
                line.push(' ');
            }
            line.push_str(&tostring.call::<String>(value)?);
        }
        tracing::info!("[{id}] {line}");
        Ok(())
    })
}

fn extension_table(lua: &Lua, context: &ApiContext) -> Result<Table> {
    let table = lua.create_table()?;
    table.set("id", context.id.as_str())?;
    table.set("name", context.name.as_str())?;
    table.set("version", context.version.as_str())?;
    table.set_readonly(true);
    Ok(table)
}

fn commands_table(lua: &Lua, context: &Arc<ApiContext>, registry: &Table) -> Result<Table> {
    let register = {
        let context = Arc::clone(context);
        let registry = registry.clone();
        lua.create_function(move |_, (id, handler): (String, Function)| {
            if !context.declared_commands.contains(&id) {
                return Err(Error::runtime(format!(
                    "command `{id}` is not declared in extension.toml"
                )));
            }
            if registry.contains_key(id.as_str())? {
                return Err(Error::runtime(format!(
                    "command `{id}` is already registered"
                )));
            }
            registry.set(id, handler)
        })?
    };
    let run = {
        let context = Arc::clone(context);
        lua.create_function(move |_, id: String| {
            context.send(Request::RunCommand {
                extension: context.id.clone(),
                id,
            });
            Ok(())
        })?
    };
    let table = lua.create_table()?;
    table.set("register", register)?;
    table.set("run", run)?;
    table.set_readonly(true);
    Ok(table)
}

fn settings_table(lua: &Lua, context: &Arc<ApiContext>) -> Result<Table> {
    let context = Arc::clone(context);
    let get = lua.create_function(move |lua, key: String| {
        let value = setting_value(&context.shared, &context.manifest, &key)
            .ok_or_else(|| Error::runtime(format!("setting `{key}` is not declared")))?;
        json_to_lua(lua, &value)
    })?;
    let table = lua.create_table()?;
    table.set("get", get)?;
    table.set_readonly(true);
    Ok(table)
}

fn on_function(lua: &Lua, handlers: &Table, interest: &Arc<Interest>) -> Result<Function> {
    let handlers = handlers.clone();
    let interest = Arc::clone(interest);
    lua.create_function(move |_, (event, handler): (String, Function)| {
        let kind = EventKind::parse(&event);
        if kind.is_none() && event != "setting" {
            return Err(Error::runtime(format!(
                "unknown event `{event}`; expected \"open\", \"save\", \"change\", \
                 \"active_editor\", \"selection\", \"folders\" or \"setting\""
            )));
        }
        if let Some(kind) = kind {
            interest.subscribe(kind);
        }
        handlers.get::<Table>(event.as_str())?.push(handler)
    })
}

/// `require("name")` loads `name.luau` or `name/init.luau` from the extension
/// folder, runs it once and caches its result.
fn require_function(lua: &Lua, context: &Arc<ApiContext>) -> Result<Function> {
    let context = Arc::clone(context);
    let cache = lua.create_table()?;
    // Marks modules that are still running so a cycle fails instead of recursing.
    let loading = lua.create_table()?;
    lua.create_function(move |lua, name: String| {
        let (key, path) = resolve_module(&context.dir, &name)?;
        if let Some(value) = cache.get::<Option<Value>>(key.as_str())? {
            return Ok(value);
        }
        if loading.contains_key(key.as_str())? {
            return Err(Error::runtime(format!("cyclic require of `{name}`")));
        }
        let source = read_source(&path)?;
        loading.set(key.as_str(), true)?;
        let result = lua
            .load(source)
            .set_name(format!("={}/{key}.luau", context.id))
            .call::<Value>(());
        loading.set(key.as_str(), Value::Nil)?;
        let value = match result? {
            Value::Nil => Value::Boolean(true),
            value => value,
        };
        cache.set(key, value.clone())?;
        Ok(value)
    })
}

fn read_source(path: &Path) -> Result<Vec<u8>> {
    let too_large = || Error::runtime(format!("`{}` is too large", path.display()));
    let size = fs::metadata(path).map_err(Error::external)?.len();
    if size > MAX_SOURCE_BYTES {
        return Err(too_large());
    }
    fs::read(path).map_err(Error::external)
}

/// Maps a module name to its normalized key and file, refusing anything that
/// is not a plain relative path or that resolves outside `dir` (symlinks).
fn resolve_module(dir: &Path, name: &str) -> Result<(String, PathBuf)> {
    let trimmed = name.strip_prefix("./").unwrap_or(name);
    let trimmed = trimmed.strip_suffix(".luau").unwrap_or(trimmed);
    let plain = !trimmed.is_empty()
        && !trimmed.contains(['\\', ':'])
        && trimmed
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && Path::new(trimmed)
            .components()
            .all(|component| matches!(component, Component::Normal(_)));
    if !plain {
        return Err(Error::runtime(format!(
            "module `{name}` must be a relative name inside the extension folder"
        )));
    }

    let root = fs::canonicalize(dir).map_err(Error::external)?;
    let candidates = [
        dir.join(format!("{trimmed}.luau")),
        dir.join(trimmed).join("init.luau"),
    ];
    for candidate in candidates {
        let Ok(resolved) = fs::canonicalize(&candidate) else {
            continue;
        };
        if !resolved.starts_with(&root) {
            return Err(Error::runtime(format!(
                "module `{name}` resolves outside the extension folder"
            )));
        }
        if resolved.is_file() {
            return Ok((trimmed.to_owned(), resolved));
        }
    }
    Err(Error::runtime(format!("module `{name}` not found")))
}
