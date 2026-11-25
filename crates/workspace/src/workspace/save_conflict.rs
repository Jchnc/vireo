//! What saving does with a file another program changed since it was opened.
//!
//! A file that is not edited follows the disk by itself. One that has unsaved
//! edits cannot, and saving it would silently replace what the other program
//! wrote: a checkout, a `git stash pop` with conflicts, another editor. The
//! person is told instead, in a toast that does not block anything, and picks
//! what happens to the two versions.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use vireo_editor_view::EditorView;
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, AppContext as _, Context, Entity, Window};
use vireo_ui::toast::Toast;

use super::{Then, Workspace, file_name, is_dirty};
use crate::diff_view::LocalCopy;
use crate::local_history::Reason;

/// Names the toast, so that a second file in conflict replaces it rather than
/// stacking: the answer to the one before is lost with it.
struct SaveConflict;

/// What a button of the toast does, given the editor in conflict and what was to
/// follow the save.
type Way =
    fn(&mut Workspace, &Entity<EditorView>, Option<Then>, &mut Window, &mut Context<Workspace>);

impl Workspace {
    /// Tells that the file of `editor` changed on disk, and lets the person
    /// choose between replacing it with the text of the editor, looking at both,
    /// and taking the file as it is now. `then` goes on only after the first.
    pub(super) fn ask_about_conflict(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        self.activate_editor(editor, window, cx);
        let name = file_name(editor.read(cx).path());
        let workspace = cx.entity().downgrade();
        let then = Rc::new(RefCell::new(Some(then)));
        let choose = |way: Way| {
            let (workspace, editor, then) = (workspace.clone(), editor.clone(), then.clone());
            move |window: &mut Window, cx: &mut App| {
                let then = then.borrow_mut().take();
                let _ = workspace.update(cx, |this, cx| way(this, &editor, then, window, cx));
            }
        };
        window.push_notification(
            Toast::warning(format!(
                "{name} was changed by another program after you opened it. Saving now would replace those changes."
            ))
            .title("Changed on disk")
            .action("Overwrite", ButtonKind::Danger, choose(Self::overwrite_changes))
            .action("Compare", ButtonKind::Secondary, choose(Self::compare_with_disk))
            .action("Revert to Disk", ButtonKind::Ghost, choose(Self::revert_to_disk))
            .replacing::<SaveConflict>(),
            cx,
        );
    }

    /// Writes the text of `editor` over the file the other program changed,
    /// after keeping that file in the local history, and goes on with `then`.
    fn overwrite_changes(
        &mut self,
        editor: &Entity<EditorView>,
        then: Option<Then>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The tab may have been closed while the toast was open.
        if self.group_of(editor).is_none() {
            return;
        }
        self.save_local(
            editor,
            window,
            cx,
            then.unwrap_or_else(|| Box::new(|_, _, _| {})),
        );
    }

    /// Shows the file as it is on disk against the text of `editor`.
    #[expect(clippy::unused_self, reason = "the answers share one signature")]
    fn compare_with_disk(
        &mut self,
        editor: &Entity<EditorView>,
        _: Option<Then>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let read = cx.background_spawn(async move { std::fs::read_to_string(path) });
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let text = read.await;
            let _ = this.update_in(cx, |this, window, cx| match text {
                Ok(text) if this.group_of(&editor).is_some() => {
                    let copy = LocalCopy {
                        label: "On disk".into(),
                        text: text.replace("\r\n", "\n").into(),
                    };
                    this.show_copy_diff(&editor, copy, window, cx);
                }
                Ok(_) => {}
                Err(err) => window.push_notification(
                    Toast::error(err.to_string()).title("The file could not be read"),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Takes the file as it is on disk in place of the text of `editor`, which
    /// is kept in the local history.
    fn revert_to_disk(
        &mut self,
        editor: &Entity<EditorView>,
        _: Option<Then>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.group_of(editor).is_none() {
            return;
        }
        let kept = self.take_text(editor, cx).is_some();
        if !self.reload_from_disk(editor, window, cx) {
            return;
        }
        // The same text on disk leaves the edits in the history as they were.
        if is_dirty(editor, cx) {
            editor.update(cx, EditorView::mark_saved);
        }
        let name = file_name(editor.read(cx).path());
        let message = if kept {
            format!("{name} is as it is on disk. Your edits are in its local history.")
        } else {
            format!("{name} is as it is on disk.")
        };
        window.push_notification(Toast::info(message), cx);
    }

    /// Reads the file of `editor` again and shows it, keeping the text it
    /// replaces in the local history. Returns whether it could be read.
    pub(super) fn reload_from_disk(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // The text about to be replaced is kept, if the reload changes it.
        let taken = self.take_text(editor, cx);
        // The edits that replace the text do not say where the lines went.
        let marked = self.bookmarks_of_file(editor, cx);
        match editor.update(cx, |view, cx| view.reload(window, cx)) {
            Ok(changed) => {
                if let Some(taken) = taken.filter(|_| changed) {
                    taken.keep(Reason::Reloaded);
                }
                if changed {
                    self.restore_bookmarks_after_reload(editor, marked, cx);
                }
                true
            }
            Err(err) => {
                tracing::debug!(path = ?editor.read(cx).path(), "reload failed: {err}");
                false
            }
        }
    }

    /// Reads again the files that changed while the window was not looked at
    /// and that have no edits to lose, such as those of a folder that is not
    /// open and so is not watched.
    pub(super) fn reload_changed_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stale: Vec<_> = self
            .hosts()
            .filter(|editor| !is_dirty(editor, cx))
            .filter(|editor| {
                editor
                    .read(cx)
                    .path()
                    .is_some_and(|path| self.remote_fs(path).is_none())
            })
            .cloned()
            .collect();
        for editor in stale {
            if editor.update(cx, |view, _| view.changed_on_disk()) {
                self.reload_from_disk(&editor, window, cx);
            }
        }
    }
}
