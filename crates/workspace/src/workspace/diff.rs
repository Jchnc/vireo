//! Showing a file's changes side by side in place of its editor.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use vireo_editor_core::Point;
use vireo_editor_view::EditorView;
use vireo_git::FileCommit;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, AppContext as _, Context, Entity, Focusable as _, SharedString, Window};
use vireo_ui::toast::Toast;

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

    /// Opens `path` in the editor, which the comparison replaces. A file that was not open
    /// before is shown in a tab that goes with the comparison.
    fn open_for_diff(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<EditorView>> {
        let was_open = self.open_editor(path, cx).is_some();
        self.open_path(path.to_path_buf(), window, cx);
        let editor = self
            .active_editor()
            .cloned()
            .filter(|editor| editor.read(cx).path() == Some(path))?;
        self.retire_diff_tab(&editor, window, cx);
        if !was_open {
            self.diff_tab = Some(editor.clone());
        }
        Some(editor)
    }

    /// Closes the tab that was opened for an earlier comparison, unless it is `shown` again.
    fn retire_diff_tab(
        &mut self,
        shown: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(old) = self.diff_tab.take_if(|tab| tab != shown) {
            self.remove_item(&old, window, cx);
        }
    }

    /// Lets the tab opened for a comparison stay when the comparison goes: the user edited the
    /// file in it.
    pub(super) fn keep_diff_tab_if_shown(&mut self, editor: &Entity<EditorView>) {
        self.diff_tab.take_if(|tab| tab == editor);
    }

    /// Lets the tab opened for a comparison stay, when it is the one of the file at `path`.
    pub(super) fn keep_diff_tab_of(&mut self, path: &Path, cx: &App) {
        self.diff_tab
            .take_if(|tab| tab.read(cx).path() == Some(path));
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

    /// Opens the comparison of the two sides of a merge conflict, each as its label and its text.
    pub(super) fn show_conflict_sides(
        &mut self,
        editor: &Entity<EditorView>,
        current: (String, String),
        incoming: (String, String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let side = |(label, text): (String, String)| LocalCopy {
            label: label.into(),
            text: Arc::from(text),
        };
        self.show_sides_diff(editor, (side(current), side(incoming)), window, cx);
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

    /// Opens the comparison of the file `base` with the file `with`, side by side in place of
    /// the editor of `with`, which stays the live right side. Open files are compared as they
    /// are in the editor, saved or not; others are read from disk.
    pub(super) fn compare_files(
        &mut self,
        base: PathBuf,
        with: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if base == with {
            window.push_notification(
                Toast::info("Pick a second file to compare it with.")
                    .title("That is the same file"),
                cx,
            );
            return;
        }
        let open = self
            .open_editor(&base, cx)
            .map(|editor| editor.read(cx).editor().buffer().rope().to_string());
        if let Some(text) = open {
            self.show_file_comparison(&base, text, with, window, cx);
            return;
        }
        let fs = self.remote_fs(&base).unwrap_or_else(vireo_fs::local);
        let read = cx.background_spawn({
            let base = base.clone();
            async move { fs.read(&base).await }
        });
        cx.spawn_in(window, async move |this, cx| {
            let text = read
                .await
                .map_err(|err| err.to_string())
                .and_then(|bytes| String::from_utf8(bytes).map_err(|_| "It is not text.".into()));
            let _ = this.update_in(cx, |this, window, cx| match text {
                Ok(text) => this.show_file_comparison(&base, text, with, window, cx),
                Err(message) => window.push_notification(
                    Toast::error(message).title("The file could not be compared"),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Shows `text`, the text of the file `base`, against the file `with`.
    fn show_file_comparison(
        &mut self,
        base: &Path,
        text: String,
        with: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.open_for_diff(&with, window, cx) else {
            // A large or remote file opens once it has been read.
            window.push_notification(
                Toast::info("Compare again once the file has opened.")
                    .title("The file is still opening"),
                cx,
            );
            return;
        };
        let root = self.project.as_ref().map(|project| project.root.clone());
        let (left, right) = compare_labels(base, &with, root.as_deref());
        let sides = (DiffBase::File, DiffTarget::WorkingTree);
        let view = self.new_diff(&editor, with, sides, None, window, cx);
        let copy = LocalCopy {
            label: left,
            text: text.into(),
        };
        view.update(cx, |view, cx| view.show_file(copy, right, cx));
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
        self.retire_diff_tab(editor, window, cx);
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
        let source = view.read(cx).source().clone();
        if line.is_some() {
            // Going on in the file makes the tab the user's own.
            self.keep_diff_tab_if_shown(&source);
        }
        if let Some(line) = line {
            source.update(cx, |view, cx| {
                let offset = view.editor().buffer().point_to_offset(Point {
                    row: line as usize,
                    column: 0,
                });
                view.select_range(offset..offset, window, cx);
            });
        }
        // The file was opened for the comparison only, and nothing was done in it.
        if let Some(tab) = self.diff_tab.take_if(|tab| *tab == source) {
            self.remove_item(&tab, window, cx);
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

    /// Drops the comparison once its tab shows in no group, and closes the tab when it was
    /// opened for the comparison alone.
    pub(super) fn sync_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        if showing {
            return;
        }
        self.diff = None;
        // A tab that is closing is gone from the groups already.
        if let Some(tab) = self.diff_tab.take_if(|tab| {
            self.area
                .groups
                .locate(&TabKey::Editor(tab.entity_id()))
                .is_some()
        }) {
            self.remove_item(&tab, window, cx);
        }
        self.diff_tab = None;
    }

    /// Reads the compared texts again after the repository changed.
    pub(super) fn reload_diff(&mut self, cx: &mut Context<Self>) {
        if let Some((view, _)) = &self.diff {
            view.update(cx, DiffView::reload);
        }
    }
}

/// How the two sides of a comparison of files are named: by their file names,
/// or by their paths when the names are alike. Paths are shown from the
/// project's `root` when inside it.
fn compare_labels(base: &Path, with: &Path, root: Option<&Path>) -> (SharedString, SharedString) {
    let name = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    };
    let label = |path: &Path| -> SharedString {
        let shown = root
            .and_then(|root| path.strip_prefix(root).ok())
            .unwrap_or(path);
        shown.display().to_string().replace('\\', "/").into()
    };
    if name(base) == name(with) {
        (label(base), label(with))
    } else {
        let name = |path: &Path| SharedString::from(name(path).unwrap_or_default());
        (name(base), name(with))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_with_different_names_are_named_by_them() {
        let root = Path::new("proj");
        let (left, right) = compare_labels(
            &root.join("src").join("a.rs"),
            &root.join("docs").join("b.md"),
            Some(root),
        );
        assert_eq!((left.as_ref(), right.as_ref()), ("a.rs", "b.md"));
    }

    #[test]
    fn files_with_one_name_are_told_apart_by_their_paths() {
        let root = Path::new("proj");
        let (left, right) = compare_labels(
            &root.join("src").join("mod.rs"),
            &root.join("ui").join("mod.rs"),
            Some(root),
        );
        assert_eq!((left.as_ref(), right.as_ref()), ("src/mod.rs", "ui/mod.rs"));
    }

    #[test]
    fn files_outside_the_project_keep_their_whole_path() {
        let (left, right) = compare_labels(
            Path::new("proj/mod.rs"),
            Path::new("elsewhere/mod.rs"),
            Some(Path::new("proj")),
        );
        assert_eq!(
            (left.as_ref(), right.as_ref()),
            ("mod.rs", "elsewhere/mod.rs")
        );
    }
}
