//! Showing a file's changes side by side in place of its editor.

use std::path::Path;

use vireo_editor_core::Point;
use vireo_editor_view::EditorView;
use vireo_ui::gpui::{App, AppContext as _, Context, Entity, Focusable as _, Window};

use super::Workspace;
use crate::actions::OpenChanges;
use crate::diff_view::{DiffBase, DiffEvent, DiffTarget, DiffView};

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
            self.show_diff(&editor, DiffBase::Head, DiffTarget::WorkingTree, window, cx);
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
        self.open_path(path.to_path_buf(), window, cx);
        let Some(editor) = self
            .active_editor()
            .cloned()
            .filter(|editor| editor.read(cx).path() == Some(path))
        else {
            return;
        };
        let (base, target) = if staged {
            (DiffBase::Head, DiffTarget::Index)
        } else {
            (DiffBase::Index, DiffTarget::WorkingTree)
        };
        self.show_diff(&editor, base, target, window, cx);
    }

    fn show_diff(
        &mut self,
        editor: &Entity<EditorView>,
        base: DiffBase,
        target: DiffTarget,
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
                view.source() == editor && view.sides() == (base, target)
            });
        let view = reuse.unwrap_or_else(|| {
            let view = cx.new(|cx| DiffView::new(editor.clone(), path, base, target, window, cx));
            let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| {
                let DiffEvent::OpenAt(line) = event;
                this.close_diff(*line, window, cx);
            });
            self.diff = Some((view.clone(), events));
            view
        });
        window.focus(&view.focus_handle(cx), cx);
        cx.notify();
    }

    /// Back to the editor, on `line` when given.
    fn close_diff(&mut self, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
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
        cx.notify();
    }

    /// The comparison showing, when it belongs to the active tab.
    pub(super) fn active_diff(&self, cx: &App) -> Option<&Entity<DiffView>> {
        let editor = self.active_editor()?;
        self.diff
            .as_ref()
            .map(|(view, _)| view)
            .filter(|view| view.read(cx).source() == editor)
    }

    /// Whether the active tab shows its changes.
    pub(crate) fn diff_open(&self, cx: &App) -> bool {
        self.active_diff(cx).is_some()
    }

    /// Drops the comparison once its tab is no longer the active one.
    pub(super) fn sync_diff(&mut self, cx: &App) {
        if self.diff.is_some() && self.active_diff(cx).is_none() {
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
