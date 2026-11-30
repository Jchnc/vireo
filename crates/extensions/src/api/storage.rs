//! `vireo.storage`: what an extension remembers between runs.

use mlua::{Error, Lua, Result, Table, Value};

use super::Env;
use super::convert::{json_to_lua, lua_to_json};
use crate::storage::Scope;

/// `vireo.storage.get(key, scope?)` and `vireo.storage.set(key, value, scope?)`.
///
/// Reading is from memory once the store has been read, and writing is only a
/// change in memory and a note to the thread that writes the file, so neither
/// waits for the disk and neither takes a callback.
pub(super) fn storage_table(lua: &Lua, env: &Env) -> Result<Table> {
    let get = {
        let env = env.clone();
        lua.create_function(move |lua, (key, scope): (String, Option<String>)| {
            let scope = scope_of(scope.as_deref())?;
            let context = &env.context;
            let folders = context.shared.folders();
            let value = context.shared.storage.get(
                &context.id,
                scope,
                folders.first().map(std::path::PathBuf::as_path),
                &key,
            );
            value.map_or(Ok(Value::Nil), |value| json_to_lua(lua, &value))
        })?
    };
    let set = {
        let env = env.clone();
        lua.create_function(
            move |_, (key, value, scope): (String, Value, Option<String>)| {
                let scope = scope_of(scope.as_deref())?;
                let value = match value {
                    Value::Nil => None,
                    value => Some(lua_to_json(&value).map_err(Error::runtime)?),
                };
                let value = value.as_ref();
                let context = &env.context;
                let folders = context.shared.folders();
                context
                    .shared
                    .storage
                    .set(
                        &context.id,
                        scope,
                        folders.first().map(std::path::PathBuf::as_path),
                        &key,
                        value,
                    )
                    .map_err(Error::runtime)
            },
        )?
    };
    let table = lua.create_table()?;
    table.set("get", get)?;
    table.set("set", set)?;
    table.set_readonly(true);
    Ok(table)
}

fn scope_of(name: Option<&str>) -> Result<Scope> {
    match name {
        None => Ok(Scope::Global),
        Some(name) => Scope::from_name(name).ok_or_else(|| {
            Error::runtime(format!("scope `{name}` is not \"global\" or \"workspace\""))
        }),
    }
}
