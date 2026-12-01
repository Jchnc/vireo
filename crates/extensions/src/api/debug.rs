//! `vireo.debug`: the script's part in debugging with an adapter the extension declares.
//!
//! A script may fill in a configuration before the session starts, hear what happens in
//! sessions of its debuggers, read the stack and the variables of a stopped program, send the
//! adapter requests of its own and start a session. All of
//! it concerns the debuggers the extension itself declares in `extension.toml`.

use futures::channel::oneshot;
use mlua::{Error, Function, Lua, Result, Table, Value};
use serde_json::Value as Json;

use super::convert::{json_to_lua, lua_to_json, options_and_callback};
use super::{Env, Registry};
use crate::debuggers::DebugEvent;
use crate::host::Request;

/// The events a script can listen for.
pub(crate) const EVENTS: [&str; 4] = ["started", "stopped", "terminated", "event"];

/// What a configuration provider answers with: the configuration to start with, or `None` to
/// give the session up.
pub(crate) type Resolution = std::result::Result<Option<Json>, String>;

/// A configuration of a debugger waiting to be filled in.
pub(crate) struct ConfigJob {
    /// The debugger's type.
    pub kind: String,
    /// The configuration as launch.json wrote it, as JSON.
    pub config: Json,
    /// The folder the session is for.
    pub folder: Option<String>,
    pub reply: oneshot::Sender<Resolution>,
}

pub(super) fn debug_table(lua: &Lua, env: &Env, registry: &Registry) -> Result<Table> {
    let register = {
        let env = env.clone();
        let providers = registry.debug_providers.clone();
        lua.create_function(move |_, (kind, provider): (String, Function)| {
            declared(&env, &kind)?;
            if providers.contains_key(kind.as_str())? {
                return Err(Error::runtime(format!(
                    "a configuration provider for `{kind}` is already registered"
                )));
            }
            providers.set(kind, provider)
        })?
    };
    let on = {
        let handlers = registry.debug_handlers.clone();
        lua.create_function(move |_, (event, handler): (String, Function)| {
            if !EVENTS.contains(&event.as_str()) {
                return Err(Error::runtime(format!(
                    "unknown debug event `{event}`; expected \"{}\"",
                    EVENTS.join("\", \"")
                )));
            }
            handlers.get::<Table>(event.as_str())?.push(handler)
        })?
    };
    let custom_request = {
        let env = env.clone();
        lua.create_function(
            move |lua, (command, arguments, callback): (String, Value, Option<Function>)| {
                let (arguments, callback) = options_and_callback(arguments, callback);
                let arguments = lua_to_json(&arguments).map_err(Error::runtime)?;
                let token = callback
                    .map(|callback| env.ask(lua, callback, false))
                    .transpose()?;
                env.context.send(Request::DebugRequest {
                    extension: env.context.id.clone(),
                    command,
                    arguments,
                    token,
                });
                Ok(())
            },
        )?
    };
    let stack = {
        let env = env.clone();
        lua.create_function(move |lua, callback: Function| {
            let token = env.ask(lua, callback, false)?;
            env.context.send(Request::DebugStack {
                extension: env.context.id.clone(),
                token,
            });
            Ok(())
        })?
    };
    let variables = {
        let env = env.clone();
        lua.create_function(move |lua, callback: Function| {
            let token = env.ask(lua, callback, false)?;
            env.context.send(Request::DebugVariables {
                extension: env.context.id.clone(),
                token,
            });
            Ok(())
        })?
    };
    let start = {
        let env = env.clone();
        lua.create_function(move |lua, (config, callback): (Table, Option<Function>)| {
            let kind: Option<String> = config.get("type")?;
            let kind = kind.ok_or_else(|| Error::runtime("a configuration needs a `type`"))?;
            declared(&env, &kind)?;
            let config = lua_to_json(&Value::Table(config)).map_err(Error::runtime)?;
            let token = callback
                .map(|callback| env.ask(lua, callback, false))
                .transpose()?;
            env.context.send(Request::StartDebugging {
                extension: env.context.id.clone(),
                config,
                token,
            });
            Ok(())
        })?
    };
    let table = lua.create_table()?;
    table.set("register_config_provider", register)?;
    table.set("on", on)?;
    table.set("custom_request", custom_request)?;
    table.set("stack", stack)?;
    table.set("variables", variables)?;
    table.set("start", start)?;
    table.set_readonly(true);
    Ok(table)
}

/// The tables of handlers, one for each event.
pub(super) fn handler_tables(lua: &Lua) -> Result<Table> {
    let handlers = lua.create_table()?;
    for event in EVENTS {
        handlers.set(event, lua.create_table()?)?;
    }
    Ok(handlers)
}

/// Fails unless the extension declares a debugger of type `kind`.
fn declared(env: &Env, kind: &str) -> Result<()> {
    if env
        .context
        .manifest
        .debuggers
        .iter()
        .any(|debugger| debugger.kind == kind)
    {
        Ok(())
    } else {
        Err(Error::runtime(format!(
            "debugger `{kind}` is not declared in extension.toml"
        )))
    }
}

/// Runs the provider of the debugger for the configuration, as `vireo.async` runs a function.
/// What it returns is the configuration to start with: a table, or nothing when it changed the
/// table it was given; `false` gives the session up.
pub(crate) fn resolve(lua: &Lua, registry: &Registry, job: ConfigJob) -> Result<()> {
    let ConfigJob {
        kind,
        config,
        folder,
        reply,
    } = job;
    let Some(provider) = registry
        .debug_providers
        .get::<Option<Function>>(kind.as_str())?
    else {
        let _ = reply.send(Ok(Some(config)));
        return Ok(());
    };
    let table = match json_to_lua(lua, &config)? {
        Value::Table(table) => table,
        _ => lua.create_table()?,
    };
    let context = lua.create_table()?;
    context.set("type", kind)?;
    context.set("folder", folder)?;
    let reply = std::sync::Mutex::new(Some(reply));
    let given = table.clone();
    let done = lua.create_function(move |_, (ok, value): (bool, Value)| {
        let Some(reply) = reply
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        else {
            return Ok(());
        };
        let _ = reply.send(answer(ok, &value, &given));
        Ok(())
    })?;
    registry.runner.call::<()>((provider, done, table, context))
}

/// What the provider's end means: the configuration to go on with, nothing to give up, or why
/// it failed.
fn answer(ok: bool, value: &Value, given: &Table) -> Resolution {
    if !ok {
        return Err(match value {
            Value::String(message) => message.to_string_lossy(),
            _ => "the provider failed".to_owned(),
        });
    }
    match value {
        Value::Boolean(false) => Ok(None),
        Value::Nil => lua_to_json(&Value::Table(given.clone())).map(Some),
        Value::Table(_) => lua_to_json(value).map(Some),
        other => Err(format!(
            "a configuration provider returns a table, nothing or false, not a {}",
            other.type_name()
        )),
    }
}

/// The name a script listens for `event` by.
pub(crate) fn event_name(event: &DebugEvent) -> &'static str {
    match event {
        DebugEvent::Started { .. } => "started",
        DebugEvent::Stopped { .. } => "stopped",
        DebugEvent::Terminated => "terminated",
        DebugEvent::Adapter { .. } => "event",
    }
}

/// The table the handlers of `event` get.
pub(crate) fn event_table(lua: &Lua, event: &DebugEvent) -> Result<Table> {
    let table = lua.create_table()?;
    match event {
        DebugEvent::Started { kind, name, attach } => {
            table.set("type", kind.as_str())?;
            table.set("name", name.as_str())?;
            table.set("request", if *attach { "attach" } else { "launch" })?;
        }
        DebugEvent::Stopped {
            reason,
            description,
            thread,
            location,
        } => {
            table.set("reason", reason.as_str())?;
            table.set("description", description.as_deref())?;
            table.set("thread", *thread)?;
            if let Some(location) = location {
                table.set("file", location.file.as_str())?;
                table.set("line", location.line)?;
                table.set("column", location.column)?;
            }
        }
        DebugEvent::Terminated => {}
        DebugEvent::Adapter { name, body } => {
            table.set("name", name.as_str())?;
            table.set("body", json_to_lua(lua, body)?)?;
        }
    }
    Ok(table)
}

#[cfg(test)]
mod tests {
    use mlua::Lua;

    use super::*;
    use crate::debuggers::StopLocation;

    fn stopped(location: Option<StopLocation>) -> DebugEvent {
        DebugEvent::Stopped {
            reason: "breakpoint".to_owned(),
            description: None,
            thread: Some(3),
            location,
        }
    }

    #[test]
    fn a_stop_tells_where_the_program_is() {
        let lua = Lua::new();
        let at = StopLocation {
            file: "/work/main.dart".to_owned(),
            line: 12,
            column: 5,
        };
        let table = event_table(&lua, &stopped(Some(at))).expect("a table");
        assert_eq!(table.get::<String>("reason").expect("reason"), "breakpoint");
        assert_eq!(table.get::<i64>("thread").expect("thread"), 3);
        assert_eq!(
            table.get::<String>("file").expect("file"),
            "/work/main.dart"
        );
        assert_eq!(table.get::<u32>("line").expect("line"), 12);
        assert_eq!(table.get::<u32>("column").expect("column"), 5);
    }

    #[test]
    fn a_stop_without_a_file_has_no_location() {
        let lua = Lua::new();
        let table = event_table(&lua, &stopped(None)).expect("a table");
        assert!(table.get::<Option<String>>("file").expect("file").is_none());
        assert!(table.get::<Option<u32>>("line").expect("line").is_none());
    }
}
