//! `vireo.extensions`: functions one extension offers to another.
//!
//! An extension exports a table of functions; one that lists it under `dependencies` gets a
//! proxy from `vireo.extensions.get(id)` and calls them as it calls any function that waits,
//! with a callback last. Each extension has a VM of its own on a thread of its own, so a call is
//! a job queued for the other thread: the arguments cross as JSON, the function runs there under
//! that extension's time budget, and its result crosses back the same way.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use mlua::{Error, Function, Lua, MultiValue, Result, Table, Value, Variadic};
use serde_json::Value as Json;

use super::convert::lua_to_json;
use super::{Env, Registry};
use crate::worker::Job;

/// What a caller waits for: the result of the exported function, or why there is none.
type Answer = std::result::Result<Json, String>;

/// Answers a call once. A reply that is dropped unanswered, because the extension stopped or
/// its function never finished, tells the caller that, so no call waits for ever.
pub(crate) struct Reply(Option<Box<dyn FnOnce(Answer) + Send>>);

impl Reply {
    fn new(answer: impl FnOnce(Answer) + Send + 'static) -> Self {
        Self(Some(Box::new(answer)))
    }

    pub(crate) fn send(mut self, answer: Answer) {
        if let Some(answer_with) = self.0.take() {
            answer_with(answer);
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if let Some(answer) = self.0.take() {
            answer(Err("the extension stopped before it answered".to_owned()));
        }
    }
}

/// Most calls of one extension that wait for the extensions it calls. The arguments of a call
/// are kept on the host's heap, which the memory limit of the VM does not cover, so what waits
/// is counted instead.
const MAX_PENDING_CALLS: usize = 1_000;

/// Most bytes of arguments that the calls of one extension hold while they wait.
const MAX_PENDING_BYTES: usize = 16 * 1024 * 1024;

/// What the calls of one extension that have not run yet hold.
#[derive(Default)]
pub(crate) struct Pending {
    calls: AtomicUsize,
    bytes: AtomicUsize,
}

impl Pending {
    /// Counts a call with arguments of `bytes`, or refuses it when too many wait.
    fn queue(self: &Arc<Self>, bytes: usize) -> Option<Queued> {
        let calls = self.calls.fetch_add(1, Ordering::AcqRel);
        let held = self.bytes.fetch_add(bytes, Ordering::AcqRel);
        let queued = Queued {
            pending: Arc::clone(self),
            bytes,
        };
        // Dropping `queued` gives back what was counted.
        (calls < MAX_PENDING_CALLS && held.saturating_add(bytes) <= MAX_PENDING_BYTES)
            .then_some(queued)
    }
}

/// A place among the waiting calls, given back when the call has run or is dropped.
pub(crate) struct Queued {
    pending: Arc<Pending>,
    bytes: usize,
}

impl Drop for Queued {
    fn drop(&mut self) {
        self.pending.calls.fetch_sub(1, Ordering::AcqRel);
        self.pending.bytes.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

/// About how many bytes `value` takes as JSON.
fn size_of(value: &Json) -> usize {
    match value {
        Json::Null | Json::Bool(_) | Json::Number(_) => 8,
        Json::String(text) => text.len() + 2,
        Json::Array(items) => 2 + items.iter().map(|item| size_of(item) + 1).sum::<usize>(),
        Json::Object(entries) => {
            2 + entries
                .iter()
                .map(|(key, item)| key.len() + 3 + size_of(item) + 1)
                .sum::<usize>()
        }
    }
}

/// A call of an exported function, queued for the extension that exports it.
pub(crate) struct Call {
    /// The name the function is exported under.
    pub function: String,
    /// The arguments.
    pub args: Vec<Json>,
    /// Where the result goes.
    pub reply: Reply,
    /// Keeps its place among the calls that wait until the call is run.
    _queued: Queued,
}

pub(super) fn extensions_table(lua: &Lua, env: &Env, registry: &Registry) -> Result<Table> {
    let export = {
        let exports = registry.exports.clone();
        lua.create_function(move |_, functions: Table| {
            for pair in functions.pairs::<String, Value>() {
                let (name, function) = pair?;
                if !matches!(function, Value::Function(_)) {
                    return Err(Error::runtime(format!(
                        "`{name}` is not a function; only functions can be exported"
                    )));
                }
                exports.set(name, function)?;
            }
            Ok(())
        })?
    };
    let get = {
        let env = env.clone();
        lua.create_function(move |lua, id: String| {
            if !env.context.manifest.dependencies.contains(&id) {
                return Err(Error::runtime(format!(
                    "`{id}` is not among the `dependencies` of extension.toml"
                )));
            }
            // Missing, switched off and failed to start look the same to a script.
            if env.context.shared.mailbox(&id).is_none() {
                return Ok(Value::Nil);
            }
            proxy(lua, &env, id).map(Value::Table)
        })?
    };
    let table = lua.create_table()?;
    table.set("export", export)?;
    table.set("get", get)?;
    table.set_readonly(true);
    Ok(table)
}

/// A table that stands for the extension `id`: any name in it is a function that calls the
/// function exported under that name.
fn proxy(lua: &Lua, env: &Env, id: String) -> Result<Table> {
    let index = {
        let env = env.clone();
        lua.create_function(move |lua, (_, name): (Value, String)| {
            let (env, id) = (env.clone(), id.clone());
            lua.create_function(move |lua, args: Variadic<Value>| {
                call(&env, lua, &id, &name, args.into_iter().collect())
            })
        })?
    };
    let meta = lua.create_table()?;
    meta.set("__index", index)?;
    let proxy = lua.create_table()?;
    proxy.set_metatable(Some(meta))?;
    Ok(proxy)
}

/// Queues the call and, when the script gave a callback, arranges for it to hear the result.
fn call(env: &Env, lua: &Lua, id: &str, name: &str, mut args: Vec<Value>) -> Result<()> {
    let callback = match args.last() {
        Some(Value::Function(_)) => match args.pop() {
            Some(Value::Function(callback)) => Some(callback),
            _ => None,
        },
        _ => None,
    };
    let args = args
        .iter()
        .map(|arg| lua_to_json(arg).map_err(Error::runtime))
        .collect::<Result<Vec<_>>>()?;
    let queued = env
        .context
        .calls
        .queue(args.iter().map(size_of).sum())
        .ok_or_else(|| {
            Error::runtime(format!(
                "too many calls wait to run, or they carry too much; wait for answers before                  calling `{id}` again"
            ))
        })?;
    let mailbox = env
        .context
        .shared
        .mailbox(id)
        .ok_or_else(|| Error::runtime(format!("extension `{id}` is not running")))?;
    let answer = callback
        .map(|callback| {
            env.ask(lua, callback, false)
                .map(|token| env.answerer(&token))
        })
        .transpose()?;
    let reply = Reply::new(move |result| {
        if let Some(answer) = answer {
            answer(result);
        }
    });
    // A queue that is closed drops the job, and the reply with it, which tells the caller.
    let _ = mailbox.send(Job::Call(Call {
        function: name.to_owned(),
        args,
        reply,
        _queued: queued,
    }));
    Ok(())
}

/// Runs `function` as an exported function with `args` and hands its result to `reply`, in the
/// VM whose runner and exports these are.
pub(crate) fn serve(lua: &Lua, registry: &Registry, id: &str, call: Call) -> Result<()> {
    // Its place among the waiting calls is held until the function has run.
    let Call {
        function,
        args,
        reply,
        _queued,
    } = call;
    let Some(exported) = registry
        .exports
        .get::<Option<Function>>(function.as_str())?
    else {
        reply.send(Err(format!(
            "extension `{id}` does not export `{function}`"
        )));
        return Ok(());
    };
    let mut reply = Some(reply);
    let done = lua.create_function_mut(move |_, (ok, value): (bool, Value)| {
        if let Some(reply) = reply.take() {
            reply.send(if ok {
                lua_to_json(&value).map_err(|message| format!("the result is not data: {message}"))
            } else {
                Err(match value {
                    Value::String(message) => message.to_string_lossy(),
                    _ => "the function failed".to_owned(),
                })
            });
        }
        Ok(())
    })?;
    let mut call_args = vec![Value::Function(exported), Value::Function(done)];
    for arg in &args {
        call_args.push(super::json_to_lua(lua, arg)?);
    }
    registry.runner.call::<()>(MultiValue::from_iter(call_args))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn calls_that_wait_are_counted_and_given_back() {
        let pending = Arc::new(Pending::default());
        let held: Vec<Queued> = (0..MAX_PENDING_CALLS)
            .map(|_| pending.queue(10).expect("room"))
            .collect();
        assert!(pending.queue(10).is_none(), "one too many");
        assert_eq!(pending.calls.load(Ordering::Acquire), MAX_PENDING_CALLS);
        drop(held);
        assert_eq!(pending.calls.load(Ordering::Acquire), 0);
        assert_eq!(pending.bytes.load(Ordering::Acquire), 0);
        assert!(pending.queue(10).is_some());
    }

    #[test]
    fn the_arguments_of_waiting_calls_are_limited_in_bytes() {
        let pending = Arc::new(Pending::default());
        let big = MAX_PENDING_BYTES / 2 + 1;
        let first = pending.queue(big).expect("room");
        assert!(pending.queue(big).is_none(), "more than the limit together");
        assert_eq!(pending.bytes.load(Ordering::Acquire), big);
        drop(first);
        assert!(pending.queue(big).is_some());
    }

    #[test]
    fn the_size_of_arguments_follows_their_text() {
        let long = "x".repeat(1_000);
        assert!(size_of(&json!(long)) >= 1_000);
        assert!(size_of(&json!({ "a": [long.clone(), long] })) >= 2_000);
    }
}
