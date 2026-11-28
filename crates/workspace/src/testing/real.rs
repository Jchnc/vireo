//! Tests that drive the real test tools, which are not installed everywhere.
//!
//! Each one writes a small project into a folder whose name has spaces in
//! it, lists its tests as the Test Explorer does, runs them as the
//! workspace does and reads what they print. The workspace runs a test
//! command through the user's shell in a terminal; [`Explorer::run_until`] runs
//! the very same command line through the same kind of shell, with the
//! output of both streams read line by line, so that quoting and parsing
//! meet the real tool. [`Explorer::in_terminal`] reads the lines from the
//! screen of a terminal instead, as the workspace does.
//!
//! A test whose tool is missing says so and passes, and every one is
//! ignored by default: run them with `cargo test -- --ignored`, with the
//! tools on the `PATH`. The tools a project installs itself, Vitest, Jest
//! and Mocha, are looked for in the folder named by `VIREO_REAL_JS`, which
//! holds a `node_modules` with them.

mod bun;
mod dart;
mod deno;
mod dotnet;
mod elixir;
mod go;
mod jest;
mod js_tools;
mod mocha;
mod node;
mod php;
mod playwright;
mod pytest;
mod ruby;
mod rust;
mod terminal;
mod unittest;
mod vitest;

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, PipeReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use tempfile::TempDir;
use vireo_terminal::{ShellKind, Terminal, TerminalEvent, TerminalOptions, shell_kind};

use super::model::{Event, Outcome, Status, Suite, TestCase};
use super::runner::{self, OutputParser, Selection, TestRunner};

/// How long a run of a real tool may take before the test gives up on it.
const RUN_LIMIT: Duration = Duration::from_secs(240);

/// Whether the programs are all there; otherwise says which one is not and
/// that the test is skipped, so that the caller returns.
pub(super) fn available(programs: &[&str]) -> bool {
    match programs
        .iter()
        .find(|program| which::which(program).is_err())
    {
        Some(program) => {
            eprintln!("skipped: {program} was not found on the PATH");
            false
        }
        None => true,
    }
}

/// The folder with the JavaScript tools installed, when there is one.
pub(super) fn javascript_tools() -> Option<PathBuf> {
    let dir = std::env::var_os("VIREO_REAL_JS").map(PathBuf::from)?;
    if dir.join("node_modules").is_dir() {
        Some(dir)
    } else {
        eprintln!("skipped: {} has no node_modules", dir.display());
        None
    }
}

/// The row, counted from 0, of the first line of `source` with `text`.
pub(super) fn row(source: &str, text: &str) -> usize {
    source
        .lines()
        .position(|line| line.contains(text))
        .expect("the text is in the source")
}

/// The line, counted from 1, as a failure's place says it.
pub(super) fn line_of(source: &str, text: &str) -> u32 {
    u32::try_from(row(source, text) + 1).expect("a small file")
}

/// A project written into a scratch folder, which is removed with it.
pub(super) struct Project {
    _scratch: TempDir,
    root: PathBuf,
}

impl Project {
    /// An empty project called `name` in the system's temporary folder.
    pub fn new(name: &str) -> Self {
        Self::in_folder(&std::env::temp_dir(), name)
    }

    /// An empty project called `name` inside `base`, so that the tools
    /// installed there are found from it.
    pub fn in_folder(base: &Path, name: &str) -> Self {
        let scratch = tempfile::Builder::new()
            .prefix("vireo real ")
            .tempdir_in(base)
            .expect("a scratch folder");
        let root = scratch.path().join(format!("{name} project"));
        std::fs::create_dir_all(&root).expect("a project folder");
        Self {
            _scratch: scratch,
            root,
        }
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Writes `text` to `file`, which is relative to the project.
    pub fn write(&self, file: &str, text: &str) -> &Self {
        let path = self.root.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("a folder");
        }
        std::fs::write(path, text).expect("a file");
        self
    }
}

/// One command of a run, as it ended.
pub(super) struct Ran {
    /// Every line it printed, from both streams.
    pub output: Vec<String>,
    /// `None` when it was stopped.
    pub code: Option<i32>,
}

impl Ran {
    pub fn said(&self) -> String {
        self.output.join("\n")
    }
}

/// The tests of one project of one tool, listed and run as the Test
/// Explorer does.
pub(super) struct Explorer {
    runner: &'static dyn TestRunner,
    dir: PathBuf,
    suite: Suite,
    /// Whether runs go through a terminal rather than a pipe.
    terminal: bool,
}

impl Explorer {
    /// Lists the tests of the tool called `id` in the project at `dir`,
    /// which it must detect.
    pub fn list(dir: &Path, id: &str) -> Self {
        let found = runner::detected(dir)
            .into_iter()
            .find(|found| found.runner.id() == id && found.project.is_empty())
            .unwrap_or_else(|| panic!("{id} does not detect {}", dir.display()));
        let mut cases = found
            .runner
            .discover(dir, &AtomicBool::new(false))
            .unwrap_or_else(|error| panic!("{id} could not list: {error}"));
        for case in &mut cases {
            case.project.clone_from(&found.project);
        }
        Self {
            runner: found.runner,
            dir: dir.to_path_buf(),
            suite: Suite::new(cases, &Suite::default()),
            terminal: false,
        }
    }

    /// The explorer, which runs in a terminal from now on.
    pub fn in_terminal(mut self) -> Self {
        self.terminal = true;
        self
    }

    /// What each test did, without the times: its name, status, and the
    /// message and place of its failure.
    pub fn results(&self) -> Vec<String> {
        self.cases()
            .iter()
            .enumerate()
            .map(|(index, case)| {
                let outcome = self.suite.outcome(index);
                let failure = outcome
                    .failure
                    .as_ref()
                    .map(|failure| (&failure.message, &failure.place));
                format!("{} {:?} {failure:?}", case.filter, outcome.status)
            })
            .collect()
    }

    pub fn cases(&self) -> &[TestCase] {
        self.suite.cases()
    }

    /// The tree as a person reads it: each test with the groups above it,
    /// the tool's own group left out.
    pub fn tree(&self) -> Vec<String> {
        self.cases().iter().map(TestCase::full_name).collect()
    }

    /// The position of the one case selected by `filter`.
    pub fn index(&self, filter: &str) -> usize {
        self.cases()
            .iter()
            .position(|case| case.filter == filter)
            .unwrap_or_else(|| {
                let filters: Vec<&str> = self.cases().iter().map(|c| c.filter.as_str()).collect();
                panic!("no test selected by {filter:?} in {filters:#?}")
            })
    }

    pub fn outcome(&self, filter: &str) -> &Outcome {
        self.suite.outcome(self.index(filter))
    }

    pub fn status(&self, filter: &str) -> Status {
        self.outcome(filter).status
    }

    /// What each test last did, one line each, for the message of a failed
    /// assertion.
    pub fn summary(&self) -> String {
        let mut text = String::new();
        for (index, case) in self.cases().iter().enumerate() {
            let outcome = self.suite.outcome(index);
            let at = case.location.as_ref().map_or_else(String::new, |at| {
                format!(
                    " @{}:{}",
                    at.file
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                    at.line + 1
                )
            });
            let _ = write!(
                text,
                "
{:?} {:?} {:?}{at}",
                case.filter, outcome.status, outcome.took
            );
            if let Some(failure) = &outcome.failure {
                let _ = write!(
                    text,
                    "
    {:?} {:?}",
                    failure.message, failure.place
                );
            }
        }
        text
    }

    /// Runs every test.
    pub fn run_all(&mut self) -> Vec<Ran> {
        self.run_where(|_| true)
    }

    /// Runs the tests selected by the filters `filters`.
    pub fn run_filters(&mut self, filters: &[&str]) -> Vec<Ran> {
        self.run_where(|case| filters.contains(&case.filter.as_str()))
    }

    /// Runs the tests that `pick` takes, as the panel's buttons do: in one
    /// command for each tool and project.
    pub fn run_where(&mut self, pick: impl Fn(&TestCase) -> bool) -> Vec<Ran> {
        self.run_until(pick, |_| false)
    }

    /// Runs the tests that `pick` takes and stops the command at the first
    /// line `stop` is true of, as Stop does.
    pub fn run_until(
        &mut self,
        pick: impl Fn(&TestCase) -> bool,
        stop: impl Fn(&str) -> bool,
    ) -> Vec<Ran> {
        let indices: Vec<usize> = (0..self.suite.len())
            .filter(|index| pick(&self.suite.cases()[*index]))
            .collect();
        let batches = runner::batches(&self.suite, &indices);
        self.suite.mark(indices.iter().copied(), Status::Running);
        let mut ran = Vec::new();
        for batch in batches {
            let task = {
                let cases: Vec<&TestCase> = batch
                    .cases
                    .iter()
                    .map(|index| &self.suite.cases()[*index])
                    .collect();
                self.runner.command(
                    &self.dir,
                    &Selection {
                        cases,
                        whole: batch.whole,
                        everything: batch.everything,
                    },
                )
            };
            self.suite.focus(self.runner.id(), &batch.project);
            let line = task.launch_line(shell(), &self.dir);
            let mut parser = self.runner.parser(&self.dir);
            let (output, code) = if self.terminal {
                self.drive_terminal(&line, &task.env, &mut parser, &stop)
            } else {
                self.drive_pipe(&line, &task.env, &mut *parser, &stop)
            };
            let events = parser.finish();
            self.apply(&events);
            self.suite.settle();
            ran.push(Ran { output, code });
        }
        ran
    }

    /// Runs `line` in the shell with its output in a pipe, line by line.
    fn drive_pipe(
        &mut self,
        line: &str,
        env: &[(String, String)],
        parser: &mut dyn OutputParser,
        stop: &impl Fn(&str) -> bool,
    ) -> (Vec<String>, Option<i32>) {
        let started = Instant::now();
        let (mut child, reader) = launch(line, env, &self.dir);
        let mut output = Vec::new();
        let mut stopped = false;
        let mut bytes = Vec::new();
        let mut reader = BufReader::new(reader);
        while read_line(&mut reader, &mut bytes) {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let text = text.trim_end_matches(['\r', '\n']).to_owned();
            let events = parser.feed(&text);
            self.apply(&events);
            output.push(text.clone());
            if !stopped && stop(&text) {
                stopped = true;
                end(&mut child);
            }
            assert!(started.elapsed() < RUN_LIMIT, "{line} ran too long");
        }
        let code = child
            .wait()
            .ok()
            .and_then(|status| status.code())
            .filter(|_| !stopped);
        (output, code)
    }

    /// Runs `line` in a terminal, a pseudo-terminal that is not shown, and
    /// reads its lines as the workspace does: from the screen, where the
    /// lines the terminal wrapped are joined and the escape sequences are
    /// gone.
    fn drive_terminal(
        &mut self,
        line: &str,
        env: &[(String, String)],
        parser: &mut Box<dyn OutputParser>,
        stop: &impl Fn(&str) -> bool,
    ) -> (Vec<String>, Option<i32>) {
        let options = TerminalOptions {
            working_dir: Some(self.dir.clone()),
            env: env.to_vec(),
            command: Some(line.to_owned()),
            ..TerminalOptions::default()
        };
        let (sender, events) = mpsc::channel();
        let mut terminal = Terminal::spawn(&options, move |event| {
            let _ = sender.send(event);
        })
        .expect("a terminal starts");
        let mut reader = terminal.output_reader();
        let started = Instant::now();
        let mut output = Vec::new();
        let mut stopped = false;
        let code = loop {
            let exited = match events.recv_timeout(Duration::from_millis(40)) {
                Ok(TerminalEvent::Exited(status)) => Some(status),
                Ok(_) | Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(None),
            };
            let read = terminal.read_output(&mut reader, 2000, exited.is_some());
            if read.restarted {
                // The lines come again from the top, as the workspace reads
                // them: the parser starts over.
                *parser = self.runner.parser(&self.dir);
                output.clear();
            }
            for text in read.lines {
                let found = parser.feed(&text);
                self.apply(&found);
                if !stopped && stop(&text) {
                    stopped = true;
                    terminal.kill();
                }
                output.push(text);
            }
            if let Some(status) = exited {
                break status.filter(|_| !stopped);
            }
            assert!(started.elapsed() < RUN_LIMIT, "{line} ran too long");
        };
        (output, code)
    }

    /// Takes in what a run printed, as the panel does.
    fn apply(&mut self, events: &[Event]) {
        if let Some(suite) = self.suite.with_declared(events) {
            self.suite = suite;
        }
        for event in events {
            self.suite.apply(event);
        }
    }
}

/// The kind of shell the terminal starts here.
fn shell() -> ShellKind {
    shell_kind(&TerminalOptions::default())
}

/// The program of the shell that runs a command line, and the arguments
/// that make it run one.
fn shell_program(kind: ShellKind, line: &str) -> (PathBuf, Vec<String>) {
    match kind {
        ShellKind::PowerShell => {
            let program = which::which("pwsh")
                .or_else(|_| which::which("powershell"))
                .expect("PowerShell");
            (
                program,
                vec!["-NoLogo".into(), "-Command".into(), line.into()],
            )
        }
        ShellKind::Cmd => (
            PathBuf::from("cmd.exe"),
            vec!["/d".into(), "/c".into(), line.into()],
        ),
        ShellKind::Posix => (PathBuf::from("sh"), vec!["-c".into(), line.into()]),
    }
}

/// Starts `line` in the shell, in `dir`, with both its streams in the one
/// pipe, whose reading end it returns.
fn launch(line: &str, env: &[(String, String)], dir: &Path) -> (Child, PipeReader) {
    let (program, args) = shell_program(shell(), line);
    let (reader, writer) = std::io::pipe().expect("a pipe");
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(dir)
        // What a terminal gives a program: output that is not held back.
        .env("PYTHONUNBUFFERED", "1")
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(writer.try_clone().expect("a pipe"))
        .stderr(writer);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000);
    }
    let child = command.spawn().expect("the shell starts");
    // The pipe ends when the shell's programs do, which needs this side's
    // writers closed.
    drop(command);
    (child, reader)
}

/// Reads up to the next line end into `bytes`; whether there was a line.
fn read_line(reader: &mut impl BufRead, bytes: &mut Vec<u8>) -> bool {
    bytes.clear();
    reader.read_until(b'\n', bytes).is_ok_and(|read| read > 0)
}

/// Ends `child` and the programs it started, as closing a terminal does.
fn end(child: &mut Child) {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}
