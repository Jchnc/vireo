//! Commands whose output is read while they run.
//!
//! Project search and file watching both start a program on the host and
//! act on each chunk it prints. [`CommandRunner`] is what they need from a
//! connection, so the same code runs over a [`Session`](crate::Session) and
//! over a local shell in tests.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use futures::channel::oneshot;

/// One thing a running command did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecEvent {
    /// Bytes written to standard output.
    Stdout(Vec<u8>),
    /// Bytes written to standard error.
    Stderr(Vec<u8>),
    /// The command ended: its exit code, or `None` when it was killed by a
    /// signal or the server did not say.
    Exit(Option<u32>),
}

/// Why waiting for the next event produced none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// Nothing happened within the time given.
    Quiet,
    /// The command is over and everything it did was delivered.
    Finished,
}

/// A running command's events, in the order they happened. Dropping the
/// stream abandons the command: its channel is closed, so a program that
/// keeps writing is ended by the broken pipe.
pub struct ExecStream {
    events: Receiver<ExecEvent>,
    /// Dropped with the stream, which tells the task that feeds `events`
    /// to close the command's channel.
    _abandon: Option<oneshot::Sender<()>>,
}

impl ExecStream {
    pub(crate) fn from_task(events: Receiver<ExecEvent>, abandon: oneshot::Sender<()>) -> Self {
        Self {
            events,
            _abandon: Some(abandon),
        }
    }

    /// A stream fed through the sender of `events`, for runners that are not
    /// an SSH session.
    pub fn from_channel(events: Receiver<ExecEvent>) -> Self {
        Self {
            events,
            _abandon: None,
        }
    }

    /// Waits up to `timeout` for the next event.
    ///
    /// # Errors
    /// [`Wait::Quiet`] when nothing happened in time; [`Wait::Finished`]
    /// when the command is over.
    pub fn next(&self, timeout: Duration) -> Result<ExecEvent, Wait> {
        self.events
            .recv_timeout(timeout)
            .map_err(|error| match error {
                RecvTimeoutError::Timeout => Wait::Quiet,
                RecvTimeoutError::Disconnected => Wait::Finished,
            })
    }

    /// Reads the command to its end, or until `limit` has passed, and
    /// returns what it printed. `None` when the time ran out first.
    pub fn collect(self, limit: Duration) -> Option<Collected> {
        let deadline = Instant::now() + limit;
        let mut collected = Collected::default();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.next(left) {
                Ok(ExecEvent::Stdout(data)) => collected.stdout.extend_from_slice(&data),
                Ok(ExecEvent::Stderr(data)) => collected.stderr.extend_from_slice(&data),
                Ok(ExecEvent::Exit(status)) => collected.status = status,
                Err(Wait::Finished) => return Some(collected),
                Err(Wait::Quiet) => return None,
            }
        }
    }
}

/// Everything a finished command printed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Collected {
    /// The exit code, when there was one.
    pub status: Option<u32>,
    /// Standard output.
    pub stdout: Vec<u8>,
    /// Standard error.
    pub stderr: Vec<u8>,
}

impl Collected {
    /// Standard output as text, with invalid UTF-8 replaced.
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    /// Standard error as trimmed text.
    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).trim().to_owned()
    }
}

/// Starts commands on some host.
pub trait CommandRunner: Send + Sync + 'static {
    /// Runs `command` through the host's POSIX shell and reports it as it
    /// goes. Failing to start is reported as a message on standard error
    /// followed by an [`ExecEvent::Exit`] of `None`.
    fn stream(&self, command: &str) -> ExecStream;

    /// Whether programs may be run at all. A runner that only transfers
    /// files says no, so that callers choose what works without them
    /// instead of starting a command that is bound to be refused.
    fn allows_exec(&self) -> bool {
        true
    }
}
