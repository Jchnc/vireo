//! Runs the `git` executable for the operations gix does not cover (index and commit writes).

use std::ffi::{OsStr, OsString};
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use crate::error::GitError;

/// Variables that would redirect git to another repository. Hooks and shells export them, and a
/// child that inherited them would stage into the wrong index.
pub const REDIRECTING_VARS: &[&str] = &[
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_WORK_TREE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_PREFIX",
    "GIT_NAMESPACE",
];

/// `CREATE_NO_WINDOW`: keeps a console from flashing for each spawned git.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A finished git process.
pub(crate) struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub success: bool,
    pub code: Option<i32>,
}

impl Output {
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim().to_owned()
    }

    /// What git said about a failure. `git commit` reports some failures on stdout only.
    fn message(&self) -> String {
        let err = String::from_utf8_lossy(&self.stderr).trim().to_owned();
        if err.is_empty() {
            self.stdout_text()
        } else {
            err
        }
    }
}

/// Builds a git command for `workdir` with a scrubbed environment. `read_only` commands must not
/// take the index lock, so they never fight with a concurrent write.
pub(crate) fn command(workdir: &Path, read_only: bool) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(workdir).arg("--no-pager");
    for var in REDIRECTING_VARS {
        cmd.env_remove(var);
    }
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        // Paths come from the file tree: `*`, `[` or `:` in a name must not act as pathspec magic.
        .env("GIT_LITERAL_PATHSPECS", "1");
    if read_only {
        cmd.env("GIT_OPTIONAL_LOCKS", "0");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(test)]
    tests_env::apply(&mut cmd);
    cmd
}

/// Runs git and returns its output whatever the exit status.
pub(crate) fn run<S: AsRef<OsStr>>(
    workdir: &Path,
    args: &[S],
    stdin: Option<&[u8]>,
    read_only: bool,
) -> Result<Output, GitError> {
    spawn(command(workdir, read_only), args, stdin)
}

/// Like [`run`] for commands that pass pathspecs of their own to other git commands, such as
/// `git stash`, which asks for `:/`: literal pathspecs would make those fail.
pub(crate) fn run_internal<S: AsRef<OsStr>>(
    workdir: &Path,
    args: &[S],
) -> Result<Output, GitError> {
    let mut cmd = command(workdir, false);
    cmd.env_remove("GIT_LITERAL_PATHSPECS");
    spawn(cmd, args, None)
}

fn spawn<S: AsRef<OsStr>>(
    mut cmd: Command,
    args: &[S],
    stdin: Option<&[u8]>,
) -> Result<Output, GitError> {
    cmd.args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|err| spawn_error(&err))?;
    if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
        // A write error means git already gave up; its stderr explains why.
        let _ = pipe.write_all(data);
    }
    let out = child
        .wait_with_output()
        .map_err(|err| GitError::Io(err.to_string()))?;
    Ok(Output {
        stdout: out.stdout,
        stderr: out.stderr,
        success: out.status.success(),
        code: out.status.code(),
    })
}

pub(crate) fn spawn_error(err: &std::io::Error) -> GitError {
    if err.kind() == ErrorKind::NotFound {
        GitError::GitNotFound
    } else {
        GitError::Io(err.to_string())
    }
}

/// Starts a read-only git whose output is read as it is written, for a result too long to wait
/// for. The caller reads the output and the errors, and kills the process when it is done early.
pub(crate) fn spawn_streaming<S: AsRef<OsStr>>(
    workdir: &Path,
    args: &[S],
) -> Result<Child, GitError> {
    command(workdir, true)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| spawn_error(&err))
}

/// Like [`run`], turning a failing exit status into [`GitError::Command`].
pub(crate) fn run_checked<S: AsRef<OsStr>>(
    workdir: &Path,
    args: &[S],
    stdin: Option<&[u8]>,
    read_only: bool,
) -> Result<Output, GitError> {
    let out = run(workdir, args, stdin, read_only)?;
    if out.success {
        Ok(out)
    } else {
        Err(command_error(args, &out))
    }
}

pub(crate) fn command_error<S: AsRef<OsStr>>(args: &[S], out: &Output) -> GitError {
    GitError::Command {
        args: describe(args),
        message: out.message(),
    }
}

/// The arguments up to `--`, so an error never prints thousands of paths.
fn describe<S: AsRef<OsStr>>(args: &[S]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for arg in args {
        let arg = arg.as_ref();
        if arg == "--" {
            parts.push("-- ...".to_owned());
            break;
        }
        parts.push(arg.to_string_lossy().into_owned());
    }
    parts.join(" ")
}

/// Splits `items` into groups whose total length stays under the Windows command line limit.
pub(crate) fn chunks(items: &[OsString]) -> Vec<&[OsString]> {
    const BUDGET: usize = 16 * 1024;
    let mut groups = Vec::new();
    let (mut start, mut used) = (0, 0);
    for (index, item) in items.iter().enumerate() {
        let len = item.len() + 1;
        if index > start && used + len > BUDGET {
            groups.push(&items[start..index]);
            start = index;
            used = 0;
        }
        used += len;
    }
    if start < items.len() {
        groups.push(&items[start..]);
    }
    groups
}

/// Environment the tests give every spawned git, so the user's own config is never read or
/// written. Thread-local because tests run in parallel and setting process variables is unsafe.
#[cfg(test)]
pub(crate) mod tests_env {
    use std::cell::RefCell;
    use std::process::Command;

    thread_local! {
        static VARS: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    }

    pub fn set(vars: Vec<(String, String)>) {
        VARS.with(|v| *v.borrow_mut() = vars);
    }

    pub fn apply(cmd: &mut Command) {
        // `git commit` hands its own author to hooks; a test must not inherit that identity.
        for var in [
            "GIT_AUTHOR_NAME",
            "GIT_AUTHOR_EMAIL",
            "GIT_AUTHOR_DATE",
            "GIT_COMMITTER_NAME",
            "GIT_COMMITTER_EMAIL",
            "GIT_COMMITTER_DATE",
        ] {
            cmd.env_remove(var);
        }
        VARS.with(|v| {
            for (key, value) in v.borrow().iter() {
                cmd.env(key, value);
            }
        });
    }
}
