//! Runs the `git` executable for the operations gix does not cover (index and commit writes), on
//! this machine or, through a [`Runner`], on another.

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};

use crate::error::GitError;
use crate::guard;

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
#[derive(Debug, Clone, Default)]
pub struct Output {
    /// What git printed.
    pub stdout: Vec<u8>,
    /// What git said on its error output.
    pub stderr: Vec<u8>,
    /// Whether it exited with success.
    pub success: bool,
    /// Its exit code, when it had one.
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

/// One git command, as a [`Runner`] is asked to run it.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// The arguments after `git`.
    pub args: &'a [OsString],
    /// What git reads on its standard input.
    pub stdin: Option<&'a [u8]>,
    /// The command only reads, so it must not take the index lock and fight with a concurrent
    /// write.
    pub read_only: bool,
    /// Paths in the arguments are names of files: `*`, `[` or `:` in them must not act as
    /// pathspec magic. Off for commands that pass pathspecs of their own to other git commands.
    pub literal_pathspecs: bool,
}

/// A git command whose output is read as it is written.
pub trait Streaming: Send {
    /// What git prints.
    fn stdout(&mut self) -> &mut dyn BufRead;

    /// Waits for git to end and reports how, with what it said on its error output.
    fn finish(&mut self) -> Output;

    /// Ends git, which is blocked writing to a pipe nobody reads any more.
    fn kill(&mut self);
}

/// Runs git somewhere: on this machine, or on another that is reached over the network. The
/// folder it is given is one this machine knows, so a runner for another machine maps it.
pub trait Runner: Send + Sync + 'static {
    /// Runs `git` in the folder `workdir` and returns its output whatever the exit status.
    ///
    /// # Errors
    /// Fails when git cannot be started, [`GitError::GitNotFound`] when it is not installed.
    fn run(&self, workdir: &Path, request: &Request<'_>) -> Result<Output, GitError>;

    /// Starts a read-only git whose output is read as it is written, for a result too long to
    /// wait for.
    ///
    /// # Errors
    /// Fails when git cannot be started.
    fn stream(&self, workdir: &Path, args: &[OsString]) -> Result<Box<dyn Streaming>, GitError>;
}

/// Runs git as a process of this machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalRunner;

static LOCAL: LocalRunner = LocalRunner;

impl Runner for LocalRunner {
    fn run(&self, workdir: &Path, request: &Request<'_>) -> Result<Output, GitError> {
        let mut cmd = command(workdir, request.read_only);
        cmd.args(guard::arguments(workdir, request.args)?);
        if !request.literal_pathspecs {
            cmd.env_remove("GIT_LITERAL_PATHSPECS");
        }
        spawn(cmd, request.args, request.stdin)
    }

    fn stream(&self, workdir: &Path, args: &[OsString]) -> Result<Box<dyn Streaming>, GitError> {
        let mut child = command(workdir, true)
            .args(guard::arguments(workdir, args)?)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| spawn_error(&err))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| GitError::Io("git printed nothing to read".to_owned()))?;
        Ok(Box::new(LocalStream {
            child,
            stdout: BufReader::with_capacity(64 * 1024, stdout),
        }))
    }
}

struct LocalStream {
    child: Child,
    stdout: BufReader<ChildStdout>,
}

impl Streaming for LocalStream {
    fn stdout(&mut self) -> &mut dyn BufRead {
        &mut self.stdout
    }

    fn finish(&mut self) -> Output {
        let mut stderr = Vec::new();
        if let Some(mut pipe) = self.child.stderr.take() {
            let _ = pipe.read_to_end(&mut stderr);
        }
        let status = self.child.wait();
        Output {
            stdout: Vec::new(),
            stderr,
            success: status.as_ref().is_ok_and(std::process::ExitStatus::success),
            code: status.ok().and_then(|status| status.code()),
        }
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Where a git command runs: the folder of a repository, and what runs git for it.
#[derive(Clone, Copy)]
pub(crate) struct Target<'a> {
    pub workdir: &'a Path,
    pub runner: &'a dyn Runner,
}

impl<'a> Target<'a> {
    /// The folder `workdir` of this machine.
    pub(crate) fn local(workdir: &'a Path) -> Self {
        Self {
            workdir,
            runner: &LOCAL,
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
    target: Target<'_>,
    args: &[S],
    stdin: Option<&[u8]>,
    read_only: bool,
) -> Result<Output, GitError> {
    request(target, args, stdin, read_only, true)
}

/// Like [`run`] for commands that pass pathspecs of their own to other git commands, such as
/// `git stash`, which asks for `:/`: literal pathspecs would make those fail.
pub(crate) fn run_internal<S: AsRef<OsStr>>(
    target: Target<'_>,
    args: &[S],
) -> Result<Output, GitError> {
    request(target, args, None, false, false)
}

fn request<S: AsRef<OsStr>>(
    target: Target<'_>,
    args: &[S],
    stdin: Option<&[u8]>,
    read_only: bool,
    literal_pathspecs: bool,
) -> Result<Output, GitError> {
    let args: Vec<OsString> = args.iter().map(|arg| arg.as_ref().to_owned()).collect();
    target.runner.run(
        target.workdir,
        &Request {
            args: &args,
            stdin,
            read_only,
            literal_pathspecs,
        },
    )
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
    target: Target<'_>,
    args: &[S],
) -> Result<Box<dyn Streaming>, GitError> {
    let args: Vec<OsString> = args.iter().map(|arg| arg.as_ref().to_owned()).collect();
    target.runner.stream(target.workdir, &args)
}

/// Like [`run`], turning a failing exit status into [`GitError::Command`].
pub(crate) fn run_checked<S: AsRef<OsStr>>(
    target: Target<'_>,
    args: &[S],
    stdin: Option<&[u8]>,
    read_only: bool,
) -> Result<Output, GitError> {
    let out = run(target, args, stdin, read_only)?;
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

/// Whether `text` is the full id of an object: 40 hexadecimal digits, or 64 in a repository that
/// uses SHA-256. A list that git prints holds text the repository chose, such as a subject, so an
/// id read from it is checked before it is given to git again.
pub(crate) fn is_object_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// `name`, unless it starts with `-`, which git would take for an option instead of for the
/// branch, remote or revision it names.
pub(crate) fn not_an_option(name: &str) -> Result<&str, GitError> {
    if name.starts_with('-') {
        return Err(GitError::Backend(format!(
            "'{name}' is not a name git can be given"
        )));
    }
    Ok(name)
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
