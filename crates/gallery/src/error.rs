//! What can go wrong while browsing, downloading and installing.

use std::io;
use std::path::PathBuf;

use vireo_extensions::PackageError;

/// Why a registry could not be read or an extension could not be installed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The server could not be reached or answered with an error.
    #[error("{0}")]
    Network(String),
    /// A registry address or a link in an index is not allowed or not valid.
    #[error("{0}")]
    Address(String),
    /// The index is not one this version of Vireo understands.
    #[error("the registry's index is not valid: {0}")]
    Index(String),
    /// What was downloaded is not what the index describes.
    #[error(
        "the downloaded file is not the one the registry lists: its SHA-256 digest differs, so it \
         may have been changed on the way. Nothing was installed."
    )]
    Digest {
        /// What the index says.
        expected: String,
        /// What the file has.
        actual: String,
    },
    /// The package is signed, and the signature is not the publisher's.
    #[error(
        "the signature does not match the publisher's key, so the package may not come from them. \
         Nothing was installed."
    )]
    Signature,
    /// The package is signed, but the index has no key to check it with.
    #[error(
        "the package is signed, but the registry lists no key for its publisher, so it cannot \
         be checked"
    )]
    NoKey,
    /// The publisher of an installed extension now has another key.
    #[error(
        "{publisher} signed this extension with a different key than the one it was installed \
         with, and the registry lists no statement, signed by the old key, that hands over to \
         the new one. Nothing was installed; uninstall the extension first if you trust the \
         new key."
    )]
    KeyChanged {
        /// The publisher's name.
        publisher: String,
    },
    /// The package is not the extension the index lists.
    #[error("the package is {found}, not {expected}, so it was not installed")]
    Mismatch {
        /// What the index lists, as `id version`.
        expected: String,
        /// What the package holds.
        found: String,
    },
    /// This version of Vireo cannot run the extension.
    #[error("{0}")]
    Incompatible(String),
    /// The publisher withdrew this version.
    #[error("{name} {version} was withdrawn by its publisher{}.", withdrawn_reason(.reason.as_deref()))]
    Withdrawn {
        /// The extension's name.
        name: String,
        /// The withdrawn version.
        version: String,
        /// Why, when the publisher said.
        reason: Option<String>,
    },
    /// The download was cancelled.
    #[error("the download was cancelled")]
    Cancelled,
    /// The registry does not list the extension, or not that version.
    #[error("{0}")]
    NotListed(String),
    /// A release cannot be added to the registry.
    #[error("{0}")]
    Publish(String),
    /// Checking, unpacking or moving the extension failed.
    #[error(transparent)]
    Package(#[from] PackageError),
    /// The record of the extensions that were installed cannot be read.
    #[error(
        "the record of installed extensions, {}, cannot be read: {reason}. Nothing was changed, \
         since it holds the keys that publishers signed with. Move the file away to begin a new \
         record.",
        .path.display()
    )]
    Ledger {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        reason: String,
    },
    /// A file could not be read or written.
    #[error("{}: {source}", .path.display())]
    Io {
        /// What failed.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: io::Error,
    },
}

/// `: reason` for the message of a withdrawn version, or nothing.
fn withdrawn_reason(reason: Option<&str>) -> String {
    reason
        .map(|reason| reason.trim().trim_end_matches('.'))
        .filter(|reason| !reason.is_empty())
        .map_or_else(String::new, |reason| format!(": {reason}"))
}

/// The result of a step of the gallery.
pub type Result<T> = std::result::Result<T, Error>;

/// Adds the file to an I/O failure.
pub(crate) fn io_error(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Error {
    let path = path.into();
    move |source| Error::Io { path, source }
}

impl From<vireo_update::Error> for Error {
    fn from(error: vireo_update::Error) -> Self {
        match error {
            vireo_update::Error::Cancelled => Self::Cancelled,
            vireo_update::Error::Url(message) => Self::Address(message),
            other => Self::Network(other.to_string()),
        }
    }
}
