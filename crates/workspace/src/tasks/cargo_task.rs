//! Cargo tasks whose problems are read from cargo's JSON instead of from the
//! text it prints.
//!
//! `cargo check --message-format=json` tells each problem completely, but
//! it prints JSON, which is not what a terminal should show. So such a task
//! runs under this program itself: [`run`] starts cargo, writes the
//! `rendered` text of each message, which is what cargo would have printed,
//! to the terminal, and keeps the messages in a file the workspace reads
//! with [`Sidecar`] as they arrive. The exit code is cargo's, so the
//! terminal and the status bar see what they always saw.

use std::borrow::Cow;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read as _, Seek as _, SeekFrom, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use serde::Deserialize;

use super::{MatcherKind, Task};

/// The first argument of the program when it runs as this helper.
pub const FLAG: &str = "--vireo-cargo-task";

/// What makes cargo print its messages as JSON, with the text rustc would
/// have drawn, escape sequences for colors and all, in each.
const FORMAT: &str = "--message-format=json-diagnostic-rendered-ansi";

/// The commands that compile code and so report problems.
const COMMANDS: [&str; 8] = ["build", "b", "check", "c", "clippy", "test", "t", "bench"];

/// Global options that take the next argument as their value.
const GLOBAL_WITH_VALUE: [&str; 4] = ["-Z", "-C", "--config", "--color"];

/// The task as it runs to have its problems read from JSON, when it is a
/// cargo command that can: the helper at `exe` runs it and keeps what it
/// finds in `sidecar`. `None` when the task is something else, or already
/// chooses how cargo prints.
pub(crate) fn json_task(task: &Task, exe: &Path, sidecar: &Path) -> Option<Task> {
    let cargo = json_arguments(task)?;
    let mut args = vec![
        FLAG.to_owned(),
        sidecar.to_string_lossy().into_owned(),
        task.command.clone(),
    ];
    args.extend(cargo);
    Some(Task {
        command: exe.to_string_lossy().into_owned(),
        args,
        matcher: MatcherKind::RustcPanics,
        ..task.clone()
    })
}

/// [`json_task`] with the file its messages go to, which is made only for a task that has some.
pub(crate) fn json_run(task: &Task, exe: &Path) -> Option<(Task, Sidecar)> {
    json_arguments(task)?;
    let file = Sidecar::new()?;
    let launched = json_task(task, exe, file.path())?;
    Some((launched, file))
}

/// The task as it runs on a host, where there is no helper to run it under: cargo prints JSON,
/// and what runs it, which is this program, writes what a terminal shows and keeps the
/// messages. `None` when [`json_task`] would be.
pub(crate) fn host_json_task(task: &Task) -> Option<Task> {
    Some(Task {
        args: json_arguments(task)?,
        matcher: MatcherKind::RustcPanics,
        ..task.clone()
    })
}

/// The arguments of cargo that make it print its messages as JSON, when `task` is a cargo
/// command that compiles and leaves it to us how it prints.
fn json_arguments(task: &Task) -> Option<Vec<String>> {
    let program = Path::new(&task.command);
    let is_cargo = task.matcher == MatcherKind::Rustc
        && !task.command.contains(char::is_whitespace)
        && program
            .file_stem()
            .is_some_and(|stem| stem.eq_ignore_ascii_case("cargo"));
    if !is_cargo
        || task
            .args
            .iter()
            .any(|arg| arg.starts_with("--message-format"))
    {
        return None;
    }
    let at = command_index(&task.args)?;
    let mut cargo = task.args.clone();
    cargo.insert(at + 1, FORMAT.to_owned());
    if matches!(cargo[at].as_str(), "test" | "t")
        && !cargo.iter().any(|arg| arg.starts_with("--color"))
    {
        // The tests print to a pipe now, where they would leave out their colors.
        if !cargo.iter().any(|arg| arg == "--") {
            cargo.push("--".to_owned());
        }
        cargo.push("--color=always".to_owned());
    }
    Some(cargo)
}

/// Where the command is among cargo's arguments, when it is one that
/// compiles.
fn command_index(args: &[String]) -> Option<usize> {
    let mut at = 0;
    while let Some(arg) = args.get(at) {
        if GLOBAL_WITH_VALUE.contains(&arg.as_str()) {
            at += 2;
        } else if arg.starts_with(['-', '+']) {
            at += 1;
        } else {
            return COMMANDS.contains(&arg.as_str()).then_some(at);
        }
    }
    None
}

/// What one line of cargo's output is.
#[derive(Debug, PartialEq, Eq)]
enum Line {
    /// A problem, with the text to show for it when cargo gave one.
    Message(Option<String>),
    /// Something for tools, such as a finished build, that nobody reads.
    Hidden,
    /// Anything else, which is the output of the programs cargo ran.
    Plain,
}

#[derive(Deserialize)]
struct Reason<'a> {
    #[serde(borrow)]
    reason: Cow<'a, str>,
    message: Option<Rendered>,
}

#[derive(Deserialize)]
struct Rendered {
    rendered: Option<String>,
}

fn classify(line: &str) -> Line {
    if !line.starts_with("{\"reason\"") {
        return Line::Plain;
    }
    match serde_json::from_str::<Reason>(line) {
        Ok(reason) if reason.reason == "compiler-message" => {
            Line::Message(reason.message.and_then(|message| message.rendered))
        }
        Ok(_) => Line::Hidden,
        Err(_) => Line::Plain,
    }
}

/// Runs as the helper when `args`, the program's arguments, ask for it:
/// `--vireo-cargo-task <sidecar> <cargo> <arguments>...`. Returns the code
/// to exit with, or `None` when the program was started for something else.
pub fn run(args: &[OsString]) -> Option<i32> {
    let [flag, sidecar, command @ ..] = args else {
        return None;
    };
    if flag != FLAG {
        return None;
    }
    let (program, rest) = command.split_first()?;
    Some(execute(
        program,
        rest,
        Path::new(sidecar),
        &mut io::stdout(),
    ))
}

/// Runs `program` with `args`, writes what it prints to `out` as a terminal
/// is to see it and appends its messages to the file `sidecar`. Returns
/// its exit code.
fn execute(program: &OsString, args: &[OsString], sidecar: &Path, out: &mut impl Write) -> i32 {
    let started = Command::new(program)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn();
    let mut child = match started {
        Ok(child) => child,
        Err(err) => {
            eprintln!("cannot run {}: {err}", program.to_string_lossy());
            return 127;
        }
    };
    let mut kept = OpenOptions::new()
        .create(true)
        .append(true)
        .open(sidecar)
        .ok();
    if let Some(stdout) = child.stdout.take() {
        let mut lines = BufReader::new(stdout);
        let mut line = Vec::new();
        while lines
            .read_until(b'\n', &mut line)
            .is_ok_and(|read| read > 0)
        {
            let shown = show(&line, kept.as_mut(), out);
            line.clear();
            if shown.is_err() {
                // The terminal is gone.
                let _ = child.kill();
                break;
            }
        }
    }
    child
        .wait()
        .ok()
        .and_then(|status| status.code())
        .unwrap_or(1)
}

/// Passes on one line of cargo's output.
pub(crate) fn show(line: &[u8], kept: Option<&mut File>, out: &mut impl Write) -> io::Result<()> {
    let kind = std::str::from_utf8(line).map_or(Line::Plain, |text| classify(text.trim_end()));
    match kind {
        Line::Plain => out.write_all(line)?,
        Line::Hidden => {}
        Line::Message(rendered) => {
            if let Some(kept) = kept {
                kept.write_all(line)?;
                if !line.ends_with(b"\n") {
                    kept.write_all(b"\n")?;
                }
            }
            if let Some(rendered) = rendered {
                out.write_all(rendered.as_bytes())?;
            }
        }
    }
    out.flush()
}

/// The messages a helper keeps, read while it is still writing them.
pub(crate) struct Sidecar {
    /// Removed when the sidecar is dropped.
    path: tempfile::TempPath,
    /// How much of the file was read.
    offset: u64,
    /// The start of a line whose end is not written yet.
    partial: Vec<u8>,
}

impl Sidecar {
    /// A new, empty file in the temporary folder, which the helper adds to. It is made here, with a
    /// name that is not known beforehand and for its owner alone, and not by the helper under a
    /// name that other users of the machine could guess and make a link of. `None` when there is
    /// no place for it, which leaves the task without its messages.
    pub fn new() -> Option<Self> {
        let path = tempfile::Builder::new()
            .prefix("vireo-cargo-")
            .suffix(".jsonl")
            .tempfile()
            .ok()?
            .into_temp_path();
        Some(Self {
            path,
            offset: 0,
            partial: Vec::new(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The complete lines written since the last call.
    pub fn lines(&mut self) -> Vec<String> {
        let Ok(mut file) = File::open(&self.path) else {
            return Vec::new();
        };
        let mut fresh = Vec::new();
        if file.seek(SeekFrom::Start(self.offset)).is_err() || file.read_to_end(&mut fresh).is_err()
        {
            return Vec::new();
        }
        self.offset += fresh.len() as u64;
        self.partial.extend(fresh);
        let Some(end) = self.partial.iter().rposition(|byte| *byte == b'\n') else {
            return Vec::new();
        };
        let rest = self.partial.split_off(end + 1);
        let complete = std::mem::replace(&mut self.partial, rest);
        String::from_utf8_lossy(&complete)
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::tasks::Source;

    fn cargo(args: &[&str]) -> Task {
        Task {
            source: Source::Cargo,
            name: "t".to_owned(),
            command: "cargo".to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            cwd: None,
            env: Vec::new(),
            group: None,
            default: false,
            matcher: MatcherKind::Rustc,
            scope: None,
        }
    }

    fn json_args(task: &Task) -> Option<Vec<String>> {
        json_task(task, Path::new("vireo"), Path::new("side.jsonl")).map(|task| {
            assert_eq!(task.command, "vireo");
            task.args
        })
    }

    #[test]
    fn a_compiling_command_runs_under_the_helper_with_json_messages() {
        let args = json_args(&cargo(&["clippy", "-p", "app"])).expect("a helper task");

        assert_eq!(
            args,
            [FLAG, "side.jsonl", "cargo", "clippy", FORMAT, "-p", "app"]
        );
    }

    #[test]
    fn a_toolchain_and_global_options_come_before_the_command() {
        let args = json_args(&cargo(&["+nightly", "-Z", "x", "--locked", "check"])).expect("task");

        assert_eq!(
            &args[3..],
            ["+nightly", "-Z", "x", "--locked", "check", FORMAT]
        );
    }

    #[test]
    fn tests_keep_their_colors() {
        let args = json_args(&cargo(&["test"])).expect("a helper task");
        assert_eq!(&args[3..], ["test", FORMAT, "--", "--color=always"]);

        let args = json_args(&cargo(&["test", "--", "--nocapture"])).expect("a helper task");
        assert_eq!(
            &args[3..],
            ["test", FORMAT, "--", "--nocapture", "--color=always"]
        );

        let args = json_args(&cargo(&["test", "--", "--color", "never"])).expect("a helper task");
        assert_eq!(&args[3..], ["test", FORMAT, "--", "--color", "never"]);
    }

    #[test]
    fn other_tasks_run_as_they_are() {
        // Programs that run take the terminal's output as theirs.
        assert_eq!(json_args(&cargo(&["run"])), None);
        assert_eq!(json_args(&cargo(&["fmt"])), None);
        assert_eq!(json_args(&cargo(&[])), None);
        // The task chose how cargo prints.
        assert_eq!(
            json_args(&cargo(&["build", "--message-format", "short"])),
            None
        );
        assert_eq!(
            json_args(&cargo(&["build", "--message-format=short"])),
            None
        );
        let mut other = cargo(&["build"]);
        other.command = "make".to_owned();
        assert_eq!(json_args(&other), None);
        let mut line = cargo(&["build"]);
        line.command = "cargo --locked".to_owned();
        assert_eq!(json_args(&line), None);
        let mut matched = cargo(&["build"]);
        matched.matcher = MatcherKind::Tsc;
        assert_eq!(json_args(&matched), None);
    }

    #[test]
    fn the_helper_task_is_the_same_task_for_everything_but_how_it_runs() {
        let task = cargo(&["check"]);

        let wrapped = json_task(&task, Path::new("vireo"), Path::new("side")).expect("a task");

        assert_eq!(wrapped.key(), task.key());
        assert_eq!(wrapped.label(), task.label());
        assert_eq!(wrapped.matcher, MatcherKind::RustcPanics);
    }

    #[test]
    fn lines_are_a_message_a_hidden_message_or_plain_output() {
        let message = r#"{"reason":"compiler-message","message":{"rendered":"error: x\n"}}"#;
        assert_eq!(
            classify(message),
            Line::Message(Some("error: x\n".to_owned()))
        );
        assert_eq!(
            classify(r#"{"reason":"compiler-message","message":{"rendered":null}}"#),
            Line::Message(None)
        );
        assert_eq!(
            classify(r#"{"reason":"compiler-artifact","package_id":"x"}"#),
            Line::Hidden
        );
        assert_eq!(
            classify(r#"{"reason":"build-finished","success":true}"#),
            Line::Hidden
        );
        assert_eq!(classify("running 3 tests"), Line::Plain);
        assert_eq!(
            classify(r#"{"type":"suite","event":"started"}"#),
            Line::Plain
        );
        assert_eq!(classify(r#"{"reason":"#), Line::Plain);
    }

    #[test]
    fn the_sidecar_gives_the_lines_that_are_complete() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut sidecar = Sidecar::new().expect("a file");
        sidecar.path =
            tempfile::TempPath::try_from_path(dir.path().join("messages.jsonl")).expect("a path");
        assert_eq!(sidecar.lines(), Vec::<String>::new());

        fs::write(sidecar.path(), "one\ntwo\nthr").expect("write");
        assert_eq!(sidecar.lines(), ["one", "two"]);
        assert_eq!(sidecar.lines(), Vec::<String>::new());

        let mut file = OpenOptions::new()
            .append(true)
            .open(sidecar.path())
            .expect("open");
        file.write_all(b"ee\nfour\n").expect("write");
        assert_eq!(sidecar.lines(), ["three", "four"]);
        drop(sidecar);
        assert!(!dir.path().join("messages.jsonl").exists());
    }

    #[test]
    fn a_sidecar_is_a_new_file_of_its_own_that_is_removed_with_it() {
        let first = Sidecar::new().expect("a file");
        let second = Sidecar::new().expect("a file");
        let (one, two) = (first.path().to_path_buf(), second.path().to_path_buf());

        assert_ne!(one, two);
        assert_eq!(fs::metadata(&one).expect("made").len(), 0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&one).expect("made").permissions().mode();
            assert_eq!(mode & 0o077, 0, "{mode:o}");
        }
        // The helper adds to it as it does to a file it made itself.
        let mut kept = OpenOptions::new().append(true).open(&one).expect("open");
        kept.write_all(b"a\n").expect("write");
        drop(first);
        assert!(!one.exists());
        assert!(two.exists());
    }

    /// Runs a failing `cargo check` under the helper's code and reads what
    /// a terminal and the workspace get from it.
    #[test]
    fn a_real_failing_check_shows_cargos_text_and_keeps_its_messages() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::create_dir(dir.path().join("src")).expect("mkdir");
        fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"broken\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .expect("write");
        fs::write(
            dir.path().join("src").join("main.rs"),
            "fn main() {\n    println!(\"{}\", missing(3));\n}\n",
        )
        .expect("write");
        let sidecar = dir.path().join("messages.jsonl");
        let mut shown = Vec::new();
        let args: Vec<OsString> = [
            "check",
            FORMAT,
            "--offline",
            "--manifest-path",
            &dir.path().join("Cargo.toml").to_string_lossy(),
            "--target-dir",
            &dir.path().join("target").to_string_lossy(),
        ]
        .iter()
        .map(OsString::from)
        .collect();

        let code = execute(&OsString::from("cargo"), &args, &sidecar, &mut shown);

        assert_eq!(code, 101);
        let shown = String::from_utf8(shown).expect("text");
        assert!(shown.contains("E0425"), "{shown}");
        assert!(shown.contains("cannot find function `missing`"), "{shown}");
        assert!(!shown.contains("\"reason\""), "{shown}");
        let kept = fs::read_to_string(&sidecar).expect("a file");
        // The error and the note that closes the run.
        let messages: Vec<_> = kept.lines().collect();
        assert_eq!(messages.len(), 2, "{kept}");
        assert!(messages[0].contains("\"E0425\""));
    }

    #[test]
    fn a_program_that_is_missing_fails_like_a_shell_would() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut shown = Vec::new();

        let code = execute(
            &OsString::from("vireo-no-such-program"),
            &[],
            &dir.path().join("messages.jsonl"),
            &mut shown,
        );

        assert_eq!(code, 127);
    }

    #[test]
    fn the_helper_only_answers_to_its_own_flag() {
        assert_eq!(run(&[]), None);
        assert_eq!(run(&[OsString::from("--startup-time")]), None);
        assert_eq!(run(&[OsString::from(FLAG), OsString::from("file")]), None);
    }
}
