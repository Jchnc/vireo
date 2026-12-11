//! `vireo.window` and `vireo.clipboard`: what a script shows or asks.

use mlua::{Error, Function, Lua, Result, Table, Value};

use super::Env;
use super::convert::options_and_callback;
use crate::host::{Level, PickItem, Request};

/// Most buttons a message offers and most choices a pick lists.
const MAX_ACTIONS: usize = 4;
const MAX_CHOICES: usize = 10_000;

fn level_of(name: &str) -> Result<Level> {
    match name {
        "info" => Ok(Level::Info),
        "warning" => Ok(Level::Warning),
        "error" => Ok(Level::Error),
        other => Err(Error::runtime(format!(
            "invalid level `{other}`; expected \"info\", \"warning\" or \"error\""
        ))),
    }
}

pub(super) fn window_table(lua: &Lua, env: &Env) -> Result<Table> {
    let table = lua.create_table()?;
    table.set("show_message", show_message(lua, env)?)?;
    table.set("set_status", set_status(lua, env)?)?;
    table.set("pick", pick(lua, env)?)?;
    table.set("input", input(lua, env)?)?;
    table.set("progress", progress(lua, env)?)?;
    table.set_readonly(true);
    Ok(table)
}

/// `progress{ title, cancellable, on_cancel }`: shows a notice of work that goes on and returns
/// its handle, `{ update(self, { detail, fraction }), done(self) }`. `fraction` is from 0 to 1;
/// without one the notice only says that work goes on. A `cancellable` notice has a Cancel button
/// and calls `on_cancel` when it is pressed; the script then ends its work and calls `done`.
fn progress(lua: &Lua, env: &Env) -> Result<Function> {
    let env = env.clone();
    lua.create_function(move |lua, options: Table| {
        let title: String = options
            .get::<Option<String>>("title")?
            .filter(|title| !title.trim().is_empty())
            .ok_or_else(|| Error::runtime("`progress` needs a `title`"))?;
        let cancellable = options.get::<Option<bool>>("cancellable")?.unwrap_or(false);
        let on_cancel: Option<Function> = options.get("on_cancel")?;
        if cancellable && on_cancel.is_none() {
            return Err(Error::runtime(
                "a `cancellable` progress needs an `on_cancel` function",
            ));
        }
        let id = env.listen(on_cancel.map_or(Value::Nil, Value::Function))?;
        let send = {
            let env = env.clone();
            move |title: String, detail, percent, done: bool| {
                env.context.send(Request::Progress {
                    extension: env.context.id.clone(),
                    id,
                    title,
                    detail,
                    percent,
                    cancellable,
                    done,
                });
            }
        };
        send(title.clone(), None, None, false);
        let update = {
            let send = send.clone();
            lua.create_function(move |_, (_, fields): (Value, Table)| {
                let detail: Option<String> = fields.get("detail")?;
                let fraction = fields
                    .get::<Option<f64>>("fraction")?
                    .filter(|fraction| fraction.is_finite())
                    .map(|fraction| fraction.clamp(0.0, 1.0));
                let title = fields
                    .get::<Option<String>>("title")?
                    .unwrap_or_else(|| title.clone());
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "a fraction between 0 and 1 as a percent"
                )]
                send(
                    title,
                    detail,
                    fraction.map(|fraction| (fraction * 100.0).round() as u8),
                    false,
                );
                Ok(())
            })?
        };
        let done = {
            let env = env.clone();
            lua.create_function(move |_, _: Value| {
                send(String::new(), None, None, true);
                env.forget(id)
            })?
        };
        let handle = lua.create_table()?;
        handle.set("update", update)?;
        handle.set("done", done)?;
        handle.set_readonly(true);
        Ok(handle)
    })
}

/// `show_message(text, options?, callback?)`: `options` is a level name or
/// `{ level = .., actions = { "Open", "Later" } }`.
fn show_message(lua: &Lua, env: &Env) -> Result<Function> {
    let env = env.clone();
    lua.create_function(
        move |lua, (text, options, callback): (String, Value, Option<Function>)| {
            let (options, callback) = options_and_callback(options, callback);
            let (level, actions) = match options {
                Value::Nil => (Level::Info, Vec::new()),
                Value::String(name) => (level_of(&name.to_str()?)?, Vec::new()),
                Value::Table(options) => {
                    let level = options.get::<Option<String>>("level")?;
                    let actions = options
                        .get::<Option<Vec<String>>>("actions")?
                        .unwrap_or_default();
                    (level.as_deref().map_or(Ok(Level::Info), level_of)?, actions)
                }
                _ => return Err(Error::runtime("options must be a level name or a table")),
            };
            if actions.len() > MAX_ACTIONS {
                return Err(Error::runtime(format!(
                    "a message offers at most {MAX_ACTIONS} actions"
                )));
            }
            let token = callback
                .map(|callback| env.ask(lua, callback, true))
                .transpose()?;
            env.context.send(Request::ShowMessage {
                extension: env.context.id.clone(),
                level,
                text,
                actions,
                token,
            });
            Ok(())
        },
    )
}

/// `set_status(key, text | { text, icon, tooltip } | nil)`.
fn set_status(lua: &Lua, env: &Env) -> Result<Function> {
    let env = env.clone();
    lua.create_function(move |_, (key, spec): (String, Value)| {
        let (text, icon, tooltip) = match spec {
            Value::Nil => (None, None, None),
            Value::String(text) => (Some(text.to_str()?.to_owned()), None, None),
            Value::Table(spec) => (
                Some(spec.get::<Option<String>>("text")?.unwrap_or_default()),
                spec.get("icon")?,
                spec.get("tooltip")?,
            ),
            _ => {
                return Err(Error::runtime(
                    "the status must be text, a table or nil to remove the item",
                ));
            }
        };
        env.context.send(Request::SetStatus {
            extension: env.context.id.clone(),
            key,
            text,
            icon,
            tooltip,
        });
        Ok(())
    })
}

/// `pick(items, options?, callback)`: items are strings or
/// `{ label, detail }`; `options` is `{ placeholder }`. The callback gets
/// the number of the choice, or nil when dismissed.
fn pick(lua: &Lua, env: &Env) -> Result<Function> {
    let env = env.clone();
    lua.create_function(
        move |lua, (items, options, callback): (Table, Value, Option<Function>)| {
            let (options, callback) = options_and_callback(options, callback);
            let callback = callback
                .ok_or_else(|| Error::runtime("`pick` needs a callback to receive the choice"))?;
            let mut choices = Vec::new();
            for item in items.sequence_values::<Value>() {
                if choices.len() == MAX_CHOICES {
                    return Err(Error::runtime(format!(
                        "a pick lists at most {MAX_CHOICES} choices"
                    )));
                }
                choices.push(match item? {
                    Value::String(label) => PickItem {
                        label: label.to_str()?.to_owned(),
                        detail: None,
                    },
                    Value::Table(item) => PickItem {
                        label: item.get("label")?,
                        detail: item.get("detail")?,
                    },
                    _ => {
                        return Err(Error::runtime(
                            "choices are strings or tables with a `label`",
                        ));
                    }
                });
            }
            let placeholder = match options {
                Value::Table(options) => options.get("placeholder")?,
                _ => None,
            };
            let token = env.ask(lua, callback, true)?;
            env.context.send(Request::Pick {
                extension: env.context.id.clone(),
                items: choices,
                placeholder,
                token,
            });
            Ok(())
        },
    )
}

/// `input(options?, callback)`: `options` is `{ prompt, placeholder, value }`.
/// The callback gets the text, or nil when dismissed.
fn input(lua: &Lua, env: &Env) -> Result<Function> {
    let env = env.clone();
    lua.create_function(move |lua, (options, callback): (Value, Option<Function>)| {
        let (options, callback) = options_and_callback(options, callback);
        let callback = callback
            .ok_or_else(|| Error::runtime("`input` needs a callback to receive the text"))?;
        let (prompt, placeholder, value) = match options {
            Value::Table(options) => (
                options.get("prompt")?,
                options.get("placeholder")?,
                options.get::<Option<String>>("value")?.unwrap_or_default(),
            ),
            _ => (None, None, String::new()),
        };
        let token = env.ask(lua, callback, false)?;
        env.context.send(Request::Input {
            extension: env.context.id.clone(),
            prompt,
            placeholder,
            value,
            token,
        });
        Ok(())
    })
}

/// `vireo.clipboard`. Reading is there only for an extension that may (`clipboard:read`): what
/// is on the clipboard is often a password or a token that was copied from somewhere else.
pub(super) fn clipboard_table(lua: &Lua, env: &Env, may_read: bool) -> Result<Table> {
    let write = {
        let env = env.clone();
        lua.create_function(move |_, text: String| {
            env.context.send(Request::WriteClipboard(text));
            Ok(())
        })?
    };
    let table = lua.create_table()?;
    if may_read {
        let env = env.clone();
        table.set(
            "read",
            lua.create_function(move |lua, callback: Function| {
                let token = env.ask(lua, callback, false)?;
                env.context.send(Request::ReadClipboard { token });
                Ok(())
            })?,
        )?;
    }
    table.set("write", write)?;
    table.set_readonly(true);
    Ok(table)
}
