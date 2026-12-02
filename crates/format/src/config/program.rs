//! Configurations that are programs: `prettier.config.js`, `.prettierrc.cjs` and their relatives.
//!
//! Running one is running code of the project, which is why it takes the user's say-so and is
//! never done otherwise. Node runs it with a clock on it and, where Node can, without the right
//! to write files, start programs or open workers, and what it answers is read as JSON: what
//! cannot be written as JSON, such as functions, is not an option anyway.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::Error;

/// How long a configuration may take to say what it holds. Node's own start is part of it, and
/// the first start on a machine that has not run Node lately (a scanner reading it, a cold disk)
/// takes several seconds; a configuration that still has not answered after this long is
/// stuck, and formatting goes on without waiting for it.
#[cfg(not(test))]
const TIMEOUT: Duration = Duration::from_secs(15);

/// The tests start a Node for each of them at once, on machines that are busy with the build
/// that made them, which can be many times as slow as one a person sits at. The limit itself is
/// tried by a test that gives its own.
#[cfg(test)]
const TIMEOUT: Duration = Duration::from_secs(120);

/// The most a configuration may answer with, in bytes.
const MAX_ANSWER: u64 = 1 << 20;

/// The names a Prettier configuration that is a program has, in the order Prettier looks.
pub(super) const NAMES: [&str; 12] = [
    ".prettierrc.js",
    ".prettierrc.cjs",
    ".prettierrc.mjs",
    ".prettierrc.ts",
    ".prettierrc.cts",
    ".prettierrc.mts",
    "prettier.config.js",
    "prettier.config.cjs",
    "prettier.config.mjs",
    "prettier.config.ts",
    "prettier.config.cts",
    "prettier.config.mts",
];

/// What Node runs: it loads the configuration the way Prettier does, a function being called
/// and a promise awaited, and writes what it is as JSON.
const SCRIPT: &str = r"
const { pathToFileURL } = require('node:url');
(async () => {
  let config = await import(pathToFileURL(process.env.VIREO_CONFIG).href);
  config = config.default ?? config;
  if (typeof config === 'function') config = await config();
  config = await config;
  process.stdout.write(JSON.stringify(config ?? {}));
})().catch((error) => {
  process.stderr.write(String((error && error.message) || error));
  process.exit(1);
});
";

/// The `node` on the `PATH`, if there is one.
pub fn find_node() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["node.exe"]
    } else {
        &["node"]
    };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// What the program at `config` says its options are, run by `node`.
pub fn evaluate(node: &Path, config: &Path) -> Result<Value, Error> {
    evaluate_within(node, config, TIMEOUT)
}

fn evaluate_within(node: &Path, config: &Path, timeout: Duration) -> Result<Value, Error> {
    let name = config
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    // Node that has a permission model runs it in a sandbox that can read but not act.
    let sandboxed = run(node, config, timeout, true, &name);
    let answer = match sandboxed {
        Err(Failure::NoSandbox) => run(node, config, timeout, false, &name),
        other => other,
    };
    let text = answer.map_err(|failure| Error::External(failure.message(&name)))?;
    serde_json::from_str(&text)
        .map_err(|_| Error::External(format!("{name} does not hold options that are data")))
}

enum Failure {
    /// This Node does not know the option that sandboxes it.
    NoSandbox,
    Failed(String),
}

impl Failure {
    fn message(self, name: &str) -> String {
        match self {
            Self::NoSandbox => format!("{name} could not be run"),
            Self::Failed(why) => format!("{name}: {why}"),
        }
    }
}

fn run(
    node: &Path,
    config: &Path,
    timeout: Duration,
    sandboxed: bool,
    name: &str,
) -> Result<String, Failure> {
    let mut command = Command::new(node);
    command.arg("--no-warnings");
    if sandboxed {
        command.args(["--permission", "--allow-fs-read=*"]);
    }
    command
        .args(["-e", SCRIPT])
        .env("VIREO_CONFIG", config)
        .current_dir(config.parent().unwrap_or(Path::new(".")))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Keeps a console from flashing.
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|err| Failure::Failed(format!("node could not run: {err}")))?;
    let (mut stdout, mut stderr) = (child.stdout.take(), child.stderr.take());
    let answer = std::thread::spawn(move || read(stdout.as_mut()));
    let errors = std::thread::spawn(move || read(stderr.as_mut()));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::Failed(format!(
                    "{name} took more than {} seconds to say what it holds",
                    timeout.as_secs()
                )));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(err) => return Err(Failure::Failed(err.to_string())),
        }
    };
    let answer = answer.join().unwrap_or_default();
    let errors = errors.join().unwrap_or_default();
    if status.success() {
        return Ok(answer);
    }
    if sandboxed && errors.contains("bad option") {
        return Err(Failure::NoSandbox);
    }
    let line = errors
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("it failed");
    Err(Failure::Failed(line.to_owned()))
}

/// What `stream` holds, up to [`MAX_ANSWER`] bytes.
fn read(stream: Option<&mut impl Read>) -> String {
    let mut text = String::new();
    if let Some(stream) = stream {
        let _ = stream.take(MAX_ANSWER).read_to_string(&mut text);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node() -> Option<PathBuf> {
        find_node()
    }

    fn config(name: &str, text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("folder");
        let path = dir.path().join(name);
        std::fs::write(&path, text).expect("file");
        (dir, path)
    }

    #[test]
    fn reads_what_a_commonjs_configuration_exports() {
        let Some(node) = node() else { return };
        let (_dir, path) = config(
            "prettier.config.cjs",
            "module.exports = { semi: false, singleQuote: true, plugins: [] };",
        );
        let value = evaluate(&node, &path).expect("evaluates");
        assert_eq!(value["semi"], false);
        assert_eq!(value["singleQuote"], true);
    }

    #[test]
    fn reads_what_a_module_exports_by_default() {
        let Some(node) = node() else { return };
        let (_dir, path) = config(
            "prettier.config.mjs",
            "const width = 100;\nexport default { printWidth: width, tabWidth: 4 };",
        );
        assert_eq!(
            evaluate(&node, &path).expect("evaluates")["printWidth"],
            100
        );
    }

    #[test]
    fn calls_a_function_and_waits_for_a_promise() {
        let Some(node) = node() else { return };
        let (_dir, path) = config(
            "prettier.config.js",
            "module.exports = async () => ({ useTabs: true });",
        );
        assert_eq!(evaluate(&node, &path).expect("evaluates")["useTabs"], true);
    }

    #[test]
    fn says_what_went_wrong_in_a_configuration() {
        let Some(node) = node() else { return };
        let (_dir, path) = config("prettier.config.cjs", "throw new Error('no thanks');");
        let err = evaluate(&node, &path).expect_err("fails");
        assert_eq!(err.to_string(), "prettier.config.cjs: no thanks");
    }

    #[test]
    fn a_configuration_that_never_ends_is_stopped() {
        let Some(node) = node() else { return };
        let (_dir, path) = config("prettier.config.cjs", "for (;;) {}");
        let started = Instant::now();
        let err = evaluate_within(&node, &path, Duration::from_millis(600)).expect_err("stops");
        assert!(err.to_string().contains("took more than"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(6));
    }

    #[test]
    fn a_configuration_cannot_start_programs_where_node_can_stop_it() {
        let Some(node) = node() else { return };
        let (dir, path) = config(
            "prettier.config.cjs",
            "require('node:child_process').execSync('node --version'); module.exports = {};",
        );
        let sandboxed = Command::new(&node)
            .args(["--permission", "--allow-fs-read=*", "-e", "0"])
            .output()
            .is_ok_and(|output| output.status.success());
        let result = evaluate(&node, &path);
        if sandboxed {
            assert!(result.is_err(), "{result:?}");
        }
        drop(dir);
    }
}
