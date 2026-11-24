//! Asking a tool for the text it prints about a code, and saying so when it cannot.

use crate::{Env, Output, RunError};

/// Why a tool gave no text.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The program is not installed.
    Missing,
    /// The tool answered that it does not know the code.
    Unknown,
    /// Anything else, with the reason.
    Other(String),
}

/// A tool to ask, and what to call it.
pub(crate) struct Tool<'a> {
    /// Folder of the cache that keeps its texts.
    pub scope: &'a str,
    /// The program to run.
    pub program: &'a str,
    /// Its arguments, which end with the code.
    pub args: &'a [&'a str],
    /// What the tool is called in what is said to the user, such as `rustc`.
    pub name: &'a str,
    /// Whether `output` says that the code is not one the tool knows.
    pub unknown: fn(&Output) -> bool,
}

impl Tool<'_> {
    /// The command as the user would type it.
    pub(crate) fn command(&self) -> String {
        std::iter::once(self.program)
            .chain(self.args.iter().copied())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The text the tool prints for `key`, from the cache when it was asked before.
    pub(crate) fn read(&self, env: Env<'_>, key: &str) -> Result<String, Failure> {
        if let Some(text) = env.cache.get(self.scope, key) {
            return Ok(text);
        }
        let output = env
            .runner
            .run(self.program, self.args)
            .map_err(|err| match err {
                RunError::Missing => Failure::Missing,
                RunError::TimedOut => Failure::Other("it took too long to answer".to_owned()),
                RunError::Failed(reason) => Failure::Other(reason),
            })?;
        if (self.unknown)(&output) {
            return Err(Failure::Unknown);
        }
        let text = output.stdout.trim();
        if !output.success || text.is_empty() {
            let reason = output.stderr.lines().find(|line| !line.trim().is_empty());
            return Err(Failure::Other(
                reason.unwrap_or("it printed nothing").trim().to_owned(),
            ));
        }
        env.cache.put(self.scope, key, text);
        Ok(text.to_owned())
    }

    /// What to show in place of the text: an alert in Markdown that says what went wrong and,
    /// where there is one, how to put it right.
    pub(crate) fn note(&self, failure: &Failure, code: &str) -> String {
        let name = self.name;
        match failure {
            Failure::Missing => format!(
                "> [!WARNING]\n> `{name}` was not found on this machine, so its explanation of `{code}` \
                 cannot be read here. Install Rust with [rustup](https://rustup.rs) and it will \
                 show up in this panel."
            ),
            Failure::Unknown => format!(
                "> [!NOTE]\n> `{name}` does not know `{code}`. It may come from another tool, or \
                 from a newer toolchain than the one installed here."
            ),
            Failure::Other(reason) => format!(
                "> [!WARNING]\n> `{}` did not give an explanation: {reason}.",
                self.command()
            ),
        }
    }
}
