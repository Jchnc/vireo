//! Deno under js-debug. Deno does not take the bootloader that js-debug starts Node programs
//! with, so Deno is started with a flag that makes it wait for a debugger on a port of its
//! inspector, and js-debug attaches to that port (`attachSimplePort`).
//!
//! Bun cannot be reached this way: its inspector speaks the protocol of `WebKit`'s debugger, not
//! the one js-debug speaks, so a Bun program has no debug adapter here.

use std::path::Path;

use serde_json::{Map, Value};

use crate::DapError;
use crate::client::free_port;

/// The flag that makes Deno wait for the debugger on an address, and run the program once it is
/// there, so that breakpoints are set before anything runs.
const INSPECT_FLAG: &str = "--inspect-wait";

/// Where the inspector listens: an address, because "localhost" may be the IPv6 one.
const INSPECT_HOST: &str = "127.0.0.1";

/// What Deno is told when the entry gives no arguments: the command that runs a file, and every
/// permission, which a program that is debugged cannot be asked for.
const DEFAULT_ARGS: [&str; 2] = ["run", "--allow-all"];

/// Whether an entry of the launch file is for Deno: it says `"runtime": "deno"`, or its
/// `runtimeExecutable` is Deno's.
pub(crate) fn is_deno(extra: &Map<String, Value>) -> bool {
    ["runtime", "runtimeExecutable"]
        .iter()
        .filter_map(|key| extra.get(*key).and_then(Value::as_str))
        .any(|name| {
            // A launch file written on Windows can be read elsewhere, so both separators count.
            let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
            Path::new(file)
                .file_stem()
                .is_some_and(|stem| stem.eq_ignore_ascii_case("deno"))
        })
}

/// Deno's executable: the one the entry names, or `deno` on the `PATH`.
pub(crate) fn executable(extra: &Map<String, Value>) -> &str {
    extra
        .get("runtimeExecutable")
        .and_then(Value::as_str)
        .unwrap_or("deno")
}

/// How js-debug is told to reach Deno.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Start {
    /// Deno's arguments before the program, with the inspector's flag after the command.
    pub args: Vec<String>,
    /// The port the inspector listens on, which js-debug attaches to.
    pub port: u16,
}

/// How the entry `extra` starts Deno with the inspector on `port`.
pub(crate) fn start_on(extra: &Map<String, Value>, port: u16) -> Start {
    let mut args: Vec<String> = match extra.get("runtimeArgs").and_then(Value::as_array) {
        Some(given) => given
            .iter()
            .filter_map(|arg| arg.as_str().map(str::to_owned))
            .collect(),
        None => DEFAULT_ARGS.map(str::to_owned).to_vec(),
    };
    // The flag goes after the command (`run`, `test`), where Deno reads it.
    let after_command = usize::from(args.first().is_some_and(|arg| !arg.starts_with('-')));
    args.insert(
        after_command,
        format!("{INSPECT_FLAG}={INSPECT_HOST}:{port}"),
    );
    Start { args, port }
}

/// As [`start_on`], on a port nothing listens on.
pub(crate) fn start(extra: &Map<String, Value>) -> Result<Start, DapError> {
    Ok(start_on(extra, free_port()?))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn extra(value: &Value) -> Map<String, Value> {
        value.as_object().expect("an object").clone()
    }

    #[test]
    fn deno_is_named_or_is_the_executable() {
        assert!(is_deno(&extra(&json!({"runtime": "deno"}))));
        assert!(is_deno(&extra(
            &json!({"runtimeExecutable": "C:\\tools\\Deno.exe"})
        )));
        assert!(is_deno(&extra(
            &json!({"runtimeExecutable": "/home/ada/.deno/bin/deno"})
        )));
        assert!(!is_deno(&extra(&json!({"runtimeExecutable": "node"}))));
        assert!(!is_deno(&extra(&json!({}))));
    }

    #[test]
    fn deno_runs_the_file_with_every_permission_and_waits_for_the_debugger() {
        let start = start_on(&extra(&json!({"runtime": "deno"})), 9230);

        assert_eq!(executable(&extra(&json!({"runtime": "deno"}))), "deno");
        assert_eq!(
            start.args,
            ["run", "--inspect-wait=127.0.0.1:9230", "--allow-all"]
        );
        assert_eq!(start.port, 9230);
    }

    #[test]
    fn the_arguments_of_the_entry_keep_their_order_and_gain_only_the_flag() {
        let tests = start_on(
            &extra(&json!({"runtime": "deno", "runtimeArgs": ["test", "--allow-read"]})),
            1,
        );
        assert_eq!(
            tests.args,
            ["test", "--inspect-wait=127.0.0.1:1", "--allow-read"]
        );
        // Arguments that are all flags have no command to follow.
        let flags = start_on(
            &extra(&json!({"runtimeExecutable": "/opt/deno", "runtimeArgs": ["--quiet"]})),
            2,
        );
        assert_eq!(
            executable(&extra(&json!({"runtimeExecutable": "/opt/deno"}))),
            "/opt/deno"
        );
        assert_eq!(flags.args, ["--inspect-wait=127.0.0.1:2", "--quiet"]);
    }
}
