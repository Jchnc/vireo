//! File system access behind one interface, so the editor, the file tree and
//! the file index work the same on local disks and over SFTP.
//!
//! Every operation returns a future. Local implementations may do their work
//! synchronously when polled, so callers poll them off the UI thread (on a
//! background executor); remote ones complete when the network answers.

mod change;
mod local;
mod network;
mod plain;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use futures::future::BoxFuture;

pub use change::{ChangeBatch, ChangeKind, PathChange};
pub use local::{LocalFs, write_atomic, write_atomic_private};
pub use network::is_network_path;
pub use plain::{is_inside, is_plain_dir, is_plain_file, read_plain, read_plain_string};

/// What a directory entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// A regular file.
    File,
    /// A directory.
    Dir,
    /// A symbolic link; [`Fs::metadata`] follows it.
    Symlink,
    /// Anything else: devices, sockets, pipes.
    Other,
}

/// Facts about a file, following symbolic links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    /// What the path resolves to.
    pub kind: FileKind,
    /// Size in bytes.
    pub len: u64,
    /// Last modification time, when known.
    pub modified: Option<SystemTime>,
    /// Whether writing is refused.
    pub readonly: bool,
}

/// One child of a directory, as listed (links not followed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    /// File name without the parent path.
    pub name: String,
    /// Full path: the listed directory joined with `name`.
    pub path: PathBuf,
    /// The entry's own kind; a link is [`FileKind::Symlink`].
    pub kind: FileKind,
}

/// A file system. Paths are absolute; for remote file systems they lie under
/// the implementation's own root (see its documentation).
pub trait Fs: Send + Sync + 'static {
    /// Reads the whole file.
    fn read(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<u8>>>;

    /// Replaces the file's content, creating it if needed. Implementations
    /// write to a temporary file and rename it over the target where the
    /// file system allows, so a failure never leaves a truncated file.
    fn write(&self, path: &Path, contents: Vec<u8>) -> BoxFuture<'static, io::Result<()>>;

    /// Lists the direct children of a directory, in no particular order.
    fn read_dir(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<DirEntry>>>;

    /// Facts about a path, following links.
    fn metadata(&self, path: &Path) -> BoxFuture<'static, io::Result<Metadata>>;

    /// Creates a directory and any missing parents.
    fn create_dir(&self, path: &Path) -> BoxFuture<'static, io::Result<()>>;

    /// Removes a file, or a directory with everything in it.
    fn remove(&self, path: &Path) -> BoxFuture<'static, io::Result<()>>;

    /// Moves or renames a file or directory.
    fn rename(&self, from: &Path, to: &Path) -> BoxFuture<'static, io::Result<()>>;

    /// The path with every link in it followed, as this file system names it.
    ///
    /// A file system that cannot say fails, so that a caller deciding whether a path stays inside
    /// a folder never takes the spelling of the path for an answer.
    fn canonicalize(&self, path: &Path) -> BoxFuture<'static, io::Result<PathBuf>> {
        let _ = path;
        Box::pin(futures::future::ready(Err(
            io::ErrorKind::Unsupported.into()
        )))
    }

    /// Whether this is the local disk, where paths can also be handed to
    /// other programs such as language servers.
    fn is_local(&self) -> bool;
}

/// The local disk as a shared [`Fs`].
pub fn local() -> Arc<dyn Fs> {
    Arc::new(LocalFs)
}
