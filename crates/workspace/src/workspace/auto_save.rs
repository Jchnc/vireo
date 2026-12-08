//! Files that save themselves.
//!
//! A person who turns auto save on wants the work kept without a thought, and
//! nothing else to change under their hands. So a save that nobody asked for
//! writes the text as it is: it does not format the file, trim its lines, add a
//! final line break or apply code actions, which could move the cursor or
//! rewrite what is being typed, and it does not touch the undo history. Those
//! belong to a save the person asked for, with Ctrl+S, the Save command or Save
//! All.
//!
//! What is decided without the window, which mode saves on which occasion, how
//! long the wait is and which wait a late timer belongs to, is in plain types
//! at the top, with tests. The rest hooks them to the editors.

use std::collections::HashMap;
use std::hash::Hash;
use std::time::Duration;

use vireo_editor_view::EditorView;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Entity, EntityId, Task, Window};
use vireo_ui::toast::Toast;

use super::save_conflict::Saving;
use super::{Workspace, file_name};
use crate::settings::{AUTO_SAVE_DELAY_DEFAULT, AUTO_SAVE_DELAY_RANGE, AutoSave};

/// What happened that a file may save itself because of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Occasion {
    /// Its text was edited.
    Edited,
    /// Its editor lost the focus to another tab, pane or panel.
    EditorLeft,
    /// The window lost the focus to another window or program.
    WindowLeft,
}

/// Whether a file saves itself on `occasion` in `mode`.
///
/// Leaving the window is leaving the editor too, so the focus mode saves on
/// both; the window mode waits for the window only, and stays out of the way
/// while the person moves between tabs and panels.
pub(super) fn saves_on(mode: AutoSave, occasion: Occasion) -> bool {
    match (mode, occasion) {
        (AutoSave::Off, _) => false,
        (AutoSave::AfterDelay, occasion) => occasion == Occasion::Edited,
        (AutoSave::OnFocusChange, occasion) => occasion != Occasion::Edited,
        (AutoSave::OnWindowChange, occasion) => occasion == Occasion::WindowLeft,
    }
}

/// How long to wait after the last edit, as the setting says it in seconds.
/// A number outside the allowed range is brought into it, and one that is no
/// number takes the default, so a slip in the file never makes saves
/// continuous or never.
pub(super) fn delay(seconds: f32) -> Duration {
    let (least, most) = AUTO_SAVE_DELAY_RANGE;
    let seconds = if seconds.is_finite() {
        seconds.clamp(least, most)
    } else {
        AUTO_SAVE_DELAY_DEFAULT
    };
    Duration::from_secs_f32(seconds)
}

/// What a save does besides writing the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Steps {
    /// Format the text first, with the formatter of its language.
    pub(super) format: bool,
    /// Trim the ends of lines and end the file with a line break, as the
    /// settings ask.
    pub(super) tidy: bool,
}

impl Saving {
    /// What this kind of save does, given whether the settings ask for
    /// formatting on save and whether the file has a name to be formatted by.
    ///
    /// A save the person asked for does everything the settings say. One that
    /// happens by itself does none of it: the text is written as it is.
    pub(super) fn steps(self, format_on_save: bool, has_path: bool) -> Steps {
        match self {
            Saving::Asked => Steps {
                format: format_on_save && has_path,
                tidy: true,
            },
            Saving::Auto => Steps {
                format: false,
                tidy: false,
            },
        }
    }
}

/// Waits that are started over: one for each key, and a newer wait takes the
/// place of the older one, which is dropped.
///
/// A timer that was already running when its wait was replaced may still wake
/// up, so each wait has a ticket and a timer only acts for the latest.
pub(super) struct Timers<K, T> {
    waits: HashMap<K, (u64, T)>,
    issued: u64,
}

impl<K: Hash + Eq + Copy, T> Timers<K, T> {
    pub(super) fn new() -> Self {
        Self {
            waits: HashMap::new(),
            issued: 0,
        }
    }

    /// Starts the wait of `key` over: `start` is given the ticket of the new
    /// wait and returns what keeps it running, which replaces what kept the
    /// old one.
    pub(super) fn restart(&mut self, key: K, start: impl FnOnce(u64) -> T) {
        self.issued += 1;
        let ticket = self.issued;
        self.waits.insert(key, (ticket, start(ticket)));
    }

    /// Whether the wait `ticket` of `key` is the current one, and so is over
    /// now, which ends it. A late timer of a wait that was replaced or
    /// cancelled finds it is not.
    pub(super) fn finish(&mut self, key: K, ticket: u64) -> bool {
        if self
            .waits
            .get(&key)
            .is_none_or(|(latest, _)| *latest != ticket)
        {
            return false;
        }
        self.waits.remove(&key);
        true
    }

    /// Ends the wait of `key`, if there is one.
    pub(super) fn cancel(&mut self, key: K) {
        self.waits.remove(&key);
    }

    /// The keys that are waiting.
    pub(super) fn keys(&self) -> Vec<K> {
        self.waits.keys().copied().collect()
    }
}

/// The pending saves of `after_delay`, by document.
pub(super) type Pending = Timers<EntityId, Task<()>>;

/// Names the failure toast, so that the next failure replaces it.
struct SaveFailed;

impl Workspace {
    /// Starts the wait after which `editor` saves, when the text was edited and
    /// the settings ask for it. Each edit starts the wait over, so a file
    /// saves only once typing has paused.
    pub(super) fn schedule_auto_save(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path() else {
            return;
        };
        // Notes and ideas are kept saved whatever the setting says: they are not files the
        // user is careful with, but thoughts they would lose.
        let scratch = Self::is_scratch_note(path);
        let files = &self.window_settings.files;
        if !scratch && !saves_on(files.auto_save, Occasion::Edited) {
            return;
        }
        let wait = delay(files.auto_save_delay);
        let id = self.doc_id(editor);
        let target = editor.clone();
        self.auto_saves.restart(id, |ticket| {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.auto_saves.finish(id, ticket) {
                        this.save_by_itself(&target, window, cx);
                    }
                });
            })
        });
    }

    /// Saves, for the window having been left, the files that are modified,
    /// when the settings ask for it.
    pub(super) fn auto_save_window_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !saves_on(self.window_settings.files.auto_save, Occasion::WindowLeft) {
            return;
        }
        let dirty: Vec<_> = self.hosts().cloned().collect();
        for editor in dirty {
            self.save_by_itself(&editor, window, cx);
        }
    }

    /// Saves the document of `editor`, for the editor having lost the focus,
    /// when the settings ask for it.
    pub(super) fn auto_save_editor_left(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !saves_on(self.window_settings.files.auto_save, Occasion::EditorLeft) {
            return;
        }
        // A question over the window, such as whether to keep what is unsaved, takes the focus
        // from the editor, and saving then would answer it for the person.
        let target = editor.clone();
        cx.defer_in(window, move |this, window, cx| {
            if !window.has_active_dialog(cx) && this.is_open(&target) {
                this.save_by_itself(&target, window, cx);
            }
        });
    }

    /// Saves what is waiting to be saved, before the window or the folder in it goes away: the files whose
    /// wait is not over, and with the focus and window modes every modified file, since
    /// going away is leaving. What this cannot save without asking, such as a file on
    /// another machine, is left to the question about unsaved files.
    pub(super) fn flush_auto_saves(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waiting = self.auto_saves.keys();
        let everything = matches!(
            self.window_settings.files.auto_save,
            AutoSave::OnFocusChange | AutoSave::OnWindowChange
        );
        let due: Vec<_> = self
            .hosts()
            .filter(|editor| everything || waiting.contains(&self.doc_id(editor)))
            .filter(|editor| {
                editor
                    .read(cx)
                    .path()
                    .is_some_and(|path| self.remote_fs(path).is_none())
            })
            .cloned()
            .collect();
        for editor in due {
            self.auto_saves.cancel(self.doc_id(&editor));
            self.save_by_itself(&editor, window, cx);
        }
    }

    /// Whether `editor` is still one of the open tabs' editors.
    fn is_open(&self, editor: &Entity<EditorView>) -> bool {
        self.items.iter().any(|item| item.editor == *editor)
    }

    /// Writes the file of `editor` as it is, if it has a file and unsaved
    /// edits. It never asks anything, never shows anything when it succeeds,
    /// and leaves a file alone that another program changed or that has not
    /// been read whole.
    fn save_by_itself(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = editor.read(cx);
        if view.path().is_none() || !view.editor().is_dirty() {
            return;
        }
        self.save_with(editor, Saving::Auto, window, cx, Box::new(|_, _, _| {}));
    }

    /// Tells, once for a file until a save of it works again, that a save by
    /// itself failed. Repeating it with every pause in typing would be worse
    /// than the failure.
    pub(super) fn tell_auto_save_failed(
        &mut self,
        editor: &Entity<EditorView>,
        reason: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.told.save_failures.insert(self.doc_id(editor)) {
            return;
        }
        let name = file_name(editor.read(cx).path());
        window.push_notification(
            Toast::error(format!(
                "{name} could not be saved: {reason} Saving it yourself shows the problem again."
            ))
            .title("Auto save failed")
            .replacing::<SaveFailed>(),
            cx,
        );
    }

    /// Forgets that a save of `editor` failed, now that one worked.
    pub(super) fn auto_save_recovered(&mut self, editor: &Entity<EditorView>) {
        self.told.save_failures.remove(&self.doc_id(editor));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_saves_on_the_occasions_it_is_named_for() {
        use Occasion::{Edited, EditorLeft, WindowLeft};
        for occasion in [Edited, EditorLeft, WindowLeft] {
            assert!(!saves_on(AutoSave::Off, occasion));
        }
        assert!(saves_on(AutoSave::AfterDelay, Edited));
        assert!(!saves_on(AutoSave::AfterDelay, EditorLeft));
        assert!(!saves_on(AutoSave::AfterDelay, WindowLeft));
        // Leaving the window is leaving the editor, but typing alone saves nothing.
        assert!(!saves_on(AutoSave::OnFocusChange, Edited));
        assert!(saves_on(AutoSave::OnFocusChange, EditorLeft));
        assert!(saves_on(AutoSave::OnFocusChange, WindowLeft));
        // Moving between tabs and panels does not leave the window.
        assert!(!saves_on(AutoSave::OnWindowChange, Edited));
        assert!(!saves_on(AutoSave::OnWindowChange, EditorLeft));
        assert!(saves_on(AutoSave::OnWindowChange, WindowLeft));
    }

    #[test]
    fn the_wait_is_kept_within_its_bounds() {
        assert_eq!(delay(1.0), Duration::from_secs(1));
        assert_eq!(delay(2.5), Duration::from_millis(2500));
        assert_eq!(delay(0.0), Duration::from_millis(500));
        assert_eq!(delay(-3.0), Duration::from_millis(500));
        assert_eq!(delay(0.01), Duration::from_millis(500));
        assert_eq!(delay(86_400.0), Duration::from_secs(600));
        assert_eq!(delay(f32::INFINITY), Duration::from_secs(1));
        assert_eq!(delay(f32::NAN), Duration::from_secs(1));
    }

    #[test]
    fn the_default_wait_is_within_the_bounds() {
        let (least, most) = AUTO_SAVE_DELAY_RANGE;
        assert!((least..=most).contains(&AUTO_SAVE_DELAY_DEFAULT));
    }

    #[test]
    fn a_save_by_itself_never_formats_or_tidies_and_one_asked_for_does() {
        for format_on_save in [false, true] {
            for has_path in [false, true] {
                assert_eq!(
                    Saving::Auto.steps(format_on_save, has_path),
                    Steps {
                        format: false,
                        tidy: false
                    },
                    "format_on_save {format_on_save}, has_path {has_path}"
                );
            }
        }
        assert!(Saving::Asked.steps(true, true).format);
        assert!(!Saving::Asked.steps(false, true).format);
        assert!(!Saving::Asked.steps(true, false).format);
        assert!(Saving::Asked.steps(false, false).tidy);
    }

    #[test]
    fn each_edit_starts_the_wait_over_and_only_the_last_one_ends() {
        let mut timers: Timers<u32, ()> = Timers::new();
        let mut tickets = Vec::new();
        for _ in 0..3 {
            timers.restart(7, |ticket| tickets.push(ticket));
        }
        // The timers of the first two edits wake up late and find themselves replaced.
        assert!(!timers.finish(7, tickets[0]));
        assert!(!timers.finish(7, tickets[1]));
        assert_eq!(timers.keys(), [7]);
        assert!(timers.finish(7, tickets[2]));
        // A wait ends once.
        assert!(!timers.finish(7, tickets[2]));
        assert_eq!(timers.keys(), Vec::<u32>::new());
    }

    #[test]
    fn waits_of_different_files_do_not_disturb_each_other() {
        let mut timers: Timers<u32, ()> = Timers::new();
        let (mut first, mut second) = (0, 0);
        timers.restart(1, |ticket| first = ticket);
        timers.restart(2, |ticket| second = ticket);
        assert!(timers.finish(1, first));
        assert!(timers.finish(2, second));
    }

    #[test]
    fn a_cancelled_wait_does_not_end_and_a_replaced_one_is_dropped() {
        use std::cell::Cell;
        use std::rc::Rc;

        struct Marker(Rc<Cell<bool>>);
        impl Drop for Marker {
            fn drop(&mut self) {
                self.0.set(true);
            }
        }

        let mut timers: Timers<u32, Marker> = Timers::new();
        let old = Rc::new(Cell::new(false));
        let mut ticket = 0;
        timers.restart(1, |t| {
            ticket = t;
            Marker(old.clone())
        });
        timers.restart(1, |_| Marker(Rc::new(Cell::new(false))));
        assert!(
            old.get(),
            "the older wait is dropped, which stops its timer"
        );
        timers.cancel(1);
        assert!(!timers.finish(1, ticket));
        assert_eq!(timers.keys(), Vec::<u32>::new());
    }
}
