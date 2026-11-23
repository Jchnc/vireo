//! Tasks: commands that build, test or run a project, found in its
//! manifests or written in `.vireo/tasks.json`, and the problems their
//! output reports.
//!
//! Everything here is plain data and parsing, without windows or processes:
//! `detect` reads the manifests, `config` reads the project's own tasks,
//! `matcher` finds problems in output and `store` keeps them by task; `pick`
//! orders lists and chooses the default tasks, `place` finds a problem's
//! span in a file and `status` words how a run ended. The workspace runs the
//! tasks in terminal sessions and shows what is found.

use std::path::PathBuf;

use vireo_terminal::ShellKind;

pub(crate) mod ansi;
pub(crate) mod config;
pub(crate) mod detect;
pub(crate) mod matcher;
pub(crate) mod pick;
pub(crate) mod place;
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
        }
    }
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
}

impl Task {
    /// What identifies the task across runs.
    pub fn key(&self) -> String {
        format!("{}:{}", self.source.label(), self.name)
    }

    /// The name in lists: `cargo: build`.
    pub fn label(&self) -> String {
        format!("{}: {}", self.source.label(), self.name)
    }

    /// The command line for a shell of `kind`.
    pub fn command_line(&self, kind: ShellKind) -> String {
        let mut line = self.command.clone();
        for arg in &self.args {
            line.push(' ');
            line.push_str(&kind.quote(arg));
        }
        line
    }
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
        }
    }

    #[test]
    fn tasks_are_named_by_source_and_name() {
        let task = task("cargo", &["build"]);

        assert_eq!(task.key(), "cargo:build");
        assert_eq!(task.label(), "cargo: build");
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
    fn project_tasks_list_before_the_detected_ones() {
        assert!(Source::Project < Source::Cargo);
        assert!(Source::Cargo < Source::Just);
    }
}
