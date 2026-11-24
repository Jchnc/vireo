//! Running a tool to read what it prints, from a background thread, ending
//! it when asked to.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::runner::Error;

/// How often a run that prints nothing looks at whether it was cancelled.
const POLL: Duration = Duration::from_millis(40);

/// How long a tool may take to list its tests before it is given up on.
/// Builds of a first listing are slow, so this is generous.
pub(crate) const LIST_LIMIT: Duration = Duration::from_secs(300);

/// `CREATE_NO_WINDOW`: keeps a console from flashing for each tool.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The most of the error output kept, from its end.
const STDERR_KEEP: usize = 4000;

/// What a tool printed, and whether it succeeded.
pub(crate) struct Captured {
    pub stdout: String,
    /// The end of what it printed to the error stream.
    pub stderr: String,
    pub success: bool,
}

impl Captured {
    /// What the tool said, for a person: its output and error output, the
    /// error output last, each trimmed.
    pub fn said(&self) -> String {
        [self.stdout.trim(), self.stderr.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// How a tool is run besides its program and arguments.
#[derive(Default)]
pub(crate) struct Options<'a> {
    /// Variables the tool is given on top of the environment's.
    pub env: &'a [(&'a str, &'a str)],
    /// How long it may run, when it must not run for ever.
    pub limit: Option<Duration>,
}

impl Options<'_> {
    /// The options of a tool that lists tests: it may take long, but not
    /// for ever, and prints in English where it can.
    pub const fn listing() -> Options<'static> {
        Options {
            env: &[],
            limit: Some(LIST_LIMIT),
        }
    }
}

/// Runs `program` with `args` in `cwd` and collects its output. A set
/// `stop` kills it and gives `Err("Stopped")`; a program that cannot start
/// gives the reason.
pub(crate) fn capture(
    program: &str,
    args: &[&str],
    cwd: &Path,
    stop: &AtomicBool,
) -> Result<Captured, Error> {
    capture_with(program, args, cwd, &Options::default(), stop)
}

/// Runs `program` as [`capture`] does, with `options`. A program that is
/// not installed gives [`Error::Missing`], so that its runner can say how
/// to get it.
pub(crate) fn capture_with(
    program: &str,
    args: &[impl AsRef<str>],
    cwd: &Path,
    options: &Options<'_>,
    stop: &AtomicBool,
) -> Result<Captured, Error> {
    let path = which::which_in(program, std::env::var_os("PATH"), cwd)
        .map_err(|_| Error::Missing(format!("{program} was not found on the PATH.")))?;
    let mut command = Command::new(path);
    command
        .args(args.iter().map(AsRef::as_ref))
        .current_dir(cwd)
        .envs(options.env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|err| Error::Failed(format!("{program} could not start: {err}")))?;
    // Both pipes are read while the tool runs: a full one would stall it.
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (out_reader, err_reader) = (drain(stdout), drain(stderr));
    let started = Instant::now();
    let status = loop {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Failed("Stopped".to_owned()));
        }
        if options.limit.is_some_and(|limit| started.elapsed() > limit) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Failed(format!(
                "{program} took too long to finish, so it was stopped."
            )));
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(POLL),
            Err(err) => return Err(Error::Failed(err.to_string())),
        }
    };
    let stdout = out_reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    Ok(Captured {
        stdout,
        stderr: tail(&stderr, STDERR_KEEP),
        success: status.success(),
    })
}

/// Reads `pipe` to its end on a thread of its own.
fn drain(pipe: Option<impl std::io::Read + Send + 'static>) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// The last `keep` bytes of `text`, from the start of a line.
fn tail(text: &str, keep: usize) -> String {
    if text.len() <= keep {
        return text.trim().to_owned();
    }
    let mut start = text.len() - keep;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    let cut = &text[start..];
    cut.split_once('\n')
        .map_or(cut, |(_, rest)| rest)
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_long_output_starts_on_a_line() {
        let text = "one\ntwo\nthree\nfour\n";

        assert_eq!(tail(text, 100), "one\ntwo\nthree\nfour");
        assert_eq!(tail(text, 9), "four");
        assert_eq!(tail("héllo wörld", 5), "örld");
    }

    #[test]
    fn a_program_that_is_not_there_is_missing() {
        let stop = AtomicBool::new(false);

        let result = capture("vireo-no-such-program", &[], Path::new("."), &stop);

        assert!(matches!(result, Err(Error::Missing(_))));
    }

    #[test]
    fn a_tool_that_takes_too_long_is_stopped() {
        let stop = AtomicBool::new(false);
        let options = Options {
            env: &[],
            limit: Some(Duration::from_millis(100)),
        };
        let (program, args): (&str, &[&str]) = if cfg!(windows) {
            ("ping", &["-n", "30", "127.0.0.1"])
        } else {
            ("sleep", &["30"])
        };

        let result = capture_with(program, args, Path::new("."), &options, &stop);

        assert!(matches!(result, Err(Error::Failed(reason)) if reason.contains("took too long")));
    }
}
