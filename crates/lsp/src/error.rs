use thiserror::Error;

/// Failure of a language server operation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LspError {
    /// The server executable could not be found on `PATH`.
    #[error("language server executable `{0}` not found")]
    NotFound(String),
    /// The server process could not be started.
    #[error("failed to start language server: {0}")]
    Spawn(String),
    /// The server answered a request with a JSON-RPC error.
    #[error("language server error {code}: {message}")]
    Response {
        /// JSON-RPC error code.
        code: i64,
        /// Human readable description from the server.
        message: String,
    },
    /// The server exited or closed its streams before answering.
    #[error("language server exited")]
    ServerExited,
    /// The `initialize` handshake did not succeed.
    #[error("language server initialization failed: {0}")]
    Initialize(String),
    /// The server sent something that does not follow the protocol.
    #[error("language server protocol error: {0}")]
    Protocol(String),
    /// A path cannot be expressed as a `file://` URI.
    #[error("path `{0}` cannot be converted to a file URI")]
    InvalidPath(String),
}
