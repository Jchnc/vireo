use std::io;

/// Why a remote operation failed.
#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    /// The TCP connection could not be made.
    #[error("cannot connect: {0}")]
    Connect(#[source] io::Error),
    /// The server did not finish the handshake in time.
    #[error("connection timed out")]
    Timeout,
    /// The user declined to trust the server's host key.
    #[error("host key rejected")]
    HostKeyRejected,
    /// The server's key differs from the one in `known_hosts`. The
    /// connection is never made; fix the file by hand if the change is
    /// legitimate.
    #[error("host key changed (presented {fingerprint}); refusing to connect")]
    HostKeyChanged {
        /// SHA-256 fingerprint of the key the server presented.
        fingerprint: String,
    },
    /// The server accepted none of the methods Vireo could try.
    #[error("authentication failed (tried: {})", methods_tried.join(", "))]
    AuthFailed {
        /// Methods attempted, such as `agent`, `publickey`, `password`.
        methods_tried: Vec<String>,
    },
    /// The user dismissed a passphrase or password prompt.
    #[error("cancelled")]
    Cancelled,
    /// The SFTP subsystem failed.
    #[error("sftp: {0}")]
    Sftp(String),
    /// The SSH transport or protocol failed.
    #[error("ssh: {0}")]
    Ssh(String),
    /// A command printed more than the allowed amount.
    #[error("command output exceeds {limit} bytes")]
    OutputTooLarge {
        /// The cap that was exceeded.
        limit: usize,
    },
    /// The host configuration needs a feature Vireo lacks, such as
    /// `ProxyJump`.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// The connection was made for files only, and refuses to run programs
    /// on the host.
    #[error("this connection transfers files only and does not run programs on the host")]
    ExecDisabled,
    /// The session is closed.
    #[error("disconnected")]
    Disconnected,
}

impl From<RemoteError> for io::Error {
    fn from(error: RemoteError) -> Self {
        let kind = match &error {
            RemoteError::Timeout => io::ErrorKind::TimedOut,
            RemoteError::Disconnected => io::ErrorKind::NotConnected,
            RemoteError::Cancelled => io::ErrorKind::Interrupted,
            RemoteError::Unsupported(_) | RemoteError::ExecDisabled => io::ErrorKind::Unsupported,
            RemoteError::HostKeyRejected | RemoteError::HostKeyChanged { .. } => {
                io::ErrorKind::PermissionDenied
            }
            RemoteError::Connect(source) => source.kind(),
            _ => io::ErrorKind::Other,
        };
        io::Error::new(kind, error)
    }
}
