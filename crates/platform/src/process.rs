//! Starting programs that run out of sight, and ending them together with what they started.
//!
//! A test runner, a debug adapter or a build script is rarely one process: the program Vireo
//! starts starts others. Ending only the first leaves the rest running, holding ports and files,
//! so on Unix these programs are started in a group of their own and the whole group is ended
//! at once.

use std::io;
use std::process::{Child, Command};

/// `CREATE_NO_WINDOW`: keeps a console from flashing for each program.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Prepares `command` to run in the background: without a console window on Windows, and in a
/// process group of its own on Unix, which [`kill_tree`] ends in one go.
pub fn background(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    command
}

/// Ends `child`, and on Unix every process of its group. `child` must have been started with
/// [`background`] for the group to be its own; the group of a program that was not does not
/// exist under its number, and only the program is ended. Ending a program that has gone
/// already is not an error.
pub fn kill_tree(child: &mut Child) -> io::Result<()> {
    #[cfg(unix)]
    {
        use rustix::process::{Pid, Signal, kill_process_group};
        // What is left of the group when the leader was waited for already still answers to
        // the leader's number, so this reaches it as well.
        let _ = kill_process_group(Pid::from_child(child), Signal::KILL);
    }
    match child.kill() {
        // Gone already: ended by the group, or on its own.
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => Ok(()),
        other => other,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::Read as _;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    use super::*;

    /// Runs `sh` with `script` and hands back the child and the end of its output pipe.
    fn spawn(script: &str, grouped: bool) -> Child {
        let mut command = Command::new("sh");
        command
            .args(["-c", script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        if grouped {
            background(&mut command);
        }
        command.spawn().expect("sh starts")
    }

    /// How long the pipe of `child` takes to close, which it does when every program that
    /// holds its end has ended.
    fn until_closed(child: &mut Child) -> Duration {
        let started = Instant::now();
        let mut out = child.stdout.take().expect("a pipe");
        let mut sink = Vec::new();
        let _ = out.read_to_end(&mut sink);
        started.elapsed()
    }

    #[test]
    fn what_the_program_started_ends_with_it() {
        // `sleep` holds the pipe after `sh` has gone, as a build tool's children do.
        let mut child = spawn("sleep 20 & wait", true);
        std::thread::sleep(Duration::from_millis(200));
        kill_tree(&mut child).expect("ends");
        let _ = child.wait();
        assert!(until_closed(&mut child) < Duration::from_secs(10));
    }

    #[test]
    fn a_program_that_has_gone_is_not_an_error() {
        let mut child = spawn("exit 0", true);
        let _ = child.wait();
        assert!(kill_tree(&mut child).is_ok());
    }

    #[test]
    fn a_program_without_a_group_of_its_own_is_ended_alone() {
        let mut child = spawn("sleep 20", false);
        kill_tree(&mut child).expect("ends");
        let status = child.wait().expect("waits");
        assert!(!status.success());
    }
}
