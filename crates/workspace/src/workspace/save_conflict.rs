//! What saving does with a file another program changed since it was opened.
//!
//! A file that is not edited follows the disk by itself. One that has unsaved
//! edits cannot, and saving it would silently replace what the other program
//! wrote: a checkout, a `git stash pop` with conflicts, another editor. The
//! person is told instead, in a toast that does not block anything, and picks
//! what happens to the two versions.
//!
//! The same goes for a file on another machine, which is looked at through its
//! file system, and for one opened to be created that someone else created
//! meanwhile. Saving by itself, which happens while the person types, never
//! asks anything: it leaves the file as it is and says so once.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use vireo_editor_core::DiskLook;
use vireo_editor_view::EditorView;
use vireo_fs::Fs;
use vireo_ui::confirm::alert;
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, AppContext as _, Context, Entity, Window};
use vireo_ui::toast::Toast;

use super::{Reloaded, Then, Workspace, disk_facts, file_name, is_dirty};
use crate::diff_view::LocalCopy;
use crate::local_history::Reason;

/// Names the toast, so that a second file in conflict replaces it rather than
/// stacking: the answer to the one before is lost with it.
struct SaveConflict;

/// How far a save may interrupt the person with questions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Saving {
    /// They asked for it: a file that changed on disk is asked about.
    Asked,
    /// It happens while they type or look elsewhere: a file that changed on
    /// disk is left alone, and they are told once.
    Auto,
}

/// What a button of the toast does, given the editor in conflict and what was to
/// follow the save.
type Way =
    fn(&mut Workspace, &Entity<EditorView>, Option<Then>, &mut Window, &mut Context<Workspace>);

/// What follows looking at the disk: told whether another program changed
/// the file.
type Looked = Box<dyn FnOnce(&mut Workspace, bool, &mut Window, &mut Context<Workspace>)>;

/// What follows looking at the disk for several files: told those of them that
/// another program changed.
type Found =
    Box<dyn FnOnce(&mut Workspace, Vec<Entity<EditorView>>, &mut Window, &mut Context<Workspace>)>;

/// The files a Save All writes, and those among them that other programs
/// changed.
struct Batch {
    editors: Vec<Entity<EditorView>>,
    conflicts: Vec<Entity<EditorView>>,
}

/// What a button of the toast does with a [`Batch`].
type BatchWay = fn(&mut Workspace, &Batch, &mut Window, &mut Context<Workspace>);

/// Files at once in conflict that the toast names; the others are counted.
const NAMED_AT_MOST: usize = 3;

impl Workspace {
    /// Saves `editor` unless another program changed its file since it was
    /// opened. Then it is as `saving` says: the person chooses between the two
    /// versions, or, for a file they have not edited, the file is read again
    /// and the save goes on with what is there.
    pub(super) fn save_unless_changed(
        &mut self,
        editor: &Entity<EditorView>,
        saving: Saving,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let target = editor.clone();
        self.look_at_disk(
            editor,
            window,
            cx,
            Box::new(move |this, changed, window, cx| {
                if !changed {
                    this.told.conflicts.remove(&this.doc_id(&target));
                    this.write_file(&target, saving, window, cx, then);
                } else if !is_dirty(&target, cx) {
                    // Nothing here to lose: the file is what there is to save.
                    let again = target.clone();
                    let done: Reloaded = Box::new(move |this, _, window, cx| {
                        this.write_file(&target, saving, window, cx, then);
                    });
                    this.reload_now(&again, window, cx, done);
                } else if saving == Saving::Asked {
                    this.ask_about_conflict(&target, window, cx, then);
                } else {
                    this.tell_save_skipped(&target, window, cx);
                }
            }),
        );
    }

    /// Looks at the file of `editor` on its disk, which may be on another
    /// machine, and goes on with `looked`, told whether another program
    /// changed it since the editor read or wrote it.
    pub(super) fn look_at_disk(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        looked: Looked,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            looked(self, false, window, cx);
            return;
        };
        let Some(fs) = self.remote_fs(&path) else {
            let changed = editor.update(cx, |view, _| view.changed_on_disk());
            looked(self, changed, window, cx);
            return;
        };
        let looking = fs.metadata(&path);
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let facts = looking.await.ok().map(|metadata| disk_facts(&metadata));
            // Only a file that looks different is read.
            let doubtful =
                editor.read_with(cx, |view, _| view.disk_look(facts) == DiskLook::Doubtful);
            let bytes = match facts {
                Some(_) if doubtful => fs.read(&path).await.ok(),
                _ => None,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let changed = match (facts, bytes) {
                    (Some(facts), Some(bytes))
                        if editor.read(cx).path() == Some(path.as_path()) =>
                    {
                        editor.update(cx, |view, _| view.disk_judge(facts, &bytes))
                    }
                    _ => false,
                };
                looked(this, changed, window, cx);
            });
        })
        .detach();
    }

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
        // They are asked, so they need not be told again later.
        self.told.conflicts.remove(&self.doc_id(editor));
        let name = file_name(editor.read(cx).path());
        let toast = Toast::warning(format!(
            "{name} was changed by another program after you opened it. Saving now would replace those changes."
        ))
        .title("Changed on disk");
        Self::show_conflict(toast, editor, Some(then), window, cx);
    }

    /// Tells, once, that auto save left the file of `editor` alone because
    /// another program changed it, and offers what a save would have asked.
    fn tell_save_skipped(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.told.conflicts.insert(self.doc_id(editor)) {
            return;
        }
        let name = file_name(editor.read(cx).path());
        let toast = Toast::info(format!(
            "{name} was changed by another program, so it was not saved. Saving it yourself asks what to do."
        ))
        .title("Auto save paused");
        Self::show_conflict(toast, editor, None, window, cx);
    }

    /// Shows `toast` with the three answers to a conflict of `editor`.
    fn show_conflict(
        toast: Toast,
        editor: &Entity<EditorView>,
        then: Option<Then>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = cx.entity().downgrade();
        let then = Rc::new(RefCell::new(then));
        let choose = |way: Way| {
            let (workspace, editor, then) = (workspace.clone(), editor.clone(), then.clone());
            move |window: &mut Window, cx: &mut App| {
                let then = then.borrow_mut().take();
                let _ = workspace.update(cx, |this, cx| way(this, &editor, then, window, cx));
            }
        };
        window.push_notification(
            toast
                .action(
                    "Overwrite",
                    ButtonKind::Danger,
                    choose(Self::overwrite_changes),
                )
                .action(
                    "Compare",
                    ButtonKind::Secondary,
                    choose(Self::compare_with_disk),
                )
                .action(
                    "Revert to Disk",
                    ButtonKind::Ghost,
                    choose(Self::revert_to_disk),
                )
                .replacing::<SaveConflict>(),
            cx,
        );
    }

    /// Saves every editor of `editors`, which all have unsaved edits, asking
    /// once about the files that other programs changed instead of once for
    /// each, so that a checkout that touched many files is one question.
    pub(super) fn save_all_asking_once(
        &mut self,
        editors: Vec<Entity<EditorView>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find_conflicts(
            editors.clone(),
            Vec::new(),
            window,
            cx,
            Box::new(move |this, conflicts, window, cx| {
                if conflicts.is_empty() {
                    this.save_all_then(editors, window, cx, Box::new(|_, _, _| {}));
                } else {
                    Self::ask_about_conflicts(Batch { editors, conflicts }, window, cx);
                }
            }),
        );
    }

    /// Looks at the files of `pending` in turn, and goes on with `done`, given
    /// those among them, added to `found`, that another program changed.
    fn find_conflicts(
        &mut self,
        mut pending: Vec<Entity<EditorView>>,
        mut found: Vec<Entity<EditorView>>,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: Found,
    ) {
        if pending.is_empty() {
            done(self, found, window, cx);
            return;
        }
        let editor = pending.remove(0);
        let target = editor.clone();
        self.look_at_disk(
            &editor,
            window,
            cx,
            Box::new(move |this, changed, window, cx| {
                if changed {
                    found.push(target);
                }
                this.find_conflicts(pending, found, window, cx, done);
            }),
        );
    }

    /// Tells that other programs changed the files of `batch`, which are saved
    /// together, and lets the person choose for all of them.
    fn ask_about_conflicts(batch: Batch, window: &mut Window, cx: &mut Context<Self>) {
        let names = conflict_names(batch.conflicts.iter().map(|editor| editor.read(cx).path()));
        let workspace = cx.entity().downgrade();
        let batch = Rc::new(batch);
        let choose = |way: BatchWay| {
            let (workspace, batch) = (workspace.clone(), batch.clone());
            move |window: &mut Window, cx: &mut App| {
                let _ = workspace.update(cx, |this, cx| way(this, &batch, window, cx));
            }
        };
        window.push_notification(
            Toast::warning(format!(
                "{names} were changed by another program after you opened them. Saving them now would replace those changes."
            ))
            .title("Changed on disk")
            .action("Overwrite All", ButtonKind::Danger, choose(Self::overwrite_all))
            .action("Skip Those", ButtonKind::Secondary, choose(Self::save_the_others))
            .action("One by One", ButtonKind::Ghost, choose(Self::save_one_by_one))
            .replacing::<SaveConflict>(),
            cx,
        );
    }

    /// Writes all the files of `batch`, the changed ones too.
    fn overwrite_all(&mut self, batch: &Batch, window: &mut Window, cx: &mut Context<Self>) {
        for editor in &batch.conflicts {
            self.overwrite_changes(editor, None, window, cx);
        }
        self.save_the_others(batch, window, cx);
    }

    /// Writes the files of `batch` that no other program changed, and leaves
    /// the others unsaved, to be saved one at a time.
    fn save_the_others(&mut self, batch: &Batch, window: &mut Window, cx: &mut Context<Self>) {
        let rest = batch
            .editors
            .iter()
            .filter(|editor| !batch.conflicts.contains(editor))
            .cloned()
            .collect();
        self.save_all_then(rest, window, cx, Box::new(|_, _, _| {}));
    }

    /// Saves each file of `batch` in turn, asking about the changed ones as
    /// they come.
    fn save_one_by_one(&mut self, batch: &Batch, window: &mut Window, cx: &mut Context<Self>) {
        self.save_all_then(batch.editors.clone(), window, cx, Box::new(|_, _, _| {}));
    }

    /// Writes the file of `editor`, on this machine or the one it is on,
    /// replacing what is there.
    pub(super) fn write_file(
        &mut self,
        editor: &Entity<EditorView>,
        saving: Saving,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let remote = editor
            .read(cx)
            .path()
            .and_then(|path| Some((self.remote_fs(path)?, path.to_path_buf())));
        match remote {
            Some((fs, path)) => self.save_remote(editor, (&fs, path), saving, window, cx, then),
            None => self.save_local(editor, saving, window, cx, then),
        }
    }

    /// Writes the file of `editor` over the network, after keeping what the
    /// host has of it, and notes what the host then says of it.
    fn save_remote(
        &mut self,
        editor: &Entity<EditorView>,
        (fs, path): (&Arc<dyn Fs>, PathBuf),
        saving: Saving,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        // Marked saved as the write starts, so edits made while it is in
        // flight read as unsaved; a failed write takes the mark back.
        let bytes = editor.read(cx).editor().encode();
        editor.update(cx, EditorView::mark_saved);
        let history = self.history_limits(&path);
        let (editor, fs) = (editor.clone(), Arc::clone(fs));
        cx.spawn_in(window, async move |this, cx| {
            // The file as the host has it is kept before the save replaces it.
            if let Some(limits) = history {
                crate::local_history::keep_remote_file(&*fs, &path, Reason::Saved, limits).await;
            }
            let result = fs.write(&path, bytes).await;
            // What the host says of the file now is what a change is told against.
            let facts = match result {
                Ok(()) => fs
                    .metadata(&path)
                    .await
                    .ok()
                    .map(|metadata| disk_facts(&metadata)),
                Err(_) => None,
            };
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => {
                    editor.update(cx, |view, _| view.note_disk(facts));
                    this.auto_save_recovered(&editor);
                    then(this, window, cx);
                }
                Err(err) => {
                    editor.update(cx, EditorView::mark_unsaved);
                    this.save_failed(&editor, saving, &err.to_string(), window, cx);
                }
            });
        })
        .detach();
    }

    /// Tells that the file of `editor` could not be written: in a card that waits
    /// for an answer when the person asked for the save, and when it happened by
    /// itself in one toast, said again only after a save worked in between.
    pub(super) fn save_failed(
        &mut self,
        editor: &Entity<EditorView>,
        saving: Saving,
        reason: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match saving {
            Saving::Asked => alert(window, cx, "The file could not be saved.", reason),
            Saving::Auto => self.tell_auto_save_failed(editor, reason, window, cx),
        }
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
        self.told.conflicts.remove(&self.doc_id(editor));
        self.write_file(
            editor,
            Saving::Asked,
            window,
            cx,
            then.unwrap_or_else(|| Box::new(|_, _, _| {})),
        );
    }

    /// Shows the file as it is on disk against the text of `editor`.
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
        let fs = self.remote_fs(&path).unwrap_or_else(vireo_fs::local);
        let reading = fs.read(&path);
        let read = cx.background_spawn(async move {
            let bytes = reading.await?;
            String::from_utf8(bytes).map_err(std::io::Error::other)
        });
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
        self.told.conflicts.remove(&self.doc_id(editor));
        let kept = self.take_text(editor, cx).is_some();
        let target = editor.clone();
        let done: Reloaded = Box::new(move |_, reloaded, window, cx| {
            if !reloaded {
                return;
            }
            // The same text on disk leaves the edits in the history as they were.
            if is_dirty(&target, cx) {
                target.update(cx, EditorView::mark_saved);
            }
            let name = file_name(target.read(cx).path());
            let message = if kept {
                format!("{name} is as it is on disk. Your edits are in its local history.")
            } else {
                format!("{name} is as it is on disk.")
            };
            window.push_notification(Toast::info(message), cx);
        });
        self.reload_now(editor, window, cx, done);
    }

    /// Reads the file of `editor` again, from this machine or the one it is
    /// on, and shows it whatever edits the editor has, which are kept in the
    /// local history. `done` is told whether it could be read.
    pub(super) fn reload_now(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: Reloaded,
    ) {
        let remote = editor
            .read(cx)
            .path()
            .and_then(|path| Some((self.remote_fs(path)?, path.to_path_buf())));
        if let Some((fs, path)) = remote {
            Self::reload_remote(editor, fs.as_ref(), path, true, window, cx, done);
        } else {
            let reloaded = self.reload_from_disk(editor, window, cx);
            done(self, reloaded, window, cx);
        }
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

/// How the files `paths` are named in a sentence: the first few by name, the
/// rest counted.
fn conflict_names<'a>(paths: impl Iterator<Item = Option<&'a Path>>) -> String {
    let listed: Vec<String> = paths.map(|path| file_name(path).to_string()).collect();
    match listed.split_at_checked(NAMED_AT_MOST) {
        Some((named, rest)) if !rest.is_empty() => {
            format!("{} and {} more", named.join(", "), rest.len())
        }
        _ => match listed.split_last() {
            Some((last, first)) if !first.is_empty() => {
                format!("{} and {last}", first.join(", "))
            }
            _ => listed.join(""),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(files: &[&str]) -> String {
        conflict_names(files.iter().map(|file| Some(Path::new(file))))
    }

    #[test]
    fn files_in_conflict_are_named_a_few_at_a_time() {
        assert_eq!(names(&["a/one.rs"]), "one.rs");
        assert_eq!(names(&["a/one.rs", "b/two.rs"]), "one.rs and two.rs");
        assert_eq!(
            names(&["one.rs", "two.rs", "three.rs"]),
            "one.rs, two.rs and three.rs"
        );
        assert_eq!(
            names(&["one.rs", "two.rs", "three.rs", "four.rs", "five.rs"]),
            "one.rs, two.rs, three.rs and 2 more"
        );
    }
}
