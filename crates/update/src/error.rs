//! What can go wrong while updating.

use std::io;

/// Why an update could not be checked for, downloaded or applied.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The server could not be reached or answered with an error.
    #[error("the update server could not be reached: {0}")]
    Network(String),
    /// The feed is not one this version of Vireo understands.
    #[error("the update feed is not valid: {0}")]
    Feed(String),
    /// A link the feed gives is not allowed.
    #[error("{0}")]
    Url(String),
    /// What was downloaded is not what the feed describes.
    #[error("the download is damaged: its digest is {actual}, not {expected}")]
    Digest {
        /// What the feed says.
        expected: String,
        /// What the file has.
        actual: String,
    },
    /// The signature is not the release's, or not made with our key.
    #[error("the signature of the update is not valid")]
    Signature,
    /// This build has no key to check signatures with, so nothing it
    /// downloads can be trusted.
    #[error("this build of Vireo has no update signing key, so it cannot install updates")]
    NoKey,
    /// The server stopped before the end of the file; what arrived is kept
    /// so the next try goes on from there.
    #[error("the download stopped at {received} of {expected} bytes")]
    Incomplete {
        /// Bytes kept.
        received: u64,
        /// Bytes the file has.
        expected: u64,
    },
    /// The download was cancelled.
    #[error("the download was cancelled")]
    Cancelled,
    /// This kind of install cannot be updated by Vireo itself.
    #[error("this copy of Vireo cannot update itself: {0}")]
    Unsupported(String),
    /// The installer of the system or of Vireo did not finish.
    #[error("the installation did not finish: {0}")]
    Install(String),
    /// The zip of a portable build is damaged or unsafe to unpack.
    #[error("the archive cannot be unpacked: {0}")]
    Archive(String),
    /// A file could not be read or written.
    #[error("{context}: {source}")]
    Io {
        /// What was being done.
        context: String,
        /// The failure.
        source: io::Error,
    },
}

/// The result of an update step.
pub type Result<T> = std::result::Result<T, Error>;

/// Adds what was being done to an I/O failure.
pub(crate) trait Context<T> {
    fn context(self, what: impl FnOnce() -> String) -> Result<T>;
}

impl<T> Context<T> for io::Result<T> {
    fn context(self, what: impl FnOnce() -> String) -> Result<T> {
        self.map_err(|source| Error::Io {
            context: what(),
            source,
        })
    }
}
