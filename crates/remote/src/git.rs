//! Git on the host.
//!
//! [`RemoteGit`] runs `git` there, in an exec channel of the SSH connection, for the repositories
//! below the host's virtual root. The repository code sees the same answers as for a folder of
//! this machine: it asks for the folder as this machine knows it, and the command runs in that
//! folder on the host.

use std::ffi::OsString;
use std::io::{self, BufRead};
use std::path::Path;
use std::time::Duration;

use vireo_git::{GitError, Output, Request, Runner, Streaming};

use crate::exec::{ExecEvent, ExecStream, Wait};
use crate::paths;
use crate::process::Process;
use crate::session::Session;
use crate::shell::{posix, quote, with_usual_places};

/// How long reading the output of a command waits for it to say something before it looks
/// again; the connection may be gone.
const QUIET: Duration = Duration::from_secs(30);

/// What a program that is not installed makes the host's shell exit with.
const NOT_FOUND: u32 = 127;

/// Runs git on the host of a session, for the folders under the host's root.
#[derive(Debug, Clone)]
pub struct RemoteGit {
    session: Session,
    root: std::path::PathBuf,
}

impl RemoteGit {
    /// A runner for the host `session` is connected to.
    pub fn new(session: Session) -> Self {
        let root = paths::root_for(&session.host().alias);
        Self { session, root }
    }

    /// The virtual folder that stands for the host's `/`, to register the runner for.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The command line that runs git with `args` in `workdir`.
    fn command_line(
        &self,
        workdir: &Path,
        args: &[OsString],
        read_only: bool,
        literal_pathspecs: bool,
    ) -> Result<String, GitError> {
        // The guard of a folder that is not trusted comes before the command.
        let guard = self.guard(workdir, args)?;
        self.line(
            workdir,
            guard.iter().chain(args),
            read_only,
            literal_pathspecs,
        )
    }

    fn line<'a>(
        &self,
        workdir: &Path,
        args: impl Iterator<Item = &'a OsString>,
        read_only: bool,
        literal_pathspecs: bool,
    ) -> Result<String, GitError> {
        let directory = paths::to_remote(&self.root, workdir)
            .ok_or_else(|| GitError::OutsideRepository(workdir.to_path_buf()))?;
        // The same environment a local git is given: no prompts, which nobody could answer, and
        // paths that are names of files.
        let mut variables = vec!["GIT_TERMINAL_PROMPT=0"];
        if literal_pathspecs {
            variables.push("GIT_LITERAL_PATHSPECS=1");
        }
        if read_only {
            variables.push("GIT_OPTIONAL_LOCKS=0");
        }
        let args: Vec<String> = args.map(|arg| quote(&arg.to_string_lossy())).collect();
        Ok(posix(&with_usual_places(&format!(
            "cd {} && exec env {} git --no-pager {}",
            quote(&directory),
            variables.join(" "),
            args.join(" ")
        ))))
    }

    /// The options that keep git from running what the repository of `workdir` names, none when
    /// the folder is trusted. The settings of the repository are listed on the host first, since
    /// only there are they to be read.
    fn guard(&self, workdir: &Path, args: &[OsString]) -> Result<Vec<OsString>, GitError> {
        if !vireo_git::is_restricted(workdir) {
            return Ok(Vec::new());
        }
        let listing = vireo_git::HOST_GUARD_LISTING.map(OsString::from);
        let line = self.line(workdir, listing.iter(), true, false)?;
        let collected = self
            .start(&line)
            .run(&[])
            .map_err(|error| GitError::Io(error.to_string()))?;
        match collected.status {
            Some(0) => vireo_git::host_guard_arguments(&collected.stdout, args),
            Some(NOT_FOUND) => Err(GitError::GitNotFound),
            _ => Err(GitError::Io(collected.stderr_text())),
        }
    }

    fn start(&self, command: &str) -> Process {
        self.session.spawn(Some(command), None)
    }

    /// Fails, saying why, when the connection only transfers files: git is a program of the
    /// host.
    fn allowed(&self) -> Result<(), GitError> {
        if self.session.allows_exec() {
            Ok(())
        } else {
            Err(GitError::Backend(
                "source control needs a program on the host, and this connection only transfers files"
                    .to_owned(),
            ))
        }
    }
}

impl Runner for RemoteGit {
    fn run(&self, workdir: &Path, request: &Request<'_>) -> Result<Output, GitError> {
        self.allowed()?;
        let command = self.command_line(
            workdir,
            request.args,
            request.read_only,
            request.literal_pathspecs,
        )?;
        let collected = self
            .start(&command)
            .run(request.stdin.unwrap_or_default())
            .map_err(|error| GitError::Io(error.to_string()))?;
        match collected.status {
            Some(NOT_FOUND) => Err(GitError::GitNotFound),
            // The command could not be started at all, which is told on the error output.
            None => Err(GitError::Io(collected.stderr_text())),
            Some(code) => Ok(Output {
                success: code == 0,
                code: i32::try_from(code).ok(),
                stdout: collected.stdout,
                stderr: collected.stderr,
            }),
        }
    }

    fn stream(&self, workdir: &Path, args: &[OsString]) -> Result<Box<dyn Streaming>, GitError> {
        self.allowed()?;
        let command = self.command_line(workdir, args, true, true)?;
        let Process { events, input } = self.start(&command);
        input.close();
        Ok(Box::new(RemoteStream {
            events: Some(events),
            buffer: Vec::new(),
            read: 0,
            stderr: Vec::new(),
            status: None,
            ended: false,
        }))
    }
}

/// What a command on the host prints, read as it arrives.
struct RemoteStream {
    /// `None` once the command is let go of.
    events: Option<ExecStream>,
    buffer: Vec<u8>,
    read: usize,
    stderr: Vec<u8>,
    status: Option<u32>,
    ended: bool,
}

impl RemoteStream {
    /// Takes in the next thing the command did. False once it has done everything.
    fn step(&mut self) -> bool {
        let Some(events) = &self.events else {
            return false;
        };
        match events.next(QUIET) {
            Ok(ExecEvent::Stdout(bytes)) => self.buffer.extend_from_slice(&bytes),
            Ok(ExecEvent::Stderr(bytes)) => self.stderr.extend_from_slice(&bytes),
            Ok(ExecEvent::Exit(status)) => self.status = status,
            Err(Wait::Quiet) => {}
            Err(Wait::Finished) => {
                self.ended = true;
                return false;
            }
        }
        true
    }
}

impl io::Read for RemoteStream {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let available = self.fill_buf()?;
        let len = available.len().min(out.len());
        out[..len].copy_from_slice(&available[..len]);
        self.consume(len);
        Ok(len)
    }
}

impl BufRead for RemoteStream {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        while self.read == self.buffer.len() && !self.ended {
            self.buffer.clear();
            self.read = 0;
            if !self.step() {
                break;
            }
        }
        Ok(&self.buffer[self.read..])
    }

    fn consume(&mut self, amount: usize) {
        self.read = (self.read + amount).min(self.buffer.len());
    }
}

impl Streaming for RemoteStream {
    fn stdout(&mut self) -> &mut dyn BufRead {
        self
    }

    fn finish(&mut self) -> Output {
        // What was not read is not wanted; reading on is how the end is known.
        while self.step() {}
        let status = self.status;
        Output {
            stdout: Vec::new(),
            stderr: std::mem::take(&mut self.stderr),
            success: status == Some(0),
            code: status.and_then(|code| i32::try_from(code).ok()),
        }
    }

    fn kill(&mut self) {
        // Letting go of the events closes the command's channel.
        self.events = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_runs_in_the_folder_with_the_environment_a_local_git_has() {
        let ssh = crate::testing::KeyLogin::new();
        let git = RemoteGit::new(ssh.connect());
        let folder = paths::to_local(git.root(), "/home/me/my proj");
        let args = [OsString::from("log"), OsString::from("a b")];
        let line = git.command_line(&folder, &args, true, true).unwrap();
        assert!(line.starts_with("sh -c '"), "{line}");
        assert!(
            line.contains("cd '\\''/home/me/my proj'\\'' && exec env GIT_TERMINAL_PROMPT=0 GIT_LITERAL_PATHSPECS=1 GIT_OPTIONAL_LOCKS=0 git --no-pager log '\\''a b'\\''"),
            "{line}"
        );
        let line = git.command_line(&folder, &args, false, false).unwrap();
        assert!(!line.contains("GIT_LITERAL_PATHSPECS"), "{line}");
        assert!(!line.contains("GIT_OPTIONAL_LOCKS"), "{line}");
        // A folder of another machine is not ours to run git in.
        assert!(matches!(
            git.command_line(Path::new("/elsewhere"), &args, true, true),
            Err(GitError::OutsideRepository(_))
        ));
    }
}
