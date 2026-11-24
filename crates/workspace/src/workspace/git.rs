//! Version control state of the open folder: the branch, file states for
//! the tree, and changed lines for each editor's gutter.
//!
//! Every git call runs on a background thread; results are applied when
//! they arrive and dropped when a newer request replaced them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use vireo_editor_view::{EditorView, Hunk, LineChangeKind};
use vireo_git::{ChangeKind, Repository, SyncStatus, hunks};
use vireo_ui::gpui::{AppContext as _, Context, Entity, EntityId, Task};

use super::Workspace;
use super::operations::Operation;
use crate::branch_summary::BranchSummary;

/// Pause after typing before the gutter is diffed again.
const DIFF_DELAY: Duration = Duration::from_millis(150);
/// Pause after file changes before the status is read again; saves and
/// builds tend to touch many files at once.
const STATUS_DELAY: Duration = Duration::from_millis(300);

#[derive(Default)]
pub(super) struct Git {
    pub(super) branch: Option<String>,
    /// Where the branch stands against its upstream, as of the last read.
    pub(super) sync: SyncStatus,
    /// The operation running in the background, which others wait for.
    pub(super) running: Option<Operation>,
    pub(super) operation_task: Option<Task<()>>,
    /// The timer that fetches in the background now and then.
    pub(super) autofetch_timer: Option<Task<()>>,
    /// The background fetch in progress.
    pub(super) autofetch: Option<Task<()>>,
    status_task: Option<Task<()>>,
    /// Each open file's text at the last commit; `None` when it has none.
    bases: HashMap<EntityId, Option<Arc<str>>>,
    diff_tasks: HashMap<EntityId, Task<()>>,
    /// The blame being read for each editor.
    pub(super) blame_tasks: HashMap<EntityId, Task<()>>,
    /// The commit `HEAD` pointed at as of the last read.
    head: Option<String>,
}

impl Workspace {
    pub(super) fn git_root(&self) -> Option<PathBuf> {
        let project = self.project.as_ref()?;
        // Remote folders have no local repository to read.
        self.remote_fs(&project.root)
            .is_none()
            .then(|| project.root.clone())
    }

    /// Reads the branch and file states again, shortly.
    pub(super) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.git_root() else {
            self.git = Git::default();
            self.scm.0.update(cx, |panel, cx| panel.set_root(None, cx));
            self.update_branch_summary(cx);
            return;
        };
        self.git.status_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STATUS_DELAY).await;
            let read = cx
                .background_spawn(async move {
                    let repo = Repository::discover(&root).ok().flatten()?;
                    let status = repo
                        .status()
                        .map_err(|err| tracing::debug!("git status failed: {err}"))
                        .ok();
                    Some((repo.branch(), repo.sync_status(), status, repo.head_id()))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let (branch, sync, status, head) =
                    read.unwrap_or((None, SyncStatus::default(), None, None));
                this.git.branch = branch;
                this.git.sync = sync;
                // A commit or a checkout makes the blame out of date.
                if this.git.head != head {
                    this.git.head = head;
                    this.reload_blame(cx);
                }
                this.update_branch_summary(cx);
                this.scm.0.update(cx, crate::scm_panel::ScmPanel::refresh);
                if let Some(project) = &this.project {
                    project
                        .panel
                        .update(cx, |panel, cx| panel.set_git_status(status, cx));
                }
                this.reload_diff(cx);
                this.refresh_commit_graph(cx);
                // Commits and checkouts change what the gutter compares to.
                let editors: Vec<_> = this.hosts().cloned().collect();
                for editor in editors {
                    this.load_git_base(&editor, cx);
                }
                cx.notify();
            });
        }));
    }

    /// The branch for the status bar: how it stands against its upstream, and whether an
    /// operation on the remote is running.
    pub(super) fn branch_summary(&self) -> Option<BranchSummary> {
        let sync = &self.git.sync;
        Some(BranchSummary {
            name: self.git.branch.clone()?,
            upstream: sync.upstream.clone(),
            ahead: sync.ahead,
            behind: sync.behind,
            // A detached head has no branch to pull into.
            can_sync: sync.has_remote && sync.branch.is_some(),
            busy: self
                .git
                .running
                .filter(|operation| operation.is_remote())
                .map(Operation::progress),
        })
    }

    /// Passes the branch to the Source Control panel, and redraws the status bar.
    pub(super) fn update_branch_summary(&mut self, cx: &mut Context<Self>) {
        let summary = self.branch_summary();
        self.scm
            .0
            .update(cx, |panel, cx| panel.set_branch(summary, cx));
        cx.notify();
    }

    /// Fetches the committed text of `editor`'s file, then diffs it.
    pub(super) fn load_git_base(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        if self.git_root().is_none() || self.remote_fs(&path).is_some() {
            return;
        }
        let id = self.doc_id(editor);
        let editor = editor.clone();
        let task = cx.spawn(async move |this, cx| {
            let base = cx
                .background_spawn(async move {
                    let repo = Repository::discover(path.parent()?).ok().flatten()?;
                    repo.head_text(&path).ok().flatten()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.git.bases.insert(id, base.map(Arc::from));
                this.diff_now(&editor, cx);
            });
        });
        self.git.diff_tasks.insert(id, task);
    }

    /// Diffs an editor against its committed text after a short pause.
    pub(super) fn schedule_diff(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        if !self.git.bases.contains_key(&self.doc_id(editor)) {
            return;
        }
        let id = self.doc_id(editor);
        let editor = editor.clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DIFF_DELAY).await;
            let _ = this.update(cx, |this, cx| this.diff_now(&editor, cx));
        });
        self.git.diff_tasks.insert(id, task);
    }

    fn diff_now(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let id = self.doc_id(editor);
        let Some(base) = self.git.bases.get(&id).cloned() else {
            return;
        };
        // A file new to the repository is all additions.
        let base = base.unwrap_or_else(|| Arc::from(""));
        let (version, rope) = {
            let buffer = editor.read(cx).editor().buffer();
            (buffer.version(), buffer.rope().clone())
        };
        let editor = editor.clone();
        let task = cx.spawn(async move |_, cx| {
            let (base, hunks) = cx
                .background_spawn(async move {
                    let hunks = gutter_hunks(&base, &rope.to_string());
                    (base, hunks)
                })
                .await;
            editor.update(cx, |view, cx| view.set_diff(version, base, hunks, cx));
        });
        self.git.diff_tasks.insert(id, task);
    }

    /// Whether `editor`'s file is in a local repository, so it can be
    /// compared with the last commit.
    pub(crate) fn has_git_base(&self, editor: &Entity<EditorView>) -> bool {
        self.git.bases.contains_key(&self.doc_id(editor))
    }

    /// Whether `editor`'s file is known to be new to the repository, with no committed text.
    pub(super) fn is_new_to_git(&self, editor: &Entity<EditorView>) -> bool {
        matches!(self.git.bases.get(&self.doc_id(editor)), Some(None))
    }

    /// Forgets the diff state of a closed document.
    pub(super) fn forget_git(&mut self, editor: &Entity<EditorView>) {
        let id = self.doc_id(editor);
        self.git.bases.remove(&id);
        self.git.diff_tasks.remove(&id);
    }

    /// Forgets the blame request of a closed view.
    pub(super) fn forget_blame(&mut self, editor: &Entity<EditorView>) {
        self.git.blame_tasks.remove(&editor.entity_id());
    }
}

fn gutter_hunks(base: &str, current: &str) -> Vec<Hunk> {
    hunks(base, current)
        .into_iter()
        .map(|hunk| {
            let kind = match hunk.kind {
                ChangeKind::Added => LineChangeKind::Added,
                ChangeKind::Modified => LineChangeKind::Modified,
                ChangeKind::Deleted => LineChangeKind::Deleted,
            };
            Hunk {
                kind,
                rows: hunk.rows,
                base_rows: hunk.base_rows,
            }
        })
        .collect()
}
