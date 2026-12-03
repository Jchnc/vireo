//! Starting Vireo from a terminal.
//!
//! A program a shell starts keeps the shell waiting until it ends, which for an editor is the
//! whole session. On Windows the window program is not one a shell waits for, and the `vireo`
//! command of the installer is a console program that starts it with [`start_detached`]; on the
//! other systems the program lets go of the terminal itself: it starts another copy of itself,
//! with no connection to the terminal, and ends.

use std::ffi::OsString;
use std::io::{self, IsTerminal as _};
use std::path::Path;

/// Whether the program was started from a terminal: what it prints goes to one.
///
/// A program that a launcher, a menu or a service started has its output sent somewhere else, and
/// so has one whose output a person redirected on purpose; neither is a prompt to give back.
pub fn started_from_terminal() -> bool {
    io::stdout().is_terminal() || io::stderr().is_terminal()
}

/// Starts this program again with `args`, in the background, as [`start_detached`] does. The copy
/// has no terminal, so it does not do this again.
///
/// Where programs are not started from a shell that waits for them, as on Windows, this is an
/// error of the kind [`io::ErrorKind::Unsupported`].
pub fn respawn_detached(args: &[OsString]) -> io::Result<()> {
    if cfg!(unix) {
        start_detached(&std::env::current_exe()?, args)
    } else {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Starts `program` with `args` in the background: in a process group of its own, so that what
/// the terminal does to its own jobs does not reach it, and with no console, input or output. It
/// is not waited for and goes on when this process ends.
///
/// The program inherits nothing from this process but its environment and its working folder: a
/// pipe that a shell connected this process to is not held open by a program that outlives it.
pub fn start_detached(program: &Path, args: &[OsString]) -> io::Result<()> {
    spawn_detached(program, args)
}

#[cfg(unix)]
fn spawn_detached(program: &Path, args: &[OsString]) -> io::Result<()> {
    use std::os::unix::process::CommandExt as _;
    use std::process::{Command, Stdio};

    // The program is not waited for: it outlives this process, which has nothing left to do.
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(drop)
}

#[cfg(windows)]
use windows::spawn_detached;

#[cfg(windows)]
mod windows;

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn the_copy_has_a_process_group_of_its_own_and_gets_the_arguments() {
        use std::time::{Duration, Instant};

        let dir = tempfile::tempdir().expect("a folder");
        let report = dir.path().join("report");
        let script = r#"printf '%s %s %s\n' "$$" "$(ps -o pgid= -p $$ | tr -d ' ')" "$1" > "$2""#;
        start_detached(
            Path::new("/bin/sh"),
            &[
                "-c".into(),
                script.into(),
                "sh".into(),
                "folder".into(),
                report.clone().into(),
            ],
        )
        .expect("the copy starts");
        let started = Instant::now();
        let text = loop {
            match std::fs::read_to_string(&report) {
                Ok(text) if text.ends_with('\n') => break text,
                _ if started.elapsed() > Duration::from_secs(10) => {
                    panic!("the copy wrote nothing")
                }
                _ => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        let fields: Vec<&str> = text.split_whitespace().collect();
        assert_eq!(fields.len(), 3, "{text}");
        assert_eq!(fields[0], fields[1], "its group is its own: {text}");
        assert_eq!(fields[2], "folder");
    }

    #[cfg(windows)]
    #[test]
    fn a_program_started_in_the_background_runs_with_its_arguments() {
        use std::time::{Duration, Instant};

        let dir = tempfile::tempdir().expect("a folder");
        let report = dir.path().join("report.txt");
        start_detached(
            Path::new("cmd.exe"),
            &[
                "/d".into(),
                "/c".into(),
                "copy".into(),
                "NUL".into(),
                report.clone().into(),
            ],
        )
        .expect("the program starts");
        let started = Instant::now();
        while !report.is_file() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "the program wrote nothing"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_program_that_is_not_there_is_an_error() {
        let dir = tempfile::tempdir().expect("a folder");
        let error = start_detached(&dir.path().join("missing"), &[]).expect_err("not there");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[cfg(not(unix))]
    #[test]
    fn where_there_is_no_shell_to_wait_the_copy_is_not_started() {
        let error = respawn_detached(&[]).expect_err("not supported");
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }
}
