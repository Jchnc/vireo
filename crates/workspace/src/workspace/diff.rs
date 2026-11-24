//! Showing a file's changes side by side in place of its editor.

use std::path::{Path, PathBuf};

use vireo_editor_core::Point;
use vireo_editor_view::EditorView;
use vireo_git::FileCommit;
use vireo_ui::gpui::{App, AppContext as _, Context, Entity, Focusable as _, Window};

use super::{TabKey, Workspace};
use crate::actions::OpenChanges;
use crate::diff_view::{DiffBase, DiffEvent, DiffTarget, DiffView, LocalCopy};
use crate::nav_history::DiffSpot;

impl Workspace {
    /// Compares the active file with the last commit, or closes the
    /// comparison when it is showing.
    pub(super) fn open_changes(
        &mut self,
        _: &OpenChanges,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_diff(cx).is_some() {
            self.close_diff(None, window, cx);
            return;
        }
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        if self.has_git_base(&editor) {
            self.show_diff(
                &editor,
                (DiffBase::Head, DiffTarget::WorkingTree),
                None,
                window,
                cx,
            );
        }
    }

    /// Opens a file from the source control panel as a comparison: staged
    /// changes against the last commit, others against what is staged.
    pub(super) fn open_scm_diff(
        &mut self,
        path: &Path,
        staged: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.open_for_diff(path, window, cx) else {
            return;
        };
        let sides = if staged {
            (DiffBase::Head, DiffTarget::Index)
        } else {
            (DiffBase::Index, DiffTarget::WorkingTree)
        };
        self.show_diff(&editor, sides, None, window, cx);
    }

    /// Opens a file as the comparison of what `commit` changed in it.
    pub(super) fn open_commit_diff(
        &mut self,
        path: &Path,
        commit: &FileCommit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.open_for_diff(path, window, cx) else {
            return;
        };
        let sides = (DiffBase::Parent, DiffTarget::Commit);
        self.show_diff(&editor, sides, Some(commit.clone()), window, cx);
    }

    /// Opens a file as the comparison of what it has changed since `commit`.
    pub(super) fn open_compare_diff(
        &mut self,
        path: &Path,
        commit: &FileCommit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.open_for_diff(path, window, cx) else {
            return;
        };
        let sides = (DiffBase::Commit, DiffTarget::WorkingTree);
        self.show_diff(&editor, sides, Some(commit.clone()), window, cx);
    }

    /// Opens a file as the comparison of what it has changed since the last commit.
    pub(super) fn open_head_diff(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.open_for_diff(path, window, cx) else {
            return;
        };
        let sides = (DiffBase::Head, DiffTarget::WorkingTree);
        self.show_diff(&editor, sides, None, window, cx);
    }

    /// Shows a comparison that was open before, as Forward and Back do.
    pub(super) fn open_diff_spot(
        &mut self,
        spot: &DiffSpot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.open_for_diff(&spot.path, window, cx) {
            self.show_diff(&editor, spot.sides, spot.revision.clone(), window, cx);
        }
    }

    /// Opens `path` in the editor, which the comparison replaces.
    fn open_for_diff(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<EditorView>> {
        self.open_path(path.to_path_buf(), window, cx);
        self.active_editor()
            .cloned()
            .filter(|editor| editor.read(cx).path() == Some(path))
    }

    fn show_diff(
        &mut self,
        editor: &Entity<EditorView>,
        sides: (DiffBase, DiffTarget),
        revision: Option<FileCommit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let reuse = self
            .diff
            .as_ref()
            .map(|(view, _)| view.clone())
            .filter(|view| {
                let view = view.read(cx);
                view.source() == editor
                    && view.sides() == sides
                    && view.revision() == revision.as_ref()
            });
        let view =
            reuse.unwrap_or_else(|| self.new_diff(editor, path, sides, revision, window, cx));
        window.focus(&view.focus_handle(cx), cx);
        self.request_nav_sync(cx);
        cx.notify();
    }

    /// Opens the comparison of `copy`, kept in the local history, with the text of `editor`.
    pub(super) fn show_copy_diff(
        &mut self,
        editor: &Entity<EditorView>,
        copy: LocalCopy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let sides = (DiffBase::Copy, DiffTarget::WorkingTree);
        let view = self.new_diff(editor, path, sides, None, window, cx);
        view.update(cx, |view, cx| view.show_copy(copy, cx));
        window.focus(&view.focus_handle(cx), cx);
        cx.notify();
    }

    /// Opens the comparison of two texts given whole, as the two sides of a merge conflict, over
    /// the text of `editor`.
    pub(super) fn show_sides_diff(
        &mut self,
        editor: &Entity<EditorView>,
        (base, target): (LocalCopy, LocalCopy),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let sides = (DiffBase::Copy, DiffTarget::Text);
        let view = self.new_diff(editor, path, sides, None, window, cx);
        view.update(cx, |view, cx| view.show_sides(base, target, cx));
        window.focus(&view.focus_handle(cx), cx);
        cx.notify();
    }

    /// Makes a comparison, which replaces the one open.
    fn new_diff(
        &mut self,
        editor: &Entity<EditorView>,
        path: PathBuf,
        sides: (DiffBase, DiffTarget),
        revision: Option<FileCommit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<DiffView> {
        let share = self.diff_share;
        let view =
            cx.new(|cx| DiffView::new(editor.clone(), path, sides, revision, share, window, cx));
        let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            DiffEvent::OpenAt(line) => this.close_diff(*line, window, cx),
            DiffEvent::ShowCommit(id) => this.show_commit_in_graph(id, window, cx),
            DiffEvent::Restore => this.restore_compared_copy(window, cx),
            DiffEvent::Resized(share) => {
                this.diff_share = *share;
                cx.notify();
            }
        });
        self.diff = Some((view.clone(), events));
        self.request_nav_sync(cx);
        view
    }

    /// Back to the editor, on `line` when given.
    pub(super) fn close_diff(
        &mut self,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((view, _)) = self.diff.take() else {
            return;
        };
        if let Some(line) = line {
            view.read(cx).source().clone().update(cx, |view, cx| {
                let offset = view.editor().buffer().point_to_offset(Point {
                    row: line as usize,
                    column: 0,
                });
                view.select_range(offset..offset, window, cx);
            });
        }
        self.focus_active(window, cx);
        self.request_nav_sync(cx);
        cx.notify();
    }

    /// The comparison showing, when it belongs to the focused group's
    /// active tab.
    pub(super) fn active_diff(&self, cx: &App) -> Option<&Entity<DiffView>> {
        self.diff_of(self.active_editor()?, cx)
    }

    /// The comparison of `editor`, when one is open.
    pub(crate) fn diff_of(
        &self,
        editor: &Entity<EditorView>,
        cx: &App,
    ) -> Option<&Entity<DiffView>> {
        self.diff
            .as_ref()
            .map(|(view, _)| view)
            .filter(|view| view.read(cx).source() == editor)
    }

    /// Drops the comparison once its tab shows in no group.
    pub(super) fn sync_diff(&mut self, cx: &App) {
        let Some((view, _)) = &self.diff else {
            return;
        };
        let key = TabKey::Editor(view.read(cx).source().entity_id());
        let showing = self
            .area
            .groups
            .groups()
            .iter()
            .any(|group| group.active_tab() == Some(&key));
        if !showing {
            self.diff = None;
        }
    }

    /// Reads the compared texts again after the repository changed.
    pub(super) fn reload_diff(&mut self, cx: &mut Context<Self>) {
        if let Some((view, _)) = &self.diff {
            view.update(cx, DiffView::reload);
        }
    }
}
