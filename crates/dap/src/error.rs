use thiserror::Error;

/// Failure of a debugging operation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DapError {
    /// The adapter's executable could not be found.
    #[error("debug adapter `{0}` not found")]
    NotFound(String),
    /// The adapter process could not be started.
    #[error("failed to start the debug adapter: {0}")]
    Spawn(String),
    /// The adapter refused a request.
    #[error("{command}: {message}")]
    Response {
        /// The request.
        command: String,
        /// What the adapter said, for people.
        message: String,
    },
    /// The adapter ended, or closed its streams, before answering.
    #[error("the debug adapter exited")]
    AdapterExited,
    /// The adapter sent something that does not follow the protocol.
    #[error("debug adapter protocol error: {0}")]
    Protocol(String),
    /// The request was dropped before it was answered.
    #[error("the request was cancelled")]
    Cancelled,
    /// A launch configuration cannot be used.
    #[error("{0}")]
    Config(String),
}
