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
use vireo_git::{ChangeKind, Overview, Repository, SyncStatus, hunks};
use vireo_ui::gpui::{AppContext as _, Context, Entity, EntityId, Task};

use super::Workspace;
use super::operations::Operation;
use super::project::Project;
use crate::branch_summary::BranchSummary;

/// What a read of a repository found; `None` for a folder in no repository.
type GitRead = Option<Overview>;

/// Pause after typing before the gutter is diffed again.
const DIFF_DELAY: Duration = Duration::from_millis(150);
/// Pause after file changes before the status is read again; saves and
/// builds tend to touch many files at once.
const STATUS_DELAY: Duration = Duration::from_millis(300);

#[derive(Default)]
pub(super) struct Git {
    /// The operation running in the background, which others wait for.
    pub(super) running: Option<Operation>,
    /// The folder the running operation is for.
    pub(super) running_in: Option<PathBuf>,
    pub(super) operation_task: Option<Task<()>>,
    /// The timer that fetches in the background now and then.
    pub(super) autofetch_timer: Option<Task<()>>,
    /// The background fetch in progress.
    pub(super) autofetch: Option<Task<()>>,
    /// Each open file's text at the last commit; `None` when it has none.
    bases: HashMap<EntityId, Option<Arc<str>>>,
    diff_tasks: HashMap<EntityId, Task<()>>,
    /// The blame being read for each editor.
    pub(super) blame_tasks: HashMap<EntityId, Task<()>>,
}

/// What the window knows of the repository of one folder.
#[derive(Default)]
pub(super) struct RootGit {
    pub(super) branch: Option<String>,
    /// Where the branch stands against its upstream, as of the last read.
    pub(super) sync: SyncStatus,
    /// The commit `HEAD` pointed at as of the last read.
    head: Option<String>,
    status_task: Option<Task<()>>,
}

impl Workspace {
    /// The folder the git commands are for: the repository whose Commits tab
    /// is showing, else the folder of the active file (see
    /// [`Self::active_project`]). A folder on a host has its repository read
    /// there.
    pub(super) fn git_root(&self, cx: &Context<Self>) -> Option<PathBuf> {
        let graph = self
            .commit_graph_active()
            .then(|| self.commit_graph_view())
            .flatten()
            .map(|view| view.read(cx).root().to_path_buf());
        graph
            .filter(|root| self.project_at(root).is_some())
            .or_else(|| self.active_project(cx).map(|project| project.root.clone()))
    }

    /// What is known of the repository `git_root` names.
    pub(super) fn git_state(&self, cx: &Context<Self>) -> Option<&RootGit> {
        let root = self.git_root(cx)?;
        self.project_at(&root).map(|project| &project.git)
    }

    /// The checked out branch of the repository `git_root` names.
    pub(super) fn git_branch(&self, cx: &Context<Self>) -> Option<String> {
        self.git_state(cx)?.branch.clone()
    }

    /// Reads the branch and file states of every folder again, shortly.
    pub(super) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = self
            .projects
            .iter()
            .map(|project| project.root.clone())
            .collect();
        if roots.is_empty() {
            self.update_branch_summary(cx);
            return;
        }
        self.read_git_of(roots, cx);
    }

    /// Reads the branch and file states of the folder `root` again, shortly, which is all that
    /// changes in it need.
    pub(super) fn refresh_git_of(&mut self, root: &Path, cx: &mut Context<Self>) {
        if self.project_at(root).is_some() {
            self.read_git_of(vec![root.to_path_buf()], cx);
        }
    }

    fn read_git_of(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        for root in roots {
            let at = root.clone();
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(STATUS_DELAY).await;
                let read = cx
                    .background_spawn({
                        let root = root.clone();
                        async move {
                            let repo = Repository::discover(&root).ok().flatten()?;
                            Some(repo.overview())
                        }
                    })
                    .await;
                let _ = this.update(cx, |this, cx| this.git_read(&root, read, cx));
            });
            if let Some(project) = self.project_at_mut(&at) {
                project.git.status_task = Some(task);
            }
        }
    }

    /// Takes in what the background read found of the repository of `root`.
    fn git_read(&mut self, root: &Path, read: GitRead, cx: &mut Context<Self>) {
        let Overview {
            branch,
            sync,
            status,
            head,
        } = read.unwrap_or_default();
        let Some(project) = self.project_at_mut(root) else {
            return;
        };
        project.git.branch = branch;
        project.git.sync = sync;
        // A commit or a checkout makes the blame out of date.
        let moved = project.git.head != head;
        project.git.head = head;
        project
            .panel
            .update(cx, |panel, cx| panel.set_git_status(status, cx));
        project
            .scm
            .panel
            .update(cx, crate::scm_panel::ScmPanel::refresh);
        if moved {
            self.reload_blame(cx);
        }
        self.update_branch_summary(cx);
        self.reload_diff(cx);
        self.refresh_commit_graph(cx);
        // Commits and checkouts change what the gutter compares to.
        let editors: Vec<_> = self
            .hosts()
            .filter(|editor| {
                editor
                    .read(cx)
                    .path()
                    .is_some_and(|path| path.starts_with(root))
            })
            .cloned()
            .collect();
        for editor in editors {
            self.load_git_base(&editor, cx);
        }
        cx.notify();
    }

    /// The branch of `project` for the status bar and its Source Control
    /// section: how it stands against its upstream, and whether an operation
    /// on the remote is running in it.
    fn summary_of(&self, project: &Project) -> Option<BranchSummary> {
        let sync = &project.git.sync;
        Some(BranchSummary {
            name: project.git.branch.clone()?,
            upstream: sync.upstream.clone(),
            ahead: sync.ahead,
            behind: sync.behind,
            // A detached head has no branch to pull into.
            can_sync: sync.has_remote && sync.branch.is_some(),
            busy: self
                .git
                .running
                .filter(|operation| operation.is_remote())
                .filter(|_| self.git.running_in.as_deref() == Some(project.root.as_path()))
                .map(Operation::progress),
        })
    }

    /// The branch for the status bar: that of the folder git commands are for.
    pub(super) fn branch_summary(&self, cx: &Context<Self>) -> Option<BranchSummary> {
        let root = self.git_root(cx)?;
        self.summary_of(self.project_at(&root)?)
    }

    /// Passes the branches to the Source Control sections, and redraws the status bar.
    pub(super) fn update_branch_summary(&mut self, cx: &mut Context<Self>) {
        let summaries: Vec<_> = self
            .projects
            .iter()
            .map(|project| (project.scm.panel.clone(), self.summary_of(project)))
            .collect();
        for (panel, summary) in summaries {
            panel.update(cx, |panel, cx| panel.set_branch(summary, cx));
        }
        cx.notify();
    }

    /// Fetches the committed text of `editor`'s file, then diffs it.
    pub(super) fn load_git_base(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        if self.git_root(cx).is_none() {
            return;
        }
        let id = self.doc_id(editor);
        let editor = editor.clone();
        let task = cx.spawn(async move |this, cx| {
            let committed = cx
                .background_spawn(async move { Committed::of(&path) })
                .await;
            let _ = this.update(cx, |this, cx| match committed {
                Committed::Text(text) => {
                    this.git.bases.insert(id, Some(Arc::from(text)));
                    this.diff_now(&editor, cx);
                }
                Committed::New => {
                    this.git.bases.insert(id, None);
                    this.diff_now(&editor, cx);
                }
                // A file outside every repository, such as one a rename moved there, has nothing
                // to be compared with: it is not "new", and no change is drawn for it.
                Committed::Outside => {
                    this.git.bases.remove(&id);
                    editor.update(cx, |view, cx| {
                        let version = view.editor().buffer().version();
                        view.set_diff(version, Arc::from(""), Vec::new(), cx);
                    });
                }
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

/// What the repository holds of a file to compare it with: its text in `HEAD`, or under its old
/// name when it was renamed.
#[derive(Debug, PartialEq, Eq)]
enum Committed {
    /// No repository holds the file at all.
    Outside,
    /// Its repository has no committed text of it, as for a file new to it.
    New,
    /// The committed text.
    Text(String),
}

impl Committed {
    fn of(path: &Path) -> Self {
        let Some(repo) = path
            .parent()
            .and_then(|dir| Repository::discover(dir).ok().flatten())
        else {
            return Self::Outside;
        };
        repo.base_text(path)
            .ok()
            .flatten()
            .map_or(Self::New, Self::Text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_outside_every_repository_has_no_committed_text_to_compare_with() {
        let dir = tempfile::tempdir().expect("a directory");
        let file = dir.path().join("settings.json");
        std::fs::write(&file, "{}").expect("a file");
        assert_eq!(Committed::of(&file), Committed::Outside);
        assert_eq!(Committed::of(Path::new("/")), Committed::Outside);
    }
}
