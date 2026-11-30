//! A suggestion of text to write at the cursor, shown faint after it, which Tab accepts.
//!
//! The view only draws and writes it. Where it comes from belongs to the window around it, which
//! asks once typing pauses and answers with [`EditorView::set_inline_suggestion`]. A suggestion is
//! for the text as it was: any edit or move of the cursor takes it away.

use vireo_ui::gpui::{Context, Window};

use crate::view::EditorView;

impl EditorView {
    /// Shows `text` after the cursor as what Tab would write, or takes the suggestion away with
    /// `None`. Nothing is shown with several cursors or a selection.
    pub fn set_inline_suggestion(&mut self, text: Option<String>, cx: &mut Context<Self>) {
        let selections = self.editor().selections();
        let single = selections.len() == 1 && selections.newest().is_empty();
        let head = selections.newest().head;
        let text = text.filter(|_| single);
        if self.inlays.set_ghost(&self.editor.buffer(), head, text) {
            cx.notify();
        }
    }

    /// Whether a suggestion is on show.
    #[must_use]
    pub fn has_inline_suggestion(&self) -> bool {
        self.inlays.ghost().is_some()
    }

    /// Takes the suggestion away, without telling the view to draw again: for what is about to
    /// change the text or the cursor.
    pub(crate) fn drop_suggestion(&mut self) {
        if self.inlays.ghost().is_some() {
            self.inlays.set_ghost(&self.editor.buffer(), 0, None);
        }
    }

    /// Writes the suggestion at the cursor, as one undo step. Whether there was one.
    pub(crate) fn accept_suggestion(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let head = self.editor().selections().newest().head;
        let Some(text) = self
            .inlays
            .ghost()
            .filter(|(offset, _)| *offset == head)
            .map(|(_, text)| text.to_owned())
        else {
            return false;
        };
        self.insert_text(&text, window, cx);
        true
    }
}
