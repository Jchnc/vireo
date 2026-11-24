//! The Commits tab in the editor area: opening and closing it, keeping it up to date with the
//! repository, and opening what its files show.

use std::path::Path;

use vireo_git::{Change, FileChange, FileCommit, GraphCommit};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{AppContext as _, Context, Entity, Subscription, Window};
use vireo_ui::toast::Toast;

use super::stash::slash_path;
use super::{TabKey, Workspace};
use crate::actions::ShowCommitGraph;
use crate::commit_graph::{Base, CommitGraph, CommitGraphEvent};
use crate::group::Batch;
use crate::local_history::ago;
use crate::view_state::{CommitPlace, OpenTab};

/// The open Commits tab.
pub(super) struct CommitGraphTab {
    view: Entity<CommitGraph>,
    _events: Subscription,
}

impl Workspace {
    pub(super) fn show_commit_graph(
        &mut self,
        _: &ShowCommitGraph,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_commit_graph(window, cx);
    }

    /// Shows the Commits tab, opening it first when it is not open.
    pub(crate) fn open_commit_graph(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.git_root() else {
            window.push_notification(
                Toast::info("Open a folder in a git repository to see its commits."),
                cx,
            );
            return;
        };
        match &self.commit_graph {
            Some(tab) => tab.view.update(cx, |view, cx| view.set_root(root, cx)),
            None => self.create_commit_graph(root, CommitPlace::default(), window, cx),
        }
        self.show_commit_graph_tab(window, cx);
    }

    /// Shows `id` in the Commits tab, opened when it is not: from a comparison of that commit's
    /// change, which Back returns to.
    pub(super) fn show_commit_in_graph(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_commit_graph(window, cx);
        if let Some(view) = self.commit_graph_view() {
            view.update(cx, |view, cx| view.show_commit(id, cx));
        }
    }

    /// Shows the Commits tab as `place` and `filter` say, opening it when it is not open.
    pub(super) fn show_commits_at(
        &mut self,
        place: &CommitPlace,
        filter: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.git_root() else {
            return;
        };
        if self.commit_graph.is_none() {
            self.create_commit_graph(root, place.clone(), window, cx);
        }
        if let Some(view) = self.commit_graph_view().cloned() {
            view.update(cx, |view, cx| view.go_to(place, filter, window, cx));
        }
        self.show_commit_graph_tab(window, cx);
    }

    /// Opens the Commits tab as it was left, when the window is laid out as it was. Does
    /// nothing outside a repository, and says nothing about it.
    pub(super) fn restore_commit_graph(
        &mut self,
        tab: OpenTab,
        place: CommitPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.git_root().filter(|_| tab != OpenTab::Closed) else {
            return;
        };
        // With no file left to show, the tab is all there is.
        if self.commit_graph.is_none() {
            self.create_commit_graph(root, place, window, cx);
        }
        if tab == OpenTab::Showing || self.items.is_empty() {
            self.show_commit_graph_tab(window, cx);
        }
    }

    fn create_commit_graph(
        &mut self,
        root: std::path::PathBuf,
        place: CommitPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (height, columns) = (self.commit_details_height, self.commit_columns.clone());
        let view = cx.new(|cx| CommitGraph::new(root, place, height, columns, window, cx));
        let events = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &CommitGraphEvent, window, cx| {
                this.commit_graph_event(event, window, cx);
            },
        );
        self.commit_graph = Some(CommitGraphTab {
            view,
            _events: events,
        });
        self.area
            .groups
            .append(self.area.groups.focused(), TabKey::Commits);
    }

    /// Brings the tab forward in its group and gives it the focus.
    pub(super) fn show_commit_graph_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((group, index)) = self.area.groups.locate(&TabKey::Commits) {
            if let Some(group) = self.area.groups.get_mut(group) {
                group.activate(index);
            }
            self.area.groups.focus(group);
        }
        self.reveal_editor_area(cx);
        self.sync_diff(cx);
        self.focus_active(window, cx);
        self.sync_window_title(window, cx);
        self.request_nav_sync(cx);
        cx.notify();
    }

    /// Closes the Commits tab; the tab next to it shows again.
    pub(crate) fn close_commit_graph(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let batch = self.area.closed.begin();
        self.close_commit_graph_in(batch, window, cx);
    }

    /// As [`Self::close_commit_graph`], as part of the closing step `batch`.
    pub(super) fn close_commit_graph_in(
        &mut self,
        batch: Batch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.commit_graph.take().is_none() {
            return;
        }
        self.remember_closed(batch, TabKey::Commits, cx);
        self.remove_tab(TabKey::Commits);
        self.groups_changed(window, cx);
    }

    /// Whether the Commits tab is the one showing in the focused group.
    pub(crate) fn commit_graph_active(&self) -> bool {
        self.area.groups.focused_group().active_tab() == Some(&TabKey::Commits)
    }

    /// The Commits view, while its tab is open.
    pub(super) fn commit_graph_view(&self) -> Option<&Entity<CommitGraph>> {
        self.commit_graph.as_ref().map(|tab| &tab.view)
    }

    /// The Commits view, while its tab is the one showing in the focused group.
    pub(super) fn active_commit_graph(&self) -> Option<&Entity<CommitGraph>> {
        self.commit_graph_active()
            .then(|| self.commit_graph_view())?
    }

    /// Brings the tab up to date after the repository changed: the history is read again when
    /// its branches or tags moved.
    pub(super) fn refresh_commit_graph(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.git_root() else {
            return;
        };
        if let Some(tab) = &self.commit_graph {
            tab.view.update(cx, |view, cx| {
                view.set_root(root, cx);
                view.check_for_changes(cx);
            });
        }
    }

    fn commit_graph_event(
        &mut self,
        event: &CommitGraphEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            CommitGraphEvent::OpenFile {
                commit,
                change,
                workdir,
                base,
            } => self.open_graph_file(commit, change, workdir, *base, window, cx),
            CommitGraphEvent::Do(operation) => {
                self.run_commit_operation(operation.clone(), window, cx);
            }
            CommitGraphEvent::Resized(height) => {
                self.commit_details_height = *height;
                cx.notify();
            }
            CommitGraphEvent::ColumnsChanged(columns) => {
                self.commit_columns = columns.clone();
                cx.notify();
            }
        }
    }

    /// Opens what a commit changed in a file, or what has changed in it since.
    fn open_graph_file(
        &mut self,
        commit: &GraphCommit,
        change: &Change,
        workdir: &Path,
        base: Base,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let revision = graph_file_commit(commit, change, workdir, now_seconds());
        match base {
            Base::Parent => self.open_commit_diff(&change.path, &revision, window, cx),
            Base::WorkingTree => self.open_compare_diff(&change.path, &revision, window, cx),
        }
    }
}

/// The comparison the diff view makes for one file of a commit: its text in the commit against
/// its text in the commit's first parent, or, when the commit is compared with the working
/// tree, against the file as it is on disk. A renamed file is read under its old name on the
/// older side.
fn graph_file_commit(commit: &GraphCommit, change: &Change, root: &Path, now: u64) -> FileCommit {
    let path = slash_path(&change.path, root);
    let previous_path = match &change.kind {
        FileChange::Renamed { from } => slash_path(from, root),
        _ => path.clone(),
    };
    FileCommit {
        id: commit.id.clone(),
        short_id: commit.short_id.clone(),
        author: commit.author.clone(),
        date: ago(now, u64::try_from(commit.time).unwrap_or(0)),
        subject: commit.subject.clone(),
        path,
        previous_path,
    }
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn commit() -> GraphCommit {
        GraphCommit {
            id: "abc123def456".into(),
            short_id: "abc123d".into(),
            parents: vec!["000".into()],
            author: "Ada Lovelace".into(),
            time: 1_700_000_000,
            subject: "Tidy the greeting".into(),
            refs: Vec::new(),
        }
    }

    fn change(path: &str, kind: FileChange) -> Change {
        Change {
            path: PathBuf::from("/repo").join(path),
            kind,
        }
    }

    #[test]
    fn a_file_is_compared_under_its_path_in_the_repository() {
        let file = graph_file_commit(
            &commit(),
            &change("src/a.rs", FileChange::Modified),
            Path::new("/repo"),
            1_700_000_000 + 3 * 86_400,
        );
        assert_eq!(file.id, "abc123def456");
        assert_eq!(file.short_id, "abc123d");
        assert_eq!(file.author, "Ada Lovelace");
        assert_eq!(file.subject, "Tidy the greeting");
        assert_eq!(file.date, "3 days ago");
        assert_eq!(
            (file.path.as_str(), file.previous_path.as_str()),
            ("src/a.rs", "src/a.rs")
        );
    }

    #[test]
    fn a_renamed_file_keeps_its_old_name_for_the_older_side() {
        let kind = FileChange::Renamed {
            from: PathBuf::from("/repo").join("old/name.rs"),
        };
        let file = graph_file_commit(
            &commit(),
            &change("new.rs", kind),
            Path::new("/repo"),
            1_700_000_000,
        );
        assert_eq!(file.path, "new.rs");
        assert_eq!(file.previous_path, "old/name.rs");
    }
}
