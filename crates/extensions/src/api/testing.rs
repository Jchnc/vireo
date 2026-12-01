//! `vireo.testing`: a source of tests for the Testing view.
//!
//! A script registers a provider declared in the manifest with a function that lists its tests
//! and one that runs some. Both are run as `vireo.async` runs a function, so they may wait for
//! programs and files with `vireo.await`, and each ends when the function returns. What they
//! learn goes to the interface as it happens: the listing with `provider:set`, and each result
//! with `request:report`.

use mlua::{Error, Function, Lua, MultiValue, Result, Table, Value};

use super::{Env, Registry};
use crate::host::Request;
use crate::system::{TestItem, TestJob, TestOutcome, TestRequest, TestRunRequest, TestStatus};

/// Deepest a listing of tests nests, and most tests it holds.
const MAX_DEPTH: usize = 16;
const MAX_TESTS: usize = 100_000;

/// Most characters one `output` carries.
const MAX_OUTPUT_CHARS: usize = 1 << 20;

/// Most results one `report` carries.
const MAX_RESULTS: usize = 10_000;

pub(super) fn testing_table(lua: &Lua, env: &Env, registry: &Registry) -> Result<Table> {
    let register = {
        let env = env.clone();
        let providers = registry.providers.clone();
        lua.create_function(move |_, (id, handlers): (String, Table)| {
            if !env
                .context
                .manifest
                .test_providers
                .iter()
                .any(|provider| provider.id == id)
            {
                return Err(Error::runtime(format!(
                    "test provider `{id}` is not declared in extension.toml"
                )));
            }
            if providers.contains_key(id.as_str())? {
                return Err(Error::runtime(format!(
                    "test provider `{id}` is already registered"
                )));
            }
            for name in ["discover", "run"] {
                if !matches!(handlers.get::<Value>(name)?, Value::Function(_)) {
                    return Err(Error::runtime(format!(
                        "test provider `{id}` needs a `{name}` function"
                    )));
                }
            }
            providers.set(id, handlers)
        })?
    };
    let table = lua.create_table()?;
    table.set("register", register)?;
    table.set_readonly(true);
    Ok(table)
}

/// Calls the provider's function for `request`, as `vireo.async` would, and tells the interface
/// how the job ended.
pub(crate) fn serve(
    lua: &Lua,
    env: &Env,
    registry: &Registry,
    provider: &str,
    request: TestRequest,
) -> Result<()> {
    let Some(handlers) = registry.providers.get::<Option<Table>>(provider)? else {
        return Err(Error::runtime(format!(
            "test provider `{provider}` was not registered"
        )));
    };
    let object = provider_object(lua, env, provider)?;
    let (name, job, extra) = match request {
        TestRequest::Discover => ("discover", TestJob::Discover, None),
        TestRequest::Run(run) => (
            "run",
            TestJob::Run(run.run),
            Some(Value::Table(run_object(lua, env, provider, &run)?)),
        ),
        TestRequest::Stop(run) => {
            if let Some(stop) = handlers.get::<Option<Function>>("stop")? {
                stop.call::<()>((object, run))?;
            }
            return Ok(());
        }
    };
    let handler: Function = handlers.get(name)?;
    let (extension, provider) = (env.context.id.clone(), provider.to_owned());
    let sink = env.context.clone();
    let done = lua.create_function(move |_, (ok, value): (bool, Value)| {
        sink.send(Request::TestJobEnded {
            extension: extension.clone(),
            provider: provider.clone(),
            job,
            error: (!ok).then(|| match value {
                Value::String(message) => message.to_string_lossy(),
                _ => "the function failed".to_owned(),
            }),
        });
        Ok(())
    })?;
    let mut args = vec![Value::Function(handler), Value::Function(done)];
    args.push(Value::Table(object));
    args.extend(extra);
    registry.runner.call::<()>(MultiValue::from_iter(args))
}

/// The table a provider's functions get: `provider:set(tests)` lists the provider's tests.
fn provider_object(lua: &Lua, env: &Env, id: &str) -> Result<Table> {
    let set = {
        let (env, id) = (env.clone(), id.to_owned());
        lua.create_function(move |_, (_, tree): (Value, Table)| {
            let mut tests = Vec::new();
            flatten(&tree, &mut Vec::new(), &mut tests)?;
            env.context.send(Request::TestsListed {
                extension: env.context.id.clone(),
                provider: id.clone(),
                tests,
            });
            Ok(())
        })?
    };
    let object = lua.create_table()?;
    object.set("id", id)?;
    object.set("set", set)?;
    object.set_readonly(true);
    Ok(object)
}

/// Turns the nested listing into tests with the names of the groups above each: a node with
/// `children` is a group, any other is a test.
fn flatten(nodes: &Table, groups: &mut Vec<String>, tests: &mut Vec<TestItem>) -> Result<()> {
    if groups.len() >= MAX_DEPTH {
        return Err(Error::runtime(format!(
            "tests are nested more than {MAX_DEPTH} deep"
        )));
    }
    for node in nodes.sequence_values::<Table>() {
        let node = node?;
        let name: String = node
            .get::<Option<String>>("name")?
            .ok_or_else(|| Error::runtime("every test and group needs a `name`"))?;
        if let Some(children) = node.get::<Option<Table>>("children")? {
            groups.push(name);
            flatten(&children, groups, tests)?;
            groups.pop();
            continue;
        }
        if tests.len() == MAX_TESTS {
            return Err(Error::runtime(format!(
                "a provider lists at most {MAX_TESTS} tests"
            )));
        }
        tests.push(TestItem {
            id: node
                .get::<Option<String>>("id")?
                .ok_or_else(|| Error::runtime(format!("test `{name}` needs an `id`")))?,
            name,
            groups: groups.clone(),
            file: node.get("file")?,
            line: node.get("line")?,
        });
    }
    Ok(())
}

/// The table a provider's `run` gets: what to run, and `request:report(results)`.
fn run_object(lua: &Lua, env: &Env, provider: &str, run: &TestRunRequest) -> Result<Table> {
    let report = {
        let (env, provider, number) = (env.clone(), provider.to_owned(), run.run);
        lua.create_function(move |_, (_, results): (Value, Value)| {
            let results = read_results(&results)?;
            if !results.is_empty() {
                env.context.send(Request::TestResults {
                    extension: env.context.id.clone(),
                    provider: provider.clone(),
                    run: number,
                    results,
                });
            }
            Ok(())
        })?
    };
    let output = {
        let (env, provider, number) = (env.clone(), provider.to_owned(), run.run);
        lua.create_function(move |_, (_, text): (Value, mlua::LuaString)| {
            let text: String = text
                .to_string_lossy()
                .chars()
                .take(MAX_OUTPUT_CHARS)
                .collect();
            if !text.is_empty() {
                env.context.send(Request::TestOutput {
                    extension: env.context.id.clone(),
                    provider: provider.clone(),
                    run: number,
                    text,
                });
            }
            Ok(())
        })?
    };
    let object = lua.create_table()?;
    object.set("run", run.run)?;
    object.set("ids", run.ids.clone())?;
    object.set("all", run.ids.is_empty())?;
    object.set("debug", run.debug)?;
    object.set("report", report)?;
    object.set("output", output)?;
    object.set_readonly(true);
    Ok(object)
}

/// One result, or a list of them: `{ id, status, took, message, file, line }`.
fn read_results(value: &Value) -> Result<Vec<TestOutcome>> {
    let Value::Table(table) = value else {
        return Err(Error::runtime("`report` takes a result or a list of them"));
    };
    if table.contains_key("id")? {
        return Ok(vec![read_result(table)?]);
    }
    let mut results = Vec::new();
    for item in table.sequence_values::<Table>() {
        if results.len() == MAX_RESULTS {
            return Err(Error::runtime(format!(
                "a report holds at most {MAX_RESULTS} results"
            )));
        }
        results.push(read_result(&item?)?);
    }
    Ok(results)
}

fn read_result(table: &Table) -> Result<TestOutcome> {
    let status = match table.get::<Option<String>>("status")?.as_deref() {
        Some("running") => TestStatus::Running,
        Some("passed") => TestStatus::Passed,
        Some("failed") => TestStatus::Failed,
        Some("skipped") => TestStatus::Skipped,
        other => {
            return Err(Error::runtime(format!(
                "a result's `status` is \"running\", \"passed\", \"failed\" or \"skipped\", not {}",
                other.map_or("missing".to_owned(), |status| format!("\"{status}\""))
            )));
        }
    };
    let took: Option<f64> = table.get("took")?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a duration in milliseconds, clamped to what a u64 holds"
    )]
    let took_ms = took
        .filter(|ms| ms.is_finite())
        .map(|ms| ms.max(0.0) as u64);
    Ok(TestOutcome {
        id: table
            .get::<Option<String>>("id")?
            .ok_or_else(|| Error::runtime("a result needs the `id` of its test"))?,
        status,
        took_ms,
        message: table.get("message")?,
        file: table.get("file")?,
        line: table.get("line")?,
    })
}
