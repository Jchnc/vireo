use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gix::bstr::BStr;
use gix::status::{Item, UntrackedFiles, index_worktree};

use crate::error::GitError;
use crate::guard;
use crate::repository::Repository;

/// State of a path relative to `HEAD` and the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileStatus {
    /// Not known to Git and not ignored.
    Untracked,
    /// Deleted (staged or not).
    Deleted,
    /// Renamed in the index.
    Renamed,
    /// New in the index.
    Added,
    /// Content or mode differs from the index or `HEAD`.
    Modified,
    /// Unmerged: the index holds conflicting stages.
    Conflicted,
}

impl FileStatus {
    /// Display priority. Deleted and renamed share a rank so neither hides the other's colour.
    fn rank(self) -> u8 {
        match self {
            Self::Untracked => 0,
            Self::Deleted | Self::Renamed => 1,
            Self::Added => 2,
            Self::Modified => 3,
            Self::Conflicted => 4,
        }
    }
}

/// Status of every changed file of a repository, keyed by absolute path.
#[derive(Clone, Debug, Default)]
pub struct Status {
    files: HashMap<PathBuf, FileStatus>,
    dirs: HashMap<PathBuf, FileStatus>,
}

impl Status {
    /// All changed files by absolute path. Ignored and unchanged files are absent.
    #[must_use]
    pub fn files(&self) -> &HashMap<PathBuf, FileStatus> {
        &self.files
    }

    /// Status of one file, if it changed.
    #[must_use]
    pub fn file_status(&self, path: &Path) -> Option<FileStatus> {
        self.files.get(path).copied()
    }

    /// The strongest status among the changed files below `dir`, for colouring folders.
    #[must_use]
    pub fn dir_status(&self, dir: &Path) -> Option<FileStatus> {
        self.dirs.get(dir).copied()
    }

    /// `true` when nothing changed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    fn record(&mut self, workdir: &Path, rela: &BStr, status: FileStatus) {
        let mut path = workdir.to_path_buf();
        // Git paths always use `/`; pushing components yields the native separator on Windows.
        for part in rela.split(|&b| b == b'/') {
            if !part.is_empty() {
                match gix::path::from_byte_slice(part) {
                    Ok(part) => path.push(part),
                    // Only reachable on Windows with non-UTF-8 names, which it cannot store anyway.
                    Err(_) => path.push(String::from_utf8_lossy(part).as_ref()),
                }
            }
        }
        self.record_path(workdir, &path, status);
    }

    /// Notes that the file at `path`, below `workdir`, is in `status`, and the folders above it.
    pub(crate) fn record_path(&mut self, workdir: &Path, path: &Path, status: FileStatus) {
        let path = path.to_path_buf();
        let slot = self.files.entry(path.clone()).or_insert(status);
        if status.rank() > slot.rank() {
            *slot = status;
        }
        let status = *slot;

        // Ancestors always hold at least their child's rank, so stop at the first one that
        // already outranks it.
        let mut dir = path.parent();
        while let Some(parent) = dir {
            if !parent.starts_with(workdir) {
                break;
            }
            match self.dirs.get_mut(parent) {
                Some(existing) if existing.rank() >= status.rank() => break,
                Some(existing) => *existing = status,
                None => {
                    self.dirs.insert(parent.to_path_buf(), status);
                }
            }
            dir = parent.parent();
        }
    }
}

impl Repository {
    /// Computes the status of the working tree against the index and `HEAD`.
    ///
    /// Staged and unstaged changes are folded into a single state per file, with the priority
    /// conflicted, modified, added, deleted or renamed, untracked. Ignored files are not reported,
    /// and neither is anything inside an ignored directory. Submodules are skipped to keep the
    /// call cheap.
    ///
    /// # Errors
    /// Fails when the index, `HEAD` or the working tree cannot be read.
    pub fn status(&self) -> Result<Status, GitError> {
        let Some(inner) = self.local() else {
            return self.remote_status();
        };
        let guarded = guard::without_local_filters(inner, self.workdir())?;
        let platform = guarded
            .as_ref()
            .unwrap_or(inner)
            .status(gix::progress::Discard)
            .map_err(|e| GitError::backend(&e))?
            .untracked_files(UntrackedFiles::Files)
            // An unstaged rename shows as a deletion plus an untracked file, as `git status` does;
            // detecting it would hash every candidate.
            .index_worktree_rewrites(None)
            .index_worktree_submodules(gix::status::Submodule::Given {
                ignore: gix::submodule::config::Ignore::All,
                check_dirty: false,
            });
        let iter = platform
            .into_iter(None)
            .map_err(|e| GitError::backend(&e))?;

        let workdir = self.workdir();
        let mut status = Status::default();
        for item in iter {
            match item.map_err(|e| GitError::backend(&e))? {
                Item::IndexWorktree(item) => record_index_worktree(&mut status, workdir, item),
                Item::TreeIndex(change) => record_tree_index(&mut status, workdir, &change),
            }
        }
        Ok(status)
    }
}

fn record_index_worktree(status: &mut Status, workdir: &Path, item: index_worktree::Item) {
    use gix::status::plumbing::index_as_worktree::{Change, EntryStatus};
    match item {
        index_worktree::Item::Modification {
            rela_path,
            status: entry,
            ..
        } => {
            let kind = match entry {
                EntryStatus::Conflict { .. } => FileStatus::Conflicted,
                EntryStatus::Change(Change::Removed) => FileStatus::Deleted,
                EntryStatus::Change(_) => FileStatus::Modified,
                EntryStatus::IntentToAdd => FileStatus::Added,
                // Only a stat refresh is pending; the content is unchanged.
                EntryStatus::NeedsUpdate(_) => return,
            };
            status.record(workdir, rela_path.as_ref(), kind);
        }
        index_worktree::Item::DirectoryContents { entry, .. } => {
            let untracked = matches!(entry.status, gix::dir::entry::Status::Untracked);
            let is_dir = matches!(entry.disk_kind, Some(gix::dir::entry::Kind::Directory));
            if untracked && !is_dir {
                status.record(workdir, entry.rela_path.as_ref(), FileStatus::Untracked);
            }
        }
        index_worktree::Item::Rewrite { dirwalk_entry, .. } => {
            status.record(
                workdir,
                dirwalk_entry.rela_path.as_ref(),
                FileStatus::Renamed,
            );
        }
    }
}

fn record_tree_index(status: &mut Status, workdir: &Path, change: &gix::diff::index::Change) {
    use gix::diff::index::ChangeRef;
    let kind = match change {
        ChangeRef::Addition { .. } | ChangeRef::Rewrite { copy: true, .. } => FileStatus::Added,
        ChangeRef::Deletion { .. } => FileStatus::Deleted,
        ChangeRef::Modification { .. } => FileStatus::Modified,
        ChangeRef::Rewrite { copy: false, .. } => FileStatus::Renamed,
    };
    status.record(workdir, change.location(), kind);
}
