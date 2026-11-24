use std::path::{Path, PathBuf};

use gix::discover::upwards;

use crate::cli::run_checked;
use crate::error::GitError;

/// How many commits [`Repository::ahead_behind`] counts on each side before giving up.
const AHEAD_BEHIND_LIMIT: usize = 10_000;

/// An open Git repository with a working tree.
///
/// Not `Sync`: open one per thread, which is cheap.
#[derive(Clone)]
pub struct Repository {
    inner: gix::Repository,
    workdir: PathBuf,
}

impl std::fmt::Debug for Repository {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Repository")
            .field("workdir", &self.workdir)
            .finish_non_exhaustive()
    }
}

impl Repository {
    /// Opens the repository containing `path`, searching its ancestors.
    ///
    /// Returns `Ok(None)` when `path` is outside any repository, or inside a bare one.
    ///
    /// # Errors
    /// Fails when a repository is found but cannot be opened.
    pub fn discover(path: &Path) -> Result<Option<Self>, GitError> {
        // The folder's own repository is wanted whatever this process
        // inherited: `GIT_DIR` or `GIT_INDEX_FILE` from a hook or a shell
        // would otherwise point the status at another repository's index.
        let mut permissions = gix::open::Permissions::default();
        permissions.env.git_prefix = gix::sec::Permission::Deny;
        permissions.env.objects = gix::sec::Permission::Deny;
        let options = gix::open::Options::default().permissions(permissions);
        let inner = match gix::discover_opts(path, upwards::Options::default(), options) {
            Ok(repo) => repo,
            Err(err) => {
                let not_found = err.downcast_any_ref::<upwards::Error>().is_some_and(|e| {
                    matches!(
                        e,
                        upwards::Error::NoGitRepository { .. }
                            | upwards::Error::NoGitRepositoryWithinCeiling { .. }
                            | upwards::Error::NoGitRepositoryWithinFs { .. }
                    )
                });
                return if not_found {
                    Ok(None)
                } else {
                    Err(GitError::backend(&err))
                };
            }
        };
        let Some(workdir) = inner.workdir().map(simplify) else {
            return Ok(None);
        };
        Ok(Some(Self { inner, workdir }))
    }

    /// Creates a repository in the folder `path`, which is left as it is if it holds one already,
    /// and opens it. Callers offer this only for folders that lie in no repository, since it makes
    /// a nested one inside any other.
    ///
    /// # Errors
    /// Fails when git cannot run or the folder cannot be written to.
    pub fn init(path: &Path) -> Result<Self, GitError> {
        run_checked(path, &["init", "--quiet"], None, false)?;
        Self::discover(path)?.ok_or_else(|| GitError::OutsideRepository(path.to_path_buf()))
    }

    pub(crate) fn inner(&self) -> &gix::Repository {
        &self.inner
    }

    /// Root of the working tree.
    #[must_use]
    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    /// Short name of the current branch, or the abbreviated commit id when `HEAD` is detached.
    /// `None` when `HEAD` cannot be read.
    #[must_use]
    pub fn branch(&self) -> Option<String> {
        let head = self.inner.head().ok()?;
        match head.referent_name() {
            Some(name) => Some(name.shorten().to_string()),
            None => head.id().map(|id| id.shorten_or_id().to_string()),
        }
    }

    /// `true` when `HEAD` points at a commit instead of a branch.
    #[must_use]
    pub fn is_detached(&self) -> bool {
        self.inner.head().is_ok_and(|head| head.is_detached())
    }

    /// Commits `(ahead, behind)` of the current branch relative to its upstream.
    ///
    /// `None` when there is no branch, no configured upstream, or the upstream was never fetched.
    /// Counts stop at a large limit so diverged histories stay cheap.
    #[must_use]
    pub fn ahead_behind(&self) -> Option<(usize, usize)> {
        let head = self.inner.head().ok()?;
        let local = head.id()?.detach();
        let tracking = self.tracking_ref()?;
        let upstream = self
            .inner
            .find_reference(tracking.as_ref())
            .ok()?
            .peel_to_id()
            .ok()?
            .detach();
        if local == upstream {
            return Some((0, 0));
        }
        Some((
            self.count_only_in(local, upstream)?,
            self.count_only_in(upstream, local)?,
        ))
    }

    /// The remote-tracking reference the current branch follows, whether or not it exists yet.
    pub(crate) fn tracking_ref(&self) -> Option<gix::refs::FullName> {
        let head = self.inner.head().ok()?;
        self.inner
            .branch_remote_tracking_ref_name(head.referent_name()?, gix::remote::Direction::Fetch)?
            .ok()
    }

    /// Number of commits reachable from `tip` but not from `hidden`.
    fn count_only_in(&self, tip: gix::ObjectId, hidden: gix::ObjectId) -> Option<usize> {
        let walk = self
            .inner
            .rev_walk([tip])
            .with_hidden([hidden])
            .all()
            .ok()?;
        Some(walk.take(AHEAD_BEHIND_LIMIT).flatten().count())
    }

    /// Content of `path` at `HEAD`, with CRLF turned into `\n` to match editor buffers.
    ///
    /// `None` when the file is not in `HEAD` (untracked, new, or no commit yet), is not a regular
    /// file, or is binary or not valid UTF-8. `path` may be absolute (inside the working tree) or
    /// relative to it.
    ///
    /// # Errors
    /// Fails when `HEAD` or its objects cannot be read.
    pub fn head_text(&self, path: &Path) -> Result<Option<String>, GitError> {
        let Some(rela) = self.relative(path) else {
            return Ok(None);
        };
        let mut head = self.inner.head().map_err(|e| GitError::backend(&e))?;
        if head.is_unborn() {
            return Ok(None);
        }
        let tree = head
            .peel_to_commit()
            .and_then(|commit| commit.tree())
            .map_err(|e| GitError::backend(&e))?;
        let Some(entry) = tree
            .lookup_entry_by_path(&rela)
            .map_err(|e| GitError::backend(&e))?
        else {
            return Ok(None);
        };
        if !entry.mode().is_blob() {
            return Ok(None);
        }
        let object = entry.object().map_err(|e| GitError::backend(&e))?;
        let Ok(text) = std::str::from_utf8(&object.data) else {
            return Ok(None);
        };
        if text.contains('\0') {
            return Ok(None);
        }
        Ok(Some(if text.contains('\r') {
            text.replace("\r\n", "\n")
        } else {
            text.to_owned()
        }))
    }

    /// `path` relative to the working tree, or `None` when it lies outside.
    pub(crate) fn relative(&self, path: &Path) -> Option<PathBuf> {
        if path.is_relative() {
            return Some(path.to_path_buf());
        }
        simplify(path)
            .strip_prefix(&self.workdir)
            .ok()
            .map(Path::to_path_buf)
    }
}

/// Drops the `\\?\` prefix Windows APIs add, so paths compare equal to what the interface holds.
fn simplify(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(rest) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\"))
            && !rest.starts_with("UNC\\")
        {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}
