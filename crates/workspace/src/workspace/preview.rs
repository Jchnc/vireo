//! The editor behind the go-to picker showing the place the selection rests
//! on, and going back to where it was when the picker is dismissed.

use vireo_editor_view::{EditorView, Viewpoint};
use vireo_ui::gpui::{Context, Entity};

use super::Workspace;
use crate::go_to::{Place, Session};

/// The editor the picker previews in, and how to put it back.
pub(super) struct Preview {
    editor: Entity<EditorView>,
    session: Session<Viewpoint>,
}

impl Workspace {
    /// Shows `place` in the active editor, centred and tinted, without moving
    /// its cursors; with no place the editor goes back to where it was.
    pub(super) fn preview_place(&mut self, place: Option<Place>, cx: &mut Context<Self>) {
        let Some(place) = place else {
            self.restore_preview(cx);
            return;
        };
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        if self
            .go_to_preview
            .as_ref()
            .is_some_and(|preview| preview.editor != editor)
        {
            self.finish_preview(false, cx);
        }
        let preview = self.go_to_preview.get_or_insert_with(|| Preview {
            session: Session::new(editor.read(cx).viewpoint()),
            editor: editor.clone(),
        });
        preview.session.displace();
        editor.update(cx, |view, cx| {
            let buffer = view.editor().buffer();
            let line = place.line(
                |offset| buffer.offset_to_point(offset).row,
                buffer.line_count(),
            );
            drop(buffer);
            view.peek_line(line, cx);
        });
    }

    /// Puts the previewed editor back as it was, and keeps the preview for
    /// the next place.
    fn restore_preview(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = self.go_to_preview.as_mut() else {
            return;
        };
        let editor = preview.editor.clone();
        if let Some(viewpoint) = preview.session.back() {
            editor.update(cx, |view, cx| view.return_to(viewpoint, cx));
        }
    }

    /// Ends the preview. The editor is put back as it was, unless `keep`:
    /// the user chose the place, which the editor keeps showing.
    pub(super) fn finish_preview(&mut self, keep: bool, cx: &mut Context<Self>) {
        let Some(Preview { editor, session }) = self.go_to_preview.take() else {
            return;
        };
        self.request_nav_sync(cx);
        editor.update(cx, |view, cx| match session.end(keep) {
            Some(viewpoint) => view.return_to(&viewpoint, cx),
            None => view.end_peek(cx),
        });
    }
}
