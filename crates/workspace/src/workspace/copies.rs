//! The list of the copies kept of a file: compare one with the text in the
//! editor, restore it, or forget it.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use vireo_editor_core::Edit;
use vireo_editor_view::EditorView;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::notification::Notification;
use vireo_ui::gpui::{AppContext as _, Context, Entity, SharedString, Window};

use super::remote::QuickInputHooks;
use super::{Workspace, file_name};
use crate::actions::ShowLocalHistory;
use crate::diff_view::LocalCopy;
use crate::local_history::{self, Entry, Reason};
use crate::quick_input::{QuickAction, QuickColumn, QuickInputOptions, QuickItem};

/// Width of the cell of the reason a copy was kept.
const REASON_WIDTH: f32 = 64.0;

/// Width of each cell of the lines a copy has more or fewer than the text.
const COUNT_WIDTH: f32 = 40.0;

/// Width of the cell of a copy's size. The buttons of a row cover the end of
/// it, so this is the cell that gives way.
const SIZE_WIDTH: f32 = 64.0;

/// What a button of a row does; the order is the order of the buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CopyAction {
    Compare,
    Restore,
    Delete,
}

impl CopyAction {
    const ALL: [Self; 3] = [Self::Compare, Self::Restore, Self::Delete];

    fn button(self) -> QuickAction {
        match self {
            Self::Compare => QuickAction::new(IconName::GitCompare, "Compare with Current"),
            Self::Restore => QuickAction::new(IconName::RotateCcw, "Restore This Version"),
            Self::Delete => QuickAction::new(IconName::Trash, "Delete This Copy"),
        }
    }
}

/// A copy and how it differs from the text it is listed beside.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Listed {
    entry: Entry,
    /// Lines the text has that the copy lacks, and the other way round;
    /// `None` when the copy cannot be read as text.
    changes: Option<(usize, usize)>,
}

/// What the list of one file's copies needs to act on a choice.
#[derive(Clone)]
struct Picker {
    editor: Entity<EditorView>,
    path: PathBuf,
    copies: Rc<Vec<Listed>>,
}

impl Workspace {
    /// Lists the copies kept of the active file.
    pub(super) fn show_local_history(
        &mut self,
        _: &ShowLocalHistory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.active_editor().cloned() {
            Some(editor) => self.show_local_history_of(&editor, window, cx),
            None => window.push_notification(
                Notification::info("Open a file to see its local history."),
                cx,
            ),
        }
    }

    /// Lists the copies kept of the file of `editor`, each with how it differs from the text
    /// now.
    pub(crate) fn show_local_history_of(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            window.push_notification(
                Notification::info("Save the file to start its local history."),
                cx,
            );
            return;
        };
        if self.history_limits(&path, cx).is_none() {
            let reason = if self.remote_fs(&path).is_some() || Self::is_remote_file(&path) {
                "Local history is not kept for files on remote hosts."
            } else {
                "Local history is turned off. Turn it on with local_history.enabled in the settings."
            };
            window.push_notification(Notification::info(reason), cx);
            return;
        }
        let current = editor.read(cx).editor().buffer().rope().clone();
        let (editor, target) = (editor.clone(), path.clone());
        cx.spawn_in(window, async move |this, cx| {
            let read = cx
                .background_spawn(async move { list_copies(&target, &current.to_string()) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(copies) if copies.is_empty() => window.push_notification(
                    Notification::info(format!(
                        "No copies of {} yet. One is kept each time the file is saved.",
                        file_name(Some(&path))
                    )),
                    cx,
                ),
                Ok(copies) => {
                    let picker = Picker {
                        editor,
                        path,
                        copies: Rc::new(copies),
                    };
                    this.show_copies(&picker, 0, window, cx);
                }
                Err(err) => window.push_notification(
                    Notification::error(err.to_string())
                        .title("The local history could not be read"),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Shows the list; a choice compares that copy with the text, and its buttons act on it.
    fn show_copies(
        &mut self,
        picker: &Picker,
        highlighted: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = local_history::now();
        let options = QuickInputOptions {
            title: Some(format!("Local History of {}", file_name(Some(&picker.path))).into()),
            placeholder: "Select a copy to compare it with the current text".into(),
            items: picker
                .copies
                .iter()
                .map(|listed| copy_item(listed, now))
                .collect(),
            empty_text: Some("No matching copies".into()),
            highlighted: Some(highlighted),
            ..QuickInputOptions::default()
        };
        let chosen = picker.clone();
        let acted = picker.clone();
        let hooks = QuickInputHooks {
            action: Some(Box::new(move |this, item, button, window, cx| {
                if let Some(action) = CopyAction::ALL.get(button) {
                    this.run_copy_action(&acted, *action, item, window, cx);
                }
            })),
            ..QuickInputHooks::default()
        };
        self.show_quick_input_full(
            options,
            window,
            cx,
            move |this, _, item, _, window, cx| {
                if let Some(item) = item {
                    this.run_copy_action(&chosen, CopyAction::Compare, item, window, cx);
                }
            },
            hooks,
        );
    }

    fn run_copy_action(
        &mut self,
        picker: &Picker,
        action: CopyAction,
        item: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(listed) = picker.copies.get(item).cloned() else {
            return;
        };
        match action {
            CopyAction::Compare => {
                Self::read_copy(
                    picker,
                    &listed,
                    window,
                    cx,
                    |this, picker, copy, window, cx| {
                        this.show_copy_diff(&picker.editor, copy, window, cx);
                    },
                );
            }
            CopyAction::Restore => {
                Self::read_copy(
                    picker,
                    &listed,
                    window,
                    cx,
                    |this, picker, copy, window, cx| {
                        this.restore_copy(&picker.editor, &copy, window, cx);
                    },
                );
            }
            CopyAction::Delete => self.delete_copy(picker, item, window, cx),
        }
    }

    /// Reads the text of `listed` in the background, then hands it to `then`, unless the tab
    /// was closed meanwhile.
    fn read_copy(
        picker: &Picker,
        listed: &Listed,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &Picker, LocalCopy, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let (picker, entry) = (picker.clone(), listed.entry.clone());
        let (path, id) = (picker.path.clone(), entry.id.clone());
        cx.spawn_in(window, async move |this, cx| {
            let text = cx
                .background_spawn(async move { read_text(&path, &id) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match text {
                Some(text) if this.group_of(&picker.editor).is_some() => {
                    let copy = LocalCopy {
                        label: describe(&entry, local_history::now()),
                        text: text.into(),
                    };
                    then(this, &picker, copy, window, cx);
                }
                Some(_) => {}
                None => window.push_notification(
                    Notification::error("The copy is gone or is not text.")
                        .title("The copy could not be read"),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Puts `copy` in place of the text of `editor` as one edit that undo takes back, after
    /// keeping the text it replaces.
    fn restore_copy(
        &mut self,
        editor: &Entity<EditorView>,
        copy: &LocalCopy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_editor(editor, window, cx);
        if self.diff_of(editor, cx).is_some() {
            self.close_diff(None, window, cx);
        }
        let name = file_name(editor.read(cx).path());
        let unchanged = *editor.read(cx).editor().buffer().rope() == *copy.text;
        if unchanged {
            window.push_notification(
                Notification::info(format!("{name} already matches that copy.")),
                cx,
            );
            return;
        }
        if let Some(taken) = self.take_text(editor, cx) {
            taken.keep(Reason::Restored);
        }
        let text = copy.text.to_string();
        editor.update(cx, |view, cx| {
            let range = 0..view.editor().buffer().len();
            view.apply_edits(vec![Edit { range, text }], window, cx);
        });
        window.push_notification(
            Notification::info(format!(
                "Restored {name} to the version {}. Undo brings the text back.",
                copy.label.to_lowercase()
            )),
            cx,
        );
    }

    /// Restores the copy the open comparison shows.
    pub(super) fn restore_compared_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((editor, copy)) = self.diff.as_ref().and_then(|(view, _)| {
            let view = view.read(cx);
            Some((view.source().clone(), view.copy()?.clone()))
        }) else {
            return;
        };
        self.restore_copy(&editor, &copy, window, cx);
    }

    /// Forgets the copy at `item` and shows the list again without it.
    fn delete_copy(
        &mut self,
        picker: &Picker,
        item: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(removed) = picker.copies.get(item) else {
            return;
        };
        let (path, id) = (picker.path.clone(), removed.entry.id.clone());
        cx.background_spawn(async move {
            if let Some(store) = local_history::store()
                && let Err(err) = store.delete(&local_history::path_key(&path), &id)
            {
                tracing::warn!("cannot delete the copy: {err}");
            }
        })
        .detach();
        let mut copies = picker.copies.as_ref().clone();
        copies.remove(item);
        if copies.is_empty() {
            self.focus_active(window, cx);
            return;
        }
        let highlighted = item.min(copies.len() - 1);
        let picker = Picker {
            copies: Rc::new(copies),
            ..picker.clone()
        };
        self.show_copies(&picker, highlighted, window, cx);
    }
}

/// The copies kept of the file at `path`, latest first, each compared with `current`.
fn list_copies(path: &Path, current: &str) -> std::io::Result<Vec<Listed>> {
    let Some(store) = local_history::store() else {
        return Ok(Vec::new());
    };
    let key = local_history::path_key(path);
    let copies = store
        .list(&key)?
        .into_iter()
        .map(|entry| {
            let changes = store
                .read(&key, &entry.id)
                .ok()
                .and_then(|bytes| local_history::text_of(&bytes, path))
                .map(|text| local_history::line_changes(&text, current));
            Listed { entry, changes }
        })
        .collect();
    Ok(copies)
}

/// The text of the copy `id` of the file at `path`.
fn read_text(path: &Path, id: &str) -> Option<String> {
    let bytes = local_history::store()?
        .read(&local_history::path_key(path), id)
        .ok()?;
    local_history::text_of(&bytes, path)
}

/// How a copy is named: `Saved 3 min ago`.
fn describe(entry: &Entry, now: u64) -> SharedString {
    format!(
        "{} {}",
        entry.reason.label(),
        local_history::ago(now, entry.time)
    )
    .into()
}

fn reason_icon(reason: Reason) -> IconName {
    match reason {
        Reason::Saved => IconName::Save,
        Reason::Reloaded => IconName::RefreshCw,
        Reason::Reverted => IconName::Undo2,
        Reason::Restored => IconName::RotateCcw,
    }
}

/// A row of the list: how long ago, then cells for the reason, the lines added and removed
/// since, and the size, which line up from row to row.
fn copy_item(listed: &Listed, now: u64) -> QuickItem {
    let entry = &listed.entry;
    let (added, removed) = match listed.changes {
        Some((0, 0)) => (
            QuickColumn::new("same", COUNT_WIDTH).end(),
            QuickColumn::new("", COUNT_WIDTH),
        ),
        Some((added, removed)) => (
            QuickColumn::new(format!("+{added}"), COUNT_WIDTH)
                .end()
                .added(),
            QuickColumn::new(format!("\u{2212}{removed}"), COUNT_WIDTH)
                .end()
                .removed(),
        ),
        None => (
            QuickColumn::new("\u{2014}", COUNT_WIDTH).end(),
            QuickColumn::new("", COUNT_WIDTH),
        ),
    };
    QuickItem {
        icon: Some(reason_icon(entry.reason)),
        label: local_history::ago(now, entry.time).into(),
        columns: vec![
            QuickColumn::new(entry.reason.label(), REASON_WIDTH),
            added,
            removed,
            QuickColumn::new(size_text(entry.size), SIZE_WIDTH).end(),
        ],
        actions: CopyAction::ALL.map(CopyAction::button).to_vec(),
        ..QuickItem::default()
    }
}

/// `812 B`, `12.4 KB` or `1.0 MB`.
fn size_text(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * KB;
    #[expect(clippy::cast_precision_loss, reason = "a size shown with one decimal")]
    let scaled = |unit: u64| bytes as f64 / unit as f64;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        format!("{:.1} KB", scaled(KB))
    } else {
        format!("{:.1} MB", scaled(MB))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(reason: Reason, changes: Option<(usize, usize)>) -> Listed {
        Listed {
            entry: Entry {
                id: "000000001000-000".into(),
                time: 1_000,
                reason,
                size: 12_700,
                hash: String::new(),
            },
            changes,
        }
    }

    fn texts(item: &QuickItem) -> Vec<&str> {
        item.columns.iter().map(|c| c.text.as_ref()).collect()
    }

    #[test]
    fn a_row_shows_when_why_how_much_changed_and_how_big() {
        let item = copy_item(&listed(Reason::Saved, Some((12, 3))), 1_000 + 180);
        assert_eq!(item.label, "3 min ago");
        assert_eq!(texts(&item), ["Saved", "+12", "\u{2212}3", "12.4 KB"]);
        assert_eq!(item.icon, Some(IconName::Save));
    }

    #[test]
    fn the_cells_have_the_same_widths_in_every_row() {
        let widths = |item: &QuickItem| item.columns.iter().map(|c| c.width).collect::<Vec<_>>();
        let a = copy_item(&listed(Reason::Saved, Some((1, 1))), 2_000);
        let b = copy_item(&listed(Reason::Restored, None), 9_000);
        let c = copy_item(&listed(Reason::Reloaded, Some((0, 0))), 9_000);
        assert_eq!(widths(&a), widths(&b));
        assert_eq!(widths(&a), widths(&c));
    }

    #[test]
    fn a_copy_equal_to_the_text_says_so_and_an_unreadable_one_has_no_counts() {
        let same = copy_item(&listed(Reason::Saved, Some((0, 0))), 1_000);
        assert_eq!(texts(&same)[1..3], ["same", ""]);
        let unknown = copy_item(&listed(Reason::Saved, None), 1_000);
        assert_eq!(texts(&unknown)[1..3], ["\u{2014}", ""]);
    }

    #[test]
    fn each_row_offers_compare_restore_and_delete_in_that_order() {
        let item = copy_item(&listed(Reason::Saved, None), 1_000);
        let tips: Vec<&str> = item.actions.iter().map(|a| a.tooltip.as_ref()).collect();
        assert_eq!(
            tips,
            [
                "Compare with Current",
                "Restore This Version",
                "Delete This Copy"
            ]
        );
    }

    #[test]
    fn each_reason_has_an_icon_of_its_own() {
        let icons: Vec<_> = [
            Reason::Saved,
            Reason::Reloaded,
            Reason::Reverted,
            Reason::Restored,
        ]
        .map(reason_icon)
        .to_vec();
        for (index, icon) in icons.iter().enumerate() {
            assert!(icons[index + 1..].iter().all(|other| other != icon));
        }
    }

    #[test]
    fn a_copy_is_named_by_its_reason_and_age() {
        let entry = listed(Reason::Reloaded, None).entry;
        assert_eq!(describe(&entry, 1_000 + 7_200), "Reloaded 2 hr ago");
    }

    #[test]
    fn sizes_use_the_largest_unit_that_fits() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(1536), "1.5 KB");
        assert_eq!(size_text(1024 * 1024), "1.0 MB");
    }
}
