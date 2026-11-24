//! Running a tool to read what it prints, from a background thread, ending
//! it when asked to.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

/// How often a run that prints nothing looks at whether it was cancelled.
const POLL: Duration = Duration::from_millis(40);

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

/// Runs `program` with `args` in `cwd` and collects its output. A set
/// `stop` kills it and gives `Err("Stopped")`; a program that cannot start
/// gives the reason.
pub(crate) fn capture(
    program: &str,
    args: &[&str],
    cwd: &Path,
    stop: &AtomicBool,
) -> Result<Captured, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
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
        .map_err(|err| format!("{program} could not start: {err}"))?;
    // Both pipes are read while the tool runs: a full one would stall it.
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (out_reader, err_reader) = (drain(stdout), drain(stderr));
    let status = loop {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Stopped".to_owned());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(POLL),
            Err(err) => return Err(err.to_string()),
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
    fn a_program_that_is_not_there_says_so() {
        let stop = AtomicBool::new(false);

        let result = capture("vireo-no-such-program", &[], Path::new("."), &stop);

        assert!(result.is_err_and(|err| err.contains("could not start")));
    }
}
