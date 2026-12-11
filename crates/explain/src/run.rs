//! Running the tools that know the codes.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// `CREATE_NO_WINDOW`: keeps a console from flashing for each tool.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How long a tool may take before it is given up on.
const LIMIT: Duration = Duration::from_secs(15);

/// What a finished tool printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// Whether it exited successfully.
    pub success: bool,
    /// What it wrote to its standard output.
    pub stdout: String,
    /// What it wrote to its standard error.
    pub stderr: String,
}

/// Why a tool gave no output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// The program is not installed, or not on the path.
    Missing,
    /// It ran for longer than it is allowed to.
    TimedOut,
    /// It could not be started or read; holds the reason.
    Failed(String),
}

/// Something that runs tools. Tests stand in for the machine with their own.
pub trait Runner: Sync {
    /// Runs `program` with `args` and waits for it.
    ///
    /// # Errors
    ///
    /// When the program is missing, does not finish in time or cannot be run.
    fn run(&self, program: &str, args: &[&str]) -> Result<Output, RunError>;
}

/// Runs the tools of the machine, in the project's folder so that the toolchain the project pins
/// is the one that answers.
#[derive(Debug, Clone, Default)]
pub struct Process {
    dir: Option<PathBuf>,
}

impl Process {
    /// Runs tools in `dir`, or where the application runs without one.
    #[must_use]
    pub fn in_dir(dir: Option<PathBuf>) -> Self {
        Self { dir }
    }

    /// Where a tool runs: the folder it was given, or else the temporary one. Without a folder of
    /// its own it would inherit the folder the application was started from, which can be a folder
    /// that is not trusted, and the toolchain files in it would pick the program that runs.
    fn working_dir(&self) -> PathBuf {
        self.dir
            .as_ref()
            .filter(|dir| dir.is_dir())
            .map_or_else(std::env::temp_dir, Clone::clone)
    }
}

impl Runner for Process {
    fn run(&self, program: &str, args: &[&str]) -> Result<Output, RunError> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.current_dir(self.working_dir());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => RunError::Missing,
            _ => RunError::Failed(err.to_string()),
        })?;
        // Read while waiting: a long answer would fill the pipe and stall the tool.
        let stdout = drain(child.stdout.take());
        let stderr = drain(child.stderr.take());
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() < LIMIT => {
                    std::thread::sleep(Duration::from_millis(15));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(RunError::TimedOut);
                }
                Err(err) => return Err(RunError::Failed(err.to_string())),
            }
        };
        Ok(Output {
            success: status.success(),
            stdout: stdout.join().unwrap_or_default(),
            stderr: stderr.join().unwrap_or_default(),
        })
    }
}

/// Reads `pipe` to its end on a thread of its own.
fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_without_a_folder_runs_in_the_temporary_one() {
        assert_eq!(Process::in_dir(None).working_dir(), std::env::temp_dir());
        let missing = std::env::temp_dir().join("vireo-explain-no-such-folder");
        assert_eq!(
            Process::in_dir(Some(missing)).working_dir(),
            std::env::temp_dir()
        );
    }

    #[test]
    fn a_tool_runs_in_the_folder_it_was_given() {
        let dir = std::env::temp_dir();
        assert_eq!(Process::in_dir(Some(dir.clone())).working_dir(), dir);
    }
}
