//! `vireo.http` and `vireo.process`: present only with the `network` and
//! `process` permissions. Both run off the extension's thread and answer
//! through a callback.

use std::collections::HashMap;
use std::io::{Read, Write as _};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use mlua::{Error, Function, Lua, Result, Table, Value};
use serde_json::{Value as Json, json};
use vireo_chirp::engine::{Cancel, Options, Session, send};
use vireo_chirp::{Header, Prepared, Settings};

use super::Env;
use super::convert::options_and_callback;
use super::workspace::run_blocking;

/// Longest a request or program may take unless the script asks for less.
const MAX_TIMEOUT: Duration = Duration::from_secs(120);
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Largest response body or program output kept.
const MAX_BODY: usize = 8 * 1024 * 1024;

fn timeout_of(options: Option<&Table>) -> Result<Duration> {
    let seconds = match options {
        Some(options) => options.get::<Option<f64>>("timeout")?,
        None => None,
    };
    Ok(match seconds {
        Some(seconds) if seconds > 0.0 => Duration::from_secs_f64(seconds).min(MAX_TIMEOUT),
        Some(_) => {
            return Err(Error::runtime(
                "`timeout` is in seconds and must be positive",
            ));
        }
        None => DEFAULT_TIMEOUT,
    })
}

fn table_of(options: Value) -> Result<Option<Table>> {
    match options {
        Value::Nil => Ok(None),
        Value::Table(table) => Ok(Some(table)),
        _ => Err(Error::runtime("options must be a table")),
    }
}

pub(super) fn http_table(lua: &Lua, env: &Env) -> Result<Table> {
    let get = {
        let env = env.clone();
        lua.create_function(
            move |lua, (url, options, callback): (String, Value, Option<Function>)| {
                let (options, callback) = options_and_callback(options, callback);
                let callback = callback.ok_or_else(|| Error::runtime("`get` needs a callback"))?;
                request(
                    &env,
                    lua,
                    "GET",
                    url,
                    String::new(),
                    table_of(options)?.as_ref(),
                    callback,
                )
            },
        )?
    };
    let post = {
        let env = env.clone();
        lua.create_function(
            move |lua,
                  (url, body, options, callback): (
                String,
                String,
                Value,
                Option<Function>,
            )| {
                let (options, callback) = options_and_callback(options, callback);
                let callback =
                    callback.ok_or_else(|| Error::runtime("`post` needs a callback"))?;
                request(&env, lua, "POST", url, body, table_of(options)?.as_ref(), callback)
            },
        )?
    };
    let table = lua.create_table()?;
    table.set("get", get)?;
    table.set("post", post)?;
    table.set_readonly(true);
    Ok(table)
}

/// Sends the request and calls back with `{ status, body, headers }`.
fn request(
    env: &Env,
    lua: &Lua,
    method: &str,
    url: String,
    body: String,
    options: Option<&Table>,
    callback: Function,
) -> Result<()> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(Error::runtime(
            "the address must start with http:// or https://",
        ));
    }
    let timeout = timeout_of(options)?;
    let mut headers = Vec::new();
    if let Some(given) = options
        .map(|options| options.get::<Option<HashMap<String, String>>>("headers"))
        .transpose()?
        .flatten()
    {
        headers.extend(
            given
                .into_iter()
                .map(|(name, value)| Header::new(name, value)),
        );
    }
    let prepared = Prepared {
        method: method.to_owned(),
        url,
        headers,
        body: body.into_bytes(),
        settings: Settings::default(),
        unresolved: Vec::new(),
    };
    let send_options = Options {
        timeout,
        cookies: false,
        max_body: MAX_BODY,
        ..Options::default()
    };
    run_blocking(env, lua, callback, "http", move || {
        let response = send(
            &Session::default(),
            &prepared,
            &send_options,
            &Cancel::default(),
            &mut |_| {},
        )
        .map_err(|error| error.to_string())?;
        let headers: serde_json::Map<String, Json> = response
            .head
            .headers
            .iter()
            .map(|header| (header.name.to_ascii_lowercase(), json!(header.value)))
            .collect();
        Ok(json!({
            "status": response.head.status,
            "body": String::from_utf8_lossy(&response.body),
            "headers": headers,
        }))
    })
}

pub(super) fn process_table(lua: &Lua, env: &Env) -> Result<Table> {
    let run = {
        let env = env.clone();
        lua.create_function(
            move |lua, (command, args, options, callback): (String, Table, Value, Option<Function>)| {
                let (options, callback) = options_and_callback(options, callback);
                let callback = callback.ok_or_else(|| Error::runtime("`run` needs a callback"))?;
                let options = table_of(options)?;
                let args = args
                    .sequence_values::<String>()
                    .collect::<Result<Vec<_>>>()?;
                let timeout = timeout_of(options.as_ref())?;
                // Programs run on this computer, so a folder on another machine is no place
                // to start one in.
                let folders: Vec<PathBuf> = env
                    .context
                    .shared
                    .folder_list()
                    .into_iter()
                    .filter(|folder| folder.fs.is_local())
                    .map(|folder| folder.root)
                    .collect();
                let (cwd, stdin) = match &options {
                    Some(options) => (
                        options.get::<Option<String>>("cwd")?.map(PathBuf::from),
                        options.get::<Option<String>>("stdin")?,
                    ),
                    None => (None, None),
                };
                let cwd = cwd.or_else(|| folders.first().cloned());
                run_blocking(&env, lua, callback, "process", move || {
                    execute(&command, &args, cwd, stdin, timeout)
                })
            },
        )?
    };
    let table = lua.create_table()?;
    table.set("run", run)?;
    table.set_readonly(true);
    Ok(table)
}

/// Runs a program without a shell and collects its output; it is killed when
/// it outlives `timeout`.
fn execute(
    command: &str,
    args: &[String],
    cwd: Option<PathBuf>,
    stdin: Option<String>,
    timeout: Duration,
) -> std::result::Result<Json, String> {
    let mut process = Command::new(command);
    process
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = cwd {
        process.current_dir(cwd);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // Keeps a console from flashing for each program.
        process.creation_flags(0x0800_0000);
    }
    let mut child = process
        .spawn()
        .map_err(|error| format!("cannot start `{command}`: {error}"))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    let capture = |pipe: Option<Box<dyn Read + Send>>| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(pipe) = pipe {
                let _ = pipe.take(MAX_BODY as u64).read_to_end(&mut bytes);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let out = capture(child.stdout.take().map(|pipe| Box::new(pipe) as _));
    let err = capture(child.stderr.take().map(|pipe| Box::new(pipe) as _));

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait().map_err(|error| error.to_string())? {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "`{command}` did not finish in {} seconds and was stopped",
                    timeout.as_secs()
                ));
            }
            None => thread::sleep(Duration::from_millis(10)),
        }
    };
    Ok(json!({
        "code": status.code(),
        "stdout": out.join().unwrap_or_default(),
        "stderr": err.join().unwrap_or_default(),
    }))
}
