//! Tasks: commands that build, test or run a project, found in its
//! manifests or written in `.vireo/tasks.json`, and the problems their
//! output reports.
//!
//! Everything here is plain data and parsing, without windows, and processes
//! only in `cargo_task`, which runs as one:
//! `detect` reads the manifests, `config` reads the project's own tasks,
//! `matcher` finds problems in output and `store` keeps them by task; `pick`
//! orders lists and chooses the default tasks, `place` finds a problem's
//! span in a file and `status` words how a run ended. The workspace runs the
//! tasks in terminal sessions and shows what is found.

use std::path::{Path, PathBuf};

use vireo_terminal::ShellKind;

pub(crate) mod ansi;
pub mod cargo_task;
pub(crate) mod config;
pub(crate) mod detect;
pub(crate) mod extension;
pub(crate) mod matcher;
pub(crate) mod merge;
pub(crate) mod pick;
pub(crate) mod place;
pub(crate) mod runnable;
pub(crate) mod status;
pub(crate) mod store;

pub(crate) use matcher::MatcherKind;

/// What a task is for, which picks the one Ctrl+Shift+B and the test
/// command run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    Build,
    Test,
}

/// Where a task was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Source {
    /// `.vireo/tasks.json`.
    Project,
    Cargo,
    Npm,
    Pnpm,
    Yarn,
    Make,
    Just,
    /// A play button in an editor's gutter.
    Run,
    /// The Test Explorer.
    Test,
    /// A task or a terminal an extension adds.
    Extension,
}

impl Source {
    /// The name shown before the task's own.
    pub fn label(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Cargo => "cargo",
            Self::Npm => "npm",
            Self::Pnpm => "pnpm",
            Self::Yarn => "yarn",
            Self::Make => "make",
            Self::Just => "just",
            Self::Run => "run",
            Self::Test => "tests",
            Self::Extension => "extension",
        }
    }
}

/// The folder of a window of several that a task belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Scope {
    /// What the folder is called in lists.
    pub name: String,
    pub root: PathBuf,
}

/// A command the project can run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Task {
    pub source: Source,
    pub name: String,
    /// The program, or for tasks of the project a command line the shell
    /// takes as it is.
    pub command: String,
    /// Arguments, each one word.
    pub args: Vec<String>,
    /// Where it runs; the project's folder when `None`.
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub group: Option<Group>,
    /// Whether it is the one its group runs without asking.
    pub default: bool,
    /// How to read its output for problems.
    pub matcher: MatcherKind,
    /// The folder it was found in, in a window that has several; the tasks of
    /// the same name in two folders are two tasks. `None` in a window of one
    /// folder, where its folder is the only one there is.
    pub scope: Option<Scope>,
}

impl Task {
    /// What identifies the task across runs.
    pub fn key(&self) -> String {
        match &self.scope {
            Some(scope) => format!("{}@{}", self.local_key(), scope.name),
            None => self.local_key(),
        }
    }

    /// What identifies the task within its folder, which is how a file of that folder names
    /// it, whatever the window holds besides.
    pub fn local_key(&self) -> String {
        format!("{}:{}", self.source.label(), self.name)
    }

    /// The name in lists: `cargo: build`.
    pub fn label(&self) -> String {
        match self.source {
            // Named after its extension already: `Release Helper: Run checks`.
            Source::Extension => self.name.clone(),
            _ => format!("{}: {}", self.source.label(), self.name),
        }
    }

    /// The command line for a shell of `kind`, as the lists show it.
    pub fn command_line(&self, kind: ShellKind) -> String {
        self.line(self.command.clone(), kind)
    }

    /// The command line to run in `cwd` for a shell of `kind`: a program
    /// given as the path of a file with spaces in it is quoted for the shell.
    pub fn launch_line(&self, kind: ShellKind, cwd: &Path) -> String {
        let command = match spaced_program(&self.command, |path| cwd.join(path).is_file()) {
            Some(end) => format!(
                "{}{}",
                kind.program(&self.command[..end]),
                &self.command[end..]
            ),
            None => self.command.clone(),
        };
        self.line(command, kind)
    }

    fn line(&self, mut line: String, kind: ShellKind) -> String {
        for arg in &self.args {
            line.push(' ');
            line.push_str(&kind.quote(arg));
        }
        line
    }
}

/// How many word ends of a command are tried as the end of a program.
const PROGRAM_WORDS: usize = 8;

/// Where the program of `command` ends when it is written unquoted as the
/// path of a file with spaces in it, such as `C:\Program Files\Git\bin\git.exe
/// status`. `is_file` says whether a path is a file. A command that starts
/// with a quote, or whose first word is already the program, needs nothing.
/// Of several prefixes that are files, the longest is the program.
fn spaced_program(command: &str, is_file: impl Fn(&str) -> bool) -> Option<usize> {
    if command.starts_with(['"', '\'']) {
        return None;
    }
    let ends = command
        .match_indices(char::is_whitespace)
        .map(|(end, _)| end)
        .chain(std::iter::once(command.len()))
        .take(PROGRAM_WORDS);
    // The longest one that is a file: a folder's first word may be one too.
    let program = ends
        .filter(|&end| end > 0 && is_file(&command[..end]))
        .last()?;
    command[..program]
        .contains(char::is_whitespace)
        .then_some(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(command: &str, args: &[&str]) -> Task {
        Task {
            source: Source::Cargo,
            name: "build".to_owned(),
            command: command.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            cwd: None,
            env: Vec::new(),
            group: Some(Group::Build),
            default: true,
            matcher: MatcherKind::Rustc,
            scope: None,
        }
    }

    #[test]
    fn tasks_are_named_by_source_and_name() {
        let task = task("cargo", &["build"]);

        assert_eq!(task.key(), "cargo:build");
        assert_eq!(task.label(), "cargo: build");
    }

    #[test]
    fn the_same_task_of_two_folders_is_two_tasks() {
        let mut api = task("cargo", &["build"]);
        api.scope = Some(Scope {
            name: "api".to_owned(),
            root: PathBuf::from("/w/api"),
        });
        let mut web = api.clone();
        web.scope = Some(Scope {
            name: "web".to_owned(),
            root: PathBuf::from("/w/web"),
        });

        assert_eq!(api.key(), "cargo:build@api");
        assert_eq!(web.key(), "cargo:build@web");
        assert_eq!(api.label(), "cargo: build");
    }

    #[test]
    fn the_command_line_quotes_arguments_for_the_shell() {
        let task = task("cargo", &["test", "two words", "--", "it's"]);

        assert_eq!(
            task.command_line(ShellKind::Posix),
            r"cargo test 'two words' -- 'it'\''s'"
        );
        assert_eq!(
            task.command_line(ShellKind::PowerShell),
            "cargo test 'two words' -- 'it''s'"
        );
        assert_eq!(
            task.command_line(ShellKind::Cmd),
            r#"cargo test "two words" -- "it's""#
        );
    }

    #[test]
    fn a_shorter_path_that_is_a_file_does_not_end_the_program_early() {
        // The first word of a user folder can name a file of its own.
        let files =
            |path: &str| matches!(path, r"C:\Users\Ada" | r"C:\Users\Ada Doe\app\vireo.exe");
        let command = r"C:\Users\Ada Doe\app\vireo.exe --flag";

        let end = spaced_program(command, files).expect("the program has spaces");

        assert_eq!(&command[..end], r"C:\Users\Ada Doe\app\vireo.exe");
    }

    #[test]
    fn a_program_path_with_spaces_is_quoted_for_the_shell() {
        let files = |path: &str| path == r"C:\Program Files\Git\git.exe";
        let command = r"C:\Program Files\Git\git.exe status";

        let end = spaced_program(command, files).expect("the program has spaces");
        assert_eq!(&command[..end], r"C:\Program Files\Git\git.exe");
        assert_eq!(
            ShellKind::PowerShell.program(&command[..end]),
            r"& 'C:\Program Files\Git\git.exe'"
        );
        assert_eq!(
            ShellKind::Cmd.program(&command[..end]),
            r#""C:\Program Files\Git\git.exe""#
        );
        // Alone, or already quoted, or a plain word: left as written.
        assert_eq!(
            spaced_program(r"C:\Program Files\Git\git.exe", files),
            Some(command.len() - " status".len())
        );
        assert_eq!(
            spaced_program(r#""C:\Program Files\git.exe" log"#, files),
            None
        );
        assert_eq!(spaced_program("cargo build", |path| path == "cargo"), None);
        assert_eq!(spaced_program("cargo build", |_| false), None);
    }

    #[test]
    fn project_tasks_list_before_the_detected_ones() {
        assert!(Source::Project < Source::Cargo);
        assert!(Source::Cargo < Source::Just);
    }
}
