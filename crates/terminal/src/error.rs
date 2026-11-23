use std::io;

/// Why a terminal could not be created.
#[derive(Debug, thiserror::Error)]
pub enum TerminalError {
    /// The shell could not be started, or the pseudo-terminal could not be set up.
    #[error("failed to start the shell: {0}")]
    Spawn(#[source] io::Error),
    /// The I/O loop that serves the pseudo-terminal could not be created.
    #[error("failed to start the terminal I/O loop: {0}")]
    EventLoop(#[source] io::Error),
}
