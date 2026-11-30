//! Callbacks that wait for an answer from the interface or another thread.

use std::sync::Arc;

use mlua::{Function, Lua, MultiValue, Result, Table, Value};
use serde_json::Value as Json;

use super::{ApiContext, Registry, json_to_lua};
use crate::host::Token;
use crate::worker::Job;

/// What every API function that can ask or wait needs.
#[derive(Clone)]
pub(crate) struct Env {
    pub context: Arc<ApiContext>,
    pending: Table,
    listeners: Table,
}

impl Env {
    pub(crate) fn new(context: &Arc<ApiContext>, pending: &Table, listeners: &Table) -> Self {
        Self {
            context: Arc::clone(context),
            pending: pending.clone(),
            listeners: listeners.clone(),
        }
    }

    /// Keeps `value`, a function or a table of functions, for events that come more than once,
    /// until [`Self::forget`]. The number it returns names it to the interface and the host.
    pub(super) fn listen(&self, value: impl mlua::IntoLua) -> Result<u64> {
        let id = self.context.token().id;
        self.listeners.set(id, value)?;
        Ok(id)
    }

    /// Stops keeping what [`Self::listen`] kept under `id`.
    pub(super) fn forget(&self, id: u64) -> Result<()> {
        self.listeners.set(id, Value::Nil)
    }

    /// Remembers `callback` until the question the returned token names is
    /// answered. With `index`, a numeric answer counts from 1 for the script.
    pub(super) fn ask(&self, lua: &Lua, callback: Function, index: bool) -> Result<Token> {
        let token = self.context.token();
        let entry = lua.create_table()?;
        entry.set(1, callback)?;
        entry.set(2, index)?;
        self.pending.set(token.id, entry)?;
        Ok(token)
    }

    /// Answers a question from another thread; the script's thread calls the callback.
    pub(super) fn answerer(
        &self,
        token: &Token,
    ) -> impl Fn(std::result::Result<Json, String>) + Send + use<> {
        let jobs = self.context.jobs.clone();
        let id = token.id;
        move |answer| {
            // A stopped extension has nobody left to answer.
            let _ = jobs.send(Job::Answer { id, answer });
        }
    }
}

/// A callback taken out of the waiting list.
pub(crate) struct Callback {
    function: Function,
    index: bool,
}

impl Callback {
    /// Calls the callback with `(value, error)`.
    pub(crate) fn call(&self, lua: &Lua, answer: std::result::Result<Json, String>) -> Result<()> {
        let args: MultiValue = match answer {
            Ok(value) => {
                let value = match (&value, self.index) {
                    (Json::Number(number), true) => {
                        Json::from(number.as_u64().map_or(0, |index| index + 1))
                    }
                    _ => value,
                };
                MultiValue::from_iter([json_to_lua(lua, &value)?])
            }
            Err(message) => {
                MultiValue::from_iter([Value::Nil, Value::String(lua.create_string(message)?)])
            }
        };
        self.function.call::<()>(args)
    }
}

/// What [`Env::listen`] kept under `id`.
pub(crate) fn listener(registry: &Registry, id: u64) -> Result<Value> {
    registry.listeners.get(id)
}

/// Removes and returns the callback that waits for question `id`.
pub(crate) fn take_callback(registry: &Registry, id: u64) -> Result<Option<Callback>> {
    let Some(entry) = registry.pending.get::<Option<Table>>(id)? else {
        return Ok(None);
    };
    registry.pending.set(id, Value::Nil)?;
    Ok(Some(Callback {
        function: entry.get(1)?,
        index: entry.get(2)?,
    }))
}
