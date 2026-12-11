//! [`Fs`] over SFTP.

use std::future::Future;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::FutureExt;
use futures::future::BoxFuture;
use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::{FileAttributes, FileType, OpenFlags, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use vireo_fs::{DirEntry, FileKind, Fs, Metadata, PathChange};

use crate::error::RemoteError;
use crate::paths;
use crate::runtime;
use crate::search::RemoteSearch;
use crate::session::Session;
use crate::watch::{PollPace, RemoteWatcher, WatchConfig, WatchTargets};

/// Permission bits kept when replacing a file; the file type bits are not
/// ours to set.
const MODE_MASK: u32 = 0o7777;

/// Part of the name of the temporary file a save goes through, which
/// watchers must not report.
pub(crate) const TEMPORARY_MARKER: &str = ".vireo-tmp-";

/// Mode for files that did not exist before; the server's umask trims it.
const NEW_FILE_MODE: u32 = 0o644;

/// Largest file [`Fs::read`] returns whole. The host decides what a file holds, and one that
/// never ends, such as a link to a device, would otherwise be read until memory runs out.
pub const LARGEST_READ: u64 = 64 << 20;

/// A remote host's files, presented as local-looking paths.
///
/// Paths live under [`RemoteFs::root`], a virtual directory per host (see
/// the crate docs): remote `/home/me/a.rs` of host `box` is
/// `\\vireo-ssh\box\home\me\a.rs` on Windows and `/vireo-ssh/box/home/me/a.rs`
/// elsewhere. Those paths must only be handed to this type, never to
/// `std::fs`.
///
/// All requests share the session's single SFTP channel, which is reopened
/// when it dies while the SSH connection lives.
#[derive(Debug, Clone)]
pub struct RemoteFs {
    session: Session,
    root: PathBuf,
}

impl RemoteFs {
    /// Files of the host `session` is connected to.
    pub fn new(session: Session) -> Self {
        let root = paths::root_for(&session.host().alias);
        Self { session, root }
    }

    /// The connection this file system uses.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The virtual directory standing for the remote `/`.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The remote POSIX path of `local`, joined with `/` on every platform,
    /// or `None` when it lies outside [`root`](Self::root).
    pub fn to_remote(&self, local: &Path) -> Option<String> {
        paths::to_remote(&self.root, local)
    }

    /// The virtual local path of a remote POSIX path.
    pub fn to_local(&self, remote: &str) -> PathBuf {
        paths::to_local(&self.root, remote)
    }

    /// The contents of the file at `path`, read no further than `limit` bytes: a file that is
    /// longer is not read, and fails with [`io::ErrorKind::InvalidData`]. For files whose length
    /// the host decides and the application reads whole, such as a project's manifests.
    pub fn read_within(&self, path: &Path, limit: u64) -> BoxFuture<'static, io::Result<Vec<u8>>> {
        self.start_at(path, move |session, remote| {
            with_sftp(session, true, move |sftp| {
                let remote = remote.clone();
                async move {
                    let file = sftp.open(remote).await?;
                    let mut bytes = Vec::new();
                    file.take(limit.saturating_add(1))
                        .read_to_end(&mut bytes)
                        .await?;
                    if bytes.len() as u64 > limit {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("the file is longer than {limit} bytes"),
                        )
                        .into());
                    }
                    Ok(bytes)
                }
            })
        })
    }

    /// Project search in the folder `root` of this host, run there; `None`
    /// when `root` is not on this host.
    pub fn text_search(&self, root: &Path) -> Option<RemoteSearch> {
        let remote = self.to_remote(root)?;
        Some(
            RemoteSearch::new(Arc::new(self.session.clone()), self.root.clone(), remote)
                .reading_files_through(Arc::new(self.clone())),
        )
    }

    /// Starts watching the folder `root` of this host for changes made by
    /// other programs. `targets` tells the fallback that polls which files
    /// and folders matter.
    ///
    /// # Errors
    /// `root` is not on this host, or the watcher's thread could not start.
    pub fn watch(
        &self,
        root: &Path,
        targets: WatchTargets,
        on_changes: impl Fn(Vec<PathChange>) + Send + 'static,
    ) -> io::Result<RemoteWatcher> {
        let remote = self.remote(root)?;
        RemoteWatcher::start(
            WatchConfig {
                runner: Arc::new(self.session.clone()),
                fs: Arc::new(self.clone()),
                fs_root: self.root.clone(),
                root: remote,
                targets,
                pace: PollPace::default(),
            },
            on_changes,
        )
    }

    fn remote(&self, path: &Path) -> io::Result<String> {
        self.to_remote(path).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{} is not on host {}",
                    path.display(),
                    self.session.host().alias
                ),
            )
        })
    }

    fn start<T, F>(&self, work: impl FnOnce(Session) -> F) -> BoxFuture<'static, io::Result<T>>
    where
        T: Send + 'static,
        F: Future<Output = io::Result<T>> + Send + 'static,
    {
        let task = runtime::spawn(work(self.session.clone()));
        async move {
            task.await
                .unwrap_or_else(|_| Err(io::Error::other("ssh runtime stopped")))
        }
        .boxed()
    }

    /// Like [`start`](Self::start) for a path that may be off-root.
    fn start_at<T, F>(
        &self,
        path: &Path,
        work: impl FnOnce(Session, String) -> F,
    ) -> BoxFuture<'static, io::Result<T>>
    where
        T: Send + 'static,
        F: Future<Output = io::Result<T>> + Send + 'static,
    {
        match self.remote(path) {
            Ok(remote) => self.start(|session| work(session, remote)),
            Err(error) => futures::future::ready(Err(error)).boxed(),
        }
    }
}

impl Fs for RemoteFs {
    fn read(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<u8>>> {
        self.read_within(path, LARGEST_READ)
    }

    fn write(&self, path: &Path, contents: Vec<u8>) -> BoxFuture<'static, io::Result<()>> {
        let contents = Arc::new(contents);
        self.start_at(path, |session, remote| {
            with_sftp(session, true, move |sftp| {
                let remote = remote.clone();
                let contents = Arc::clone(&contents);
                async move { write_atomic(&sftp, &remote, &contents).await }
            })
        })
    }

    fn read_dir(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<DirEntry>>> {
        let directory = path.to_path_buf();
        self.start_at(path, |session, remote| {
            with_sftp(session, true, move |sftp| {
                let remote = remote.clone();
                let directory = directory.clone();
                async move {
                    let entries = sftp.read_dir(remote).await?;
                    Ok(entries
                        // A name that is not one here (on Windows `C:x`, `\\server\share`) would
                        // make the path of its entry lead elsewhere than into this folder.
                        .filter(|entry| paths::is_local_name(&entry.file_name()))
                        .map(|entry| {
                            let name = entry.file_name();
                            DirEntry {
                                path: directory.join(&*paths::local_segment(&name)),
                                kind: kind_of(entry.file_type()),
                                name,
                            }
                        })
                        .collect())
                }
            })
        })
    }

    fn metadata(&self, path: &Path) -> BoxFuture<'static, io::Result<Metadata>> {
        self.start_at(path, |session, remote| {
            with_sftp(session, true, move |sftp| {
                let remote = remote.clone();
                async move {
                    let attrs = sftp.metadata(remote).await?;
                    Ok(Metadata {
                        kind: kind_of(attrs.file_type()),
                        len: attrs.len(),
                        modified: attrs.modified().ok(),
                        readonly: attrs.permissions.is_some() && attrs.permissions().is_readonly(),
                    })
                }
            })
        })
    }

    fn create_dir(&self, path: &Path) -> BoxFuture<'static, io::Result<()>> {
        self.start_at(path, |session, remote| {
            with_sftp(session, false, move |sftp| {
                let remote = remote.clone();
                async move { make_dirs(&sftp, &remote).await }
            })
        })
    }

    fn remove(&self, path: &Path) -> BoxFuture<'static, io::Result<()>> {
        self.start_at(path, |session, remote| {
            with_sftp(session, false, move |sftp| {
                let remote = remote.clone();
                async move { remove_all(&sftp, remote).await }
            })
        })
    }

    fn rename(&self, from: &Path, to: &Path) -> BoxFuture<'static, io::Result<()>> {
        let (from, to) = match (self.remote(from), self.remote(to)) {
            (Ok(from), Ok(to)) => (from, to),
            (Err(error), _) | (_, Err(error)) => return futures::future::ready(Err(error)).boxed(),
        };
        self.start(|session| {
            with_sftp(session, false, move |sftp| {
                let (from, to) = (from.clone(), to.clone());
                async move {
                    // Like `std::fs::rename`, replace an existing target.
                    if !sftp.posix_rename(from.clone(), to.clone()).await? {
                        sftp.rename(from, to).await?;
                    }
                    Ok(())
                }
            })
        })
    }

    fn canonicalize(&self, path: &Path) -> BoxFuture<'static, io::Result<PathBuf>> {
        let root = self.root.clone();
        self.start_at(path, move |session, remote| {
            with_sftp(session, true, move |sftp| {
                let (remote, root) = (remote.clone(), root.clone());
                async move { Ok(paths::to_local(&root, &sftp.canonicalize(remote).await?)) }
            })
        })
    }

    fn is_local(&self) -> bool {
        false
    }
}

/// An SFTP failure, or one of ours that has no SFTP status.
enum OpError {
    Sftp(SftpError),
    Io(io::Error),
}

impl From<SftpError> for OpError {
    fn from(error: SftpError) -> Self {
        Self::Sftp(error)
    }
}

impl From<io::Error> for OpError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

type OpResult<T> = Result<T, OpError>;

impl OpError {
    /// Whether the channel itself failed, as opposed to the server refusing
    /// the request.
    fn is_transport(&self) -> bool {
        match self {
            Self::Sftp(SftpError::Status(status)) => matches!(
                status.status_code,
                StatusCode::ConnectionLost | StatusCode::NoConnection
            ),
            Self::Sftp(_) => true,
            Self::Io(_) => false,
        }
    }

    fn into_io(self) -> io::Error {
        match self {
            Self::Io(error) => error,
            Self::Sftp(error) => {
                let kind = match &error {
                    SftpError::Status(status) => match status.status_code {
                        StatusCode::NoSuchFile => io::ErrorKind::NotFound,
                        StatusCode::PermissionDenied => io::ErrorKind::PermissionDenied,
                        StatusCode::OpUnsupported => io::ErrorKind::Unsupported,
                        StatusCode::BadMessage => io::ErrorKind::InvalidData,
                        StatusCode::ConnectionLost | StatusCode::NoConnection => {
                            io::ErrorKind::NotConnected
                        }
                        _ => io::ErrorKind::Other,
                    },
                    SftpError::Timeout => io::ErrorKind::TimedOut,
                    _ => io::ErrorKind::Other,
                };
                io::Error::new(kind, error)
            }
        }
    }
}

/// Runs `op` on the session's SFTP channel. A channel failure drops the
/// channel so the next request opens a fresh one; with `retry` the request
/// is also repeated once on it, which is only right for idempotent work.
async fn with_sftp<T, F, Fut>(session: Session, retry: bool, op: F) -> io::Result<T>
where
    F: Fn(Arc<SftpSession>) -> Fut,
    Fut: Future<Output = OpResult<T>>,
{
    let mut retries_left = usize::from(retry);
    loop {
        let sftp = session.sftp().await.map_err(io::Error::from)?;
        match op(Arc::clone(&sftp)).await {
            Ok(value) => return Ok(value),
            Err(error) if error.is_transport() => {
                session.reset_sftp(&sftp).await;
                if !session.is_connected() {
                    return Err(RemoteError::Disconnected.into());
                }
                if retries_left == 0 {
                    return Err(error.into_io());
                }
                retries_left -= 1;
            }
            Err(error) => return Err(error.into_io()),
        }
    }
}

fn kind_of(file_type: FileType) -> FileKind {
    match file_type {
        FileType::File => FileKind::File,
        FileType::Dir => FileKind::Dir,
        FileType::Symlink => FileKind::Symlink,
        FileType::Other => FileKind::Other,
    }
}

/// Splits a remote path into its directory and last component.
fn split_remote(path: &str) -> (&str, &str) {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) => ("/", &trimmed[1..]),
        Some(index) => (&trimmed[..index], &trimmed[index + 1..]),
        None => (".", trimmed),
    }
}

fn join_remote(directory: &str, name: &str) -> String {
    if directory.ends_with('/') {
        format!("{directory}{name}")
    } else {
        format!("{directory}/{name}")
    }
}

/// A name part no other writer will pick.
fn unique_suffix() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    // A fresh `RandomState` is seeded by the OS.
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    hasher.write_u32(std::process::id());
    format!("{:016x}", hasher.finish())
}

fn is_status(error: &SftpError, code: StatusCode) -> bool {
    matches!(error, SftpError::Status(status) if status.status_code == code)
}

/// Replaces `remote` with `contents` through a temporary file in the same
/// directory, so readers see the old or the new file and a failed write
/// leaves the old one. The temporary file is renamed over the target with
/// `posix-rename@openssh.com`; servers without it get a plain rename, and if
/// that refuses to replace, the target is removed first, which leaves a short
/// window with no file. Where the directory forbids new files, the target is
/// written in place.
async fn write_atomic(sftp: &SftpSession, remote: &str, contents: &[u8]) -> OpResult<()> {
    // Replace what a symlink points at, not the link.
    let target = match sftp.symlink_metadata(remote.to_owned()).await {
        Ok(attrs) if attrs.is_symlink() => sftp
            .canonicalize(remote.to_owned())
            .await
            .unwrap_or_else(|_| remote.to_owned()),
        _ => remote.to_owned(),
    };
    let existing_mode = match sftp.metadata(target.clone()).await {
        Ok(attrs) if attrs.permissions.is_some() => {
            Some(attrs.permissions.unwrap_or_default() & MODE_MASK)
        }
        _ => None,
    };

    let (directory, name) = split_remote(&target);
    let temporary = join_remote(
        directory,
        &format!(".{name}{TEMPORARY_MARKER}{}", unique_suffix()),
    );
    let attributes = FileAttributes {
        permissions: Some(existing_mode.unwrap_or(NEW_FILE_MODE)),
        ..FileAttributes::empty()
    };

    let opened = sftp
        .open_with_flags_and_attributes(
            temporary.clone(),
            OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
            attributes,
        )
        .await;
    let mut file = match opened {
        Ok(file) => file,
        Err(error) if is_status(&error, StatusCode::PermissionDenied) => {
            sftp.write(target, contents).await?;
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };

    let stored = async {
        file.write_all(contents).await?;
        file.close().await?;
        Ok::<(), io::Error>(())
    }
    .await;
    if let Err(error) = stored {
        let _ = sftp.remove_file(temporary).await;
        return Err(error.into());
    }

    if let Some(mode) = existing_mode {
        // The umask may have narrowed the mode given at creation.
        let attributes = FileAttributes {
            permissions: Some(mode),
            ..FileAttributes::empty()
        };
        if let Err(error) = sftp.set_metadata(temporary.clone(), attributes).await {
            tracing::debug!(%error, "could not copy permissions to the new file");
        }
    }

    if let Err(error) = replace(sftp, &temporary, &target).await {
        let _ = sftp.remove_file(temporary).await;
        return Err(error.into());
    }
    Ok(())
}

async fn replace(sftp: &SftpSession, temporary: &str, target: &str) -> Result<(), SftpError> {
    if sftp
        .posix_rename(temporary.to_owned(), target.to_owned())
        .await?
    {
        return Ok(());
    }
    if sftp
        .rename(temporary.to_owned(), target.to_owned())
        .await
        .is_ok()
    {
        return Ok(());
    }
    match sftp.remove_file(target.to_owned()).await {
        Ok(()) => {}
        Err(error) if is_status(&error, StatusCode::NoSuchFile) => {}
        Err(error) => return Err(error),
    }
    sftp.rename(temporary.to_owned(), target.to_owned()).await
}

/// `mkdir -p`: creates the missing directories, tolerating ones that appear
/// meanwhile.
async fn make_dirs(sftp: &SftpSession, remote: &str) -> OpResult<()> {
    let mut missing = Vec::new();
    let mut current = remote.trim_end_matches('/').to_owned();
    while !current.is_empty() {
        match sftp.metadata(current.clone()).await {
            Ok(attrs) if attrs.is_dir() => break,
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{current} exists and is not a directory"),
                )
                .into());
            }
            Err(error) if is_status(&error, StatusCode::NoSuchFile) => {
                let parent = split_remote(&current).0.to_owned();
                missing.push(std::mem::replace(&mut current, parent));
                if current == "." {
                    break;
                }
            }
            Err(error) => return Err(error.into()),
        }
    }
    for directory in missing.into_iter().rev() {
        if let Err(error) = sftp.create_dir(directory.clone()).await {
            let raced = matches!(sftp.metadata(directory).await, Ok(attrs) if attrs.is_dir());
            if !raced {
                return Err(error.into());
            }
        }
    }
    Ok(())
}

/// Removes a file, a symlink (not what it points at) or a directory tree.
async fn remove_all(sftp: &SftpSession, remote: String) -> OpResult<()> {
    let top = sftp.symlink_metadata(remote.clone()).await?;
    // Entries still to delete; a directory is queued again, marked, to be
    // removed once its children are gone.
    let mut pending = vec![(remote, top.is_dir(), false)];
    while let Some((path, is_dir, children_done)) = pending.pop() {
        if !is_dir {
            sftp.remove_file(path).await?;
        } else if children_done {
            sftp.remove_dir(path).await?;
        } else {
            // Looked at again now that the directory is entered: one that was swapped for a link
            // since it was listed would be followed, and what it points at emptied. A link is
            // removed as the link it is.
            if !sftp.symlink_metadata(path.clone()).await?.is_dir() {
                sftp.remove_file(path).await?;
                continue;
            }
            let entries: Vec<_> = sftp.read_dir(path.clone()).await?.collect();
            pending.push((path.clone(), true, true));
            for entry in entries {
                let child = join_remote(&path, &entry.file_name());
                pending.push((child, entry.file_type().is_dir(), false));
            }
        }
    }
    Ok(())
}
