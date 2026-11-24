//! Repositories on another machine: which folders are there, and how they are read.
//!
//! A [`Runner`] registered for a folder makes [`Repository::discover`] open the repositories
//! below it by running git through the runner. The paths stay the ones this machine knows. What
//! gix reads from the files of a repository is asked of git instead, in as few commands as the
//! question needs, since each one travels over the network.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::changes::{Changes, FileChange, parse_porcelain_v2};
use crate::cli::{Runner, run};
use crate::error::GitError;
use crate::repository::Repository;
use crate::status::{FileStatus, Status};
use crate::sync::SyncStatus;

static RUNNERS: Mutex<Vec<(PathBuf, Arc<dyn Runner>)>> = Mutex::new(Vec::new());

fn runners() -> MutexGuard<'static, Vec<(PathBuf, Arc<dyn Runner>)>> {
    RUNNERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Makes the repositories below `root` the ones `runner` runs git for. Dropping the result ends
/// that, unless another runner has taken the folder over meanwhile.
#[must_use = "the folder is released when this is dropped"]
pub fn register(root: PathBuf, runner: Arc<dyn Runner>) -> Registration {
    let mut all = runners();
    all.retain(|(known, _)| *known != root);
    all.push((root.clone(), Arc::clone(&runner)));
    Registration { root, runner }
}

/// The hold a runner has on a folder; see [`register`].
pub struct Registration {
    root: PathBuf,
    runner: Arc<dyn Runner>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        runners()
            .retain(|(root, runner)| !(*root == self.root && Arc::ptr_eq(runner, &self.runner)));
    }
}

/// The runner registered for the folder `path` is in, if any.
pub(crate) fn runner_for(path: &Path) -> Option<Arc<dyn Runner>> {
    runners()
        .iter()
        .filter(|(root, _)| path.starts_with(root))
        .max_by_key(|(root, _)| root.components().count())
        .map(|(_, runner)| Arc::clone(runner))
}

/// What the status bar and the file tree show of a repository, read together.
#[derive(Debug, Clone, Default)]
pub struct Overview {
    /// The branch, or the abbreviated commit when `HEAD` is detached.
    pub branch: Option<String>,
    /// How the branch stands against its upstream.
    pub sync: SyncStatus,
    /// The files that changed; `None` when they could not be read.
    pub status: Option<Status>,
    /// The commit `HEAD` points at.
    pub head: Option<String>,
}

impl Repository {
    /// The branch, how it stands against its upstream, the changed files and `HEAD`, in one
    /// reading: for a repository on another machine, a command or two rather than one for
    /// each.
    #[must_use]
    pub fn overview(&self) -> Overview {
        if !self.is_remote() {
            return Overview {
                branch: self.branch(),
                sync: self.sync_status(),
                status: self
                    .status()
                    .map_err(|err| tracing::debug!("git status failed: {err}"))
                    .ok(),
                head: self.head_id(),
            };
        }
        let Ok(out) = run(
            self.target(),
            &[
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--untracked-files=all",
            ],
            None,
            true,
        ) else {
            return Overview::default();
        };
        if !out.success {
            return Overview::default();
        }
        let header = BranchHeader::parse(&out.stdout);
        let changes = parse_porcelain_v2(self.workdir(), &out.stdout);
        Overview {
            branch: header.name(),
            sync: SyncStatus {
                branch: header.branch.clone(),
                upstream: header.upstream.clone(),
                ahead: header.ahead,
                behind: header.behind,
                has_remote: header.upstream.is_some() || !self.remotes().is_empty(),
            },
            status: Some(Status::from_changes(self.workdir(), &changes)),
            head: header.head,
        }
    }

    pub(crate) fn remote_branch(&self) -> Option<String> {
        if let Some(name) = self.symbolic_head() {
            return Some(name);
        }
        let out = run(self.target(), &["rev-parse", "--short", "HEAD"], None, true).ok()?;
        out.success.then(|| out.stdout_text())
    }

    /// The branch `HEAD` is on, `None` when it is detached.
    fn symbolic_head(&self) -> Option<String> {
        let out = run(
            self.target(),
            &["symbolic-ref", "--short", "--quiet", "HEAD"],
            None,
            true,
        )
        .ok()?;
        (out.success && !out.stdout_text().is_empty()).then(|| out.stdout_text())
    }

    pub(crate) fn remote_is_detached(&self) -> bool {
        self.symbolic_head().is_none()
    }

    pub(crate) fn remote_ahead_behind(&self) -> Option<(usize, usize)> {
        let out = run(
            self.target(),
            &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
            None,
            true,
        )
        .ok()?;
        if !out.success {
            return None;
        }
        let text = out.stdout_text();
        let (ahead, behind) = text.split_once('\t')?;
        Some((ahead.parse().ok()?, behind.parse().ok()?))
    }

    /// The branch the current one tracks, whether or not it was fetched yet.
    pub(crate) fn remote_upstream(&self) -> Option<String> {
        let branch = self.symbolic_head()?;
        let out = run(
            self.target(),
            &[
                "for-each-ref".to_owned(),
                "--format=%(upstream:short)".to_owned(),
                format!("refs/heads/{branch}"),
            ],
            None,
            true,
        )
        .ok()?;
        let name = out.stdout_text();
        (out.success && !name.is_empty()).then_some(name)
    }

    pub(crate) fn remote_remotes(&self) -> Vec<String> {
        run(self.target(), &["remote"], None, true)
            .ok()
            .filter(|out| out.success)
            .map(|out| out.stdout_text().lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    pub(crate) fn remote_head_id(&self) -> Option<String> {
        let out = run(
            self.target(),
            &["rev-parse", "--verify", "--quiet", "HEAD"],
            None,
            true,
        )
        .ok()?;
        (out.success && !out.stdout_text().is_empty()).then(|| out.stdout_text())
    }

    pub(crate) fn remote_user_email(&self) -> Option<String> {
        let out = run(self.target(), &["config", "user.email"], None, true).ok()?;
        (out.success && !out.stdout_text().is_empty()).then(|| out.stdout_text())
    }

    pub(crate) fn remote_head_text(&self, rela: &Path) -> Result<Option<String>, GitError> {
        let spec = rela
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let out = run(
            self.target(),
            &[
                "cat-file".to_owned(),
                "blob".to_owned(),
                format!("HEAD:{spec}"),
            ],
            None,
            true,
        )?;
        if !out.success {
            return Ok(None);
        }
        let Ok(text) = String::from_utf8(out.stdout) else {
            return Ok(None);
        };
        if text.contains('\0') {
            return Ok(None);
        }
        Ok(Some(if text.contains('\r') {
            text.replace("\r\n", "\n")
        } else {
            text
        }))
    }

    pub(crate) fn remote_status(&self) -> Result<Status, GitError> {
        Ok(Status::from_changes(self.workdir(), &self.changes()?))
    }
}

impl Status {
    /// The status of the files `changes` lists, with the staged and unstaged changes of a file
    /// folded into one state as [`Repository::status`] does.
    fn from_changes(workdir: &Path, changes: &Changes) -> Self {
        let mut status = Self::default();
        for (list, conflicted) in [
            (&changes.staged, false),
            (&changes.unstaged, false),
            (&changes.conflicted, true),
        ] {
            for change in list {
                let kind = if conflicted {
                    FileStatus::Conflicted
                } else {
                    match change.kind {
                        FileChange::Added => FileStatus::Added,
                        FileChange::Modified | FileChange::TypeChange => FileStatus::Modified,
                        FileChange::Deleted => FileStatus::Deleted,
                        FileChange::Renamed { .. } => FileStatus::Renamed,
                        FileChange::Untracked => FileStatus::Untracked,
                    }
                };
                status.record_path(workdir, &change.path, kind);
            }
        }
        status
    }
}

/// What `git status --branch` says of the branch, in its `# branch.*` lines.
#[derive(Debug, Default, PartialEq, Eq)]
struct BranchHeader {
    /// The commit `HEAD` is at; `None` before the first commit.
    head: Option<String>,
    /// The branch; `None` when detached.
    branch: Option<String>,
    detached: bool,
    upstream: Option<String>,
    ahead: usize,
    behind: usize,
}

impl BranchHeader {
    fn parse(data: &[u8]) -> Self {
        let mut header = Self::default();
        for entry in data.split(|byte| *byte == 0) {
            let Ok(line) = std::str::from_utf8(entry) else {
                continue;
            };
            let Some(line) = line.strip_prefix("# branch.") else {
                continue;
            };
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            match key {
                "oid" => header.head = (value != "(initial)").then(|| value.to_owned()),
                "head" if value == "(detached)" => header.detached = true,
                "head" => header.branch = Some(value.to_owned()),
                "upstream" => header.upstream = Some(value.to_owned()),
                "ab" => {
                    let count = |sign: char, text: &str| {
                        text.trim_start_matches(sign).parse::<usize>().unwrap_or(0)
                    };
                    if let Some((ahead, behind)) = value.split_once(' ') {
                        header.ahead = count('+', ahead);
                        header.behind = count('-', behind);
                    }
                }
                _ => {}
            }
        }
        header
    }

    /// The branch, or the abbreviated commit when `HEAD` is detached.
    fn name(&self) -> Option<String> {
        match (&self.branch, &self.head) {
            (Some(branch), _) => Some(branch.clone()),
            (None, Some(head)) if self.detached => Some(head.chars().take(7).collect()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_branch_lines_of_a_status_are_read() {
        let data = b"# branch.oid 0123456789abcdef\0# branch.head main\0\
                     # branch.upstream origin/main\0# branch.ab +2 -3\0\
                     1 .M N... 100644 100644 100644 aaa bbb src/a.rs\0";
        let header = BranchHeader::parse(data);
        assert_eq!(header.name().as_deref(), Some("main"));
        assert_eq!(header.head.as_deref(), Some("0123456789abcdef"));
        assert_eq!(header.upstream.as_deref(), Some("origin/main"));
        assert_eq!((header.ahead, header.behind), (2, 3));
    }

    #[test]
    fn a_detached_head_is_named_by_its_commit_and_a_new_repository_by_nothing() {
        let detached =
            BranchHeader::parse(b"# branch.oid 0123456789abcdef\0# branch.head (detached)\0");
        assert_eq!(detached.name().as_deref(), Some("0123456"));
        assert_eq!(detached.branch, None);
        let new = BranchHeader::parse(b"# branch.oid (initial)\0# branch.head trunk\0");
        assert_eq!(new.head, None);
        assert_eq!(new.name().as_deref(), Some("trunk"));
        assert_eq!((new.ahead, new.behind, new.upstream), (0, 0, None));
    }

    #[test]
    fn the_runner_of_the_deepest_folder_wins_and_goes_when_released() {
        struct Nobody;
        impl Runner for Nobody {
            fn run(
                &self,
                _: &Path,
                _: &crate::cli::Request<'_>,
            ) -> Result<crate::cli::Output, GitError> {
                Err(GitError::GitNotFound)
            }
            fn stream(
                &self,
                _: &Path,
                _: &[std::ffi::OsString],
            ) -> Result<Box<dyn crate::cli::Streaming>, GitError> {
                Err(GitError::GitNotFound)
            }
        }
        let outer: Arc<dyn Runner> = Arc::new(Nobody);
        let inner: Arc<dyn Runner> = Arc::new(Nobody);
        let root = std::env::temp_dir().join("vireo-registry-test");
        let outer_hold = register(root.clone(), Arc::clone(&outer));
        let inner_hold = register(root.join("deep"), Arc::clone(&inner));

        let found = runner_for(&root.join("deep").join("x")).expect("a runner");
        assert!(Arc::ptr_eq(&found, &inner));
        let found = runner_for(&root.join("other")).expect("a runner");
        assert!(Arc::ptr_eq(&found, &outer));
        assert!(runner_for(&std::env::temp_dir().join("elsewhere")).is_none());

        drop(inner_hold);
        let found = runner_for(&root.join("deep").join("x")).expect("a runner");
        assert!(Arc::ptr_eq(&found, &outer));
        drop(outer_hold);
        assert!(runner_for(&root).is_none());
    }
}
