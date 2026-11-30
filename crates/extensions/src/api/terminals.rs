//! `vireo.terminals` and `vireo.tasks`, present with the `process` permission: terminals of the
//! panel a script starts and talks to, and the tasks of the project it runs.

use mlua::{Error, Function, Lua, Result, Table, Value};

use super::Env;
use crate::host::Request;
use crate::system::TerminalSpec;

/// Most lines of text one `send` types, and most characters of it.
const MAX_SEND: usize = 64 * 1024;

pub(super) fn terminals_table(lua: &Lua, env: &Env) -> Result<Table> {
    let open = {
        let env = env.clone();
        lua.create_function(move |lua, options: Table| open_terminal(lua, &env, &options))?
    };
    let table = lua.create_table()?;
    table.set("open", open)?;
    table.set_readonly(true);
    Ok(table)
}

/// `open{ name, command, args, cwd, env, show, on_output, on_exit }`: starts a terminal and
/// returns its handle, `{ id, send(self, text), close(self) }`. Without a `command` it is the
/// shell itself.
fn open_terminal(lua: &Lua, env: &Env, options: &Table) -> Result<Table> {
    let spec = TerminalSpec {
        name: options
            .get::<Option<String>>("name")?
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| env.context.name.clone()),
        command: options.get("command")?,
        args: options
            .get::<Option<Vec<String>>>("args")?
            .unwrap_or_default(),
        cwd: options.get("cwd")?,
        env: match options.get::<Option<Table>>("env")? {
            Some(variables) => variables.pairs::<String, String>().collect::<Result<_>>()?,
            None => Vec::new(),
        },
        show: options.get::<Option<bool>>("show")?.unwrap_or(true),
    };
    if spec.command.is_none() && !spec.args.is_empty() {
        return Err(Error::runtime("`args` need a `command` to follow"));
    }
    let handlers = lua.create_table()?;
    handlers.set("output", options.get::<Value>("on_output")?)?;
    handlers.set("exit", options.get::<Value>("on_exit")?)?;
    let id = env.listen(handlers)?;
    env.context.profiler.terminal(true);
    env.context.send(Request::OpenTerminal {
        extension: env.context.id.clone(),
        id,
        spec,
    });

    let send = {
        let env = env.clone();
        lua.create_function(move |_, (_, text): (Value, String)| {
            if text.len() > MAX_SEND {
                return Err(Error::runtime("`send` types at most 64 KiB at a time"));
            }
            env.context.send(Request::TerminalInput {
                extension: env.context.id.clone(),
                id,
                text,
            });
            Ok(())
        })?
    };
    let close = {
        let env = env.clone();
        lua.create_function(move |_, _: Value| {
            env.context.send(Request::CloseTerminal {
                extension: env.context.id.clone(),
                id,
            });
            Ok(())
        })?
    };
    let handle = lua.create_table()?;
    handle.set("id", id)?;
    handle.set("send", send)?;
    handle.set("close", close)?;
    handle.set_readonly(true);
    Ok(handle)
}

pub(super) fn tasks_table(lua: &Lua, env: &Env) -> Result<Table> {
    let run = {
        let env = env.clone();
        lua.create_function(move |lua, (name, callback): (String, Option<Function>)| {
            let token = callback
                .map(|callback| env.ask(lua, callback, false))
                .transpose()?;
            env.context.send(Request::RunTask {
                extension: env.context.id.clone(),
                name,
                token,
            });
            Ok(())
        })?
    };
    let table = lua.create_table()?;
    table.set("run", run)?;
    table.set_readonly(true);
    Ok(table)
}
