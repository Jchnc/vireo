//! What the editor says while it shows only the start of a large file and the rest is being read:
//! a small note in the corner with how much has been read, which says why the text cannot be
//! changed when a key or a command tried to, and, when the rest could not be read, why, with a
//! way to try again.
//!
//! The text can be looked at, selected and scrolled all along; only edits wait. The progress
//! lives in the buffer (see [`vireo_editor_core::Buffer::progress`]), so every view of the file
//! says the same, and the window asks the views to draw again as it moves; see
//! [`EditorView::loading_changed`].

use std::sync::Arc;
use std::time::Instant;

use vireo_editor_core::ReadProgress;
use vireo_ui::bytes::size_text;
use vireo_ui::form::{Button, ButtonKind, FieldSize};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use vireo_ui::gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Task, div, px,
};
use vireo_ui::loading::{SHOW_AFTER, Spinner};
use vireo_ui::surface::{Surface, popover};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;

use crate::view::{EditorEvent, EditorView};

/// How long the note keeps saying why the text cannot be changed after something tried to.
const EXPLAIN_FOR: std::time::Duration = std::time::Duration::from_millis(2600);

/// The space between the note and the edges of the editor, before the zoom.
const MARGIN: f32 = 18.0;

/// What a view keeps of the note.
#[derive(Default)]
pub(crate) struct LoadingUi {
    /// When the note was first due, so that a file read in an instant never shows one.
    since: Option<Instant>,
    /// Whether the note says why the text cannot be changed, because an edit was turned down.
    explaining: bool,
    /// Ends the explanation after a while.
    task: Option<Task<()>>,
}

/// The mark at the start of the note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// The file is being read.
    Reading,
    /// The text is read-only.
    Locked,
    /// The rest of the file could not be read.
    Failed,
}

/// What the note says.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Note {
    mark: Mark,
    text: String,
}

/// The note for a file in the state `progress` says, `explaining` why it cannot be edited when an
/// edit was just turned down.
fn note(progress: &ReadProgress, explaining: bool) -> Note {
    if progress.failure().is_some() {
        return Note {
            mark: Mark::Failed,
            text: "Read-only: the rest of the file could not be read".to_owned(),
        };
    }
    // The text is swapped in a moment after the last byte is read: never say all of it is there
    // before it is.
    let percent = (progress.fraction() * 100.0).floor().min(99.0);
    let share = if progress.total() == 0 {
        String::new()
    } else {
        format!(" \u{b7} {percent:.0}%")
    };
    if explaining {
        return Note {
            mark: Mark::Locked,
            text: format!("Read-only until the file has loaded{share}"),
        };
    }
    let size = if progress.total() == 0 {
        "the file".to_owned()
    } else {
        size_text(progress.total())
    };
    Note {
        mark: Mark::Reading,
        text: format!("Loading {size}{share}"),
    }
}

impl EditorView {
    /// How far the rest of the file has been read, while this view shows only the start of it.
    pub fn read_progress(&self) -> Option<Arc<ReadProgress>> {
        self.editor.buffer().progress().cloned()
    }

    /// Draws every view of the document again, for the progress of reading it has made.
    pub fn loading_changed(&self, cx: &mut Context<Self>) {
        cx.notify();
        self.tell_peers(cx, |_, cx| cx.notify());
    }

    /// Says, for a moment, why the text cannot be changed: an edit was turned down because the
    /// file is still being read.
    pub(crate) fn note_refused(&mut self, cx: &mut Context<Self>) {
        self.loading_ui.explaining = true;
        self.loading_ui.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(EXPLAIN_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.loading_ui.explaining = false;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Forgets the note, for the whole file having taken the place of its start.
    pub(crate) fn loading_ended(&mut self) {
        self.loading_ui = LoadingUi::default();
    }

    /// The note in the corner of the editor, for a file that is being read or could not be.
    pub(crate) fn render_loading(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let progress = self.editor.buffer().progress()?.clone();
        let failure = progress.failure();
        // What is read in a blink needs no note.
        let since = *self.loading_ui.since.get_or_insert_with(Instant::now);
        if failure.is_none() && !self.loading_ui.explaining && since.elapsed() < SHOW_AFTER {
            return None;
        }
        let note = note(&progress, self.loading_ui.explaining);
        let theme = cx.theme().clone();
        let mark = match note.mark {
            Mark::Reading => Spinner::new().size(13.0).into_any_element(),
            Mark::Locked => Icon::new(IconName::Lock)
                .with_size(zoomed(13.0))
                .text_color(theme.warning)
                .into_any_element(),
            Mark::Failed => Icon::new(IconName::TriangleAlert)
                .with_size(zoomed(13.0))
                .text_color(theme.warning)
                .into_any_element(),
        };
        // Beside the minimap, which stands at the right edge.
        let right = self
            .layout
            .and_then(|layout| layout.minimap)
            .map_or(0.0, |minimap| minimap.size.width.as_f32());
        let retry = failure.is_some().then(|| {
            Button::new("loading-retry", "Retry")
                .kind(ButtonKind::Ghost)
                .size(FieldSize::Small)
                .icon(IconName::RotateCw)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::RetryLoading)))
        });
        let chip = popover(h_flex().id("loading-note"), &theme, Surface::Small)
            .occlude()
            .absolute()
            .bottom(zoomed(MARGIN))
            .right(px(right) + zoomed(MARGIN + 6.0))
            .h(zoomed(28.0))
            .pl(zoomed(10.0))
            .pr(zoomed(if failure.is_some() { 3.0 } else { 12.0 }))
            .gap(zoomed(8.0))
            .items_center()
            .text_size(zoomed(12.0))
            .text_color(theme.muted_foreground)
            .child(div().flex_none().child(mark))
            .child(div().whitespace_nowrap().child(note.text))
            .children(retry);
        let tip = match failure {
            Some(reason) => Tip::new("The rest of the file could not be read")
                .detail(reason.clone())
                .copyable_as(reason),
            None => Tip::new("Reading the rest of the file").detail(
                "Look around and scroll meanwhile. Editing and saving wait until it has loaded.",
            ),
        };
        Some(Tipped::new("loading-note-tip", tip, chip).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(total: u64, read: usize) -> ReadProgress {
        let progress = ReadProgress::new(total);
        progress.advance(read);
        progress
    }

    #[test]
    fn a_file_being_read_says_its_size_and_how_much_is_in() {
        let note = note(&progress(1 << 30, 3 << 28), false);
        assert_eq!(note.mark, Mark::Reading);
        assert_eq!(note.text, "Loading 1.0 GB \u{b7} 75%");
    }

    #[test]
    fn it_never_says_all_of_the_file_is_in_before_the_text_is() {
        let note = note(&progress(1000, 1000), false);
        assert_eq!(note.text, "Loading 1000 B \u{b7} 99%");
    }

    #[test]
    fn a_file_of_no_known_size_says_no_share() {
        assert_eq!(note(&progress(0, 5), false).text, "Loading the file");
    }

    #[test]
    fn an_edit_that_was_turned_down_is_explained_with_the_share_beside_it() {
        let note = note(&progress(200, 50), true);
        assert_eq!(note.mark, Mark::Locked);
        assert_eq!(note.text, "Read-only until the file has loaded \u{b7} 25%");
    }

    #[test]
    fn a_failed_read_says_so_whatever_else_is_going_on() {
        let progress = progress(200, 50);
        progress.fail("the disk went away");
        for explaining in [false, true] {
            let note = note(&progress, explaining);
            assert_eq!(note.mark, Mark::Failed);
            assert!(note.text.contains("could not be read"), "{note:?}");
        }
    }
}
