//! Inlay hints from language servers: when they are asked for and how the
//! answers reach the editors.
//!
//! Requests wait for edits to settle, and a newer request for an editor
//! replaces the pending one. Answers are placed on the text the server had
//! when it was asked, which the view then moves along through later edits.

use std::ops::Range;
use std::time::Duration;

use ropey::Rope;
use vireo_editor_core::Point;
use vireo_editor_view::{EditorView, InlayHint, InlayKind};
use vireo_lsp::{PositionEncoding, offset_from_lsp};
use vireo_ui::gpui::{Context, Entity, Window};

use super::Workspace;
use super::lsp::ServerKey;

/// Pause after the last edit or scroll before hints are asked for again.
pub(super) const SETTLE_DELAY: Duration = Duration::from_millis(250);

/// Documents up to this size are asked for whole; larger ones only for the
/// part in view, so a huge file does not make the server compute them all.
const WHOLE_DOCUMENT_BYTES: usize = 1024 * 1024;

/// Lines asked for beyond the viewport of a large document, each way.
const VIEWPORT_MARGIN: usize = 100;

/// The lines of a document of `lines` lines and `bytes` bytes to ask hints
/// for, given the `viewport`.
fn requested_lines(lines: usize, bytes: usize, viewport: &Range<usize>) -> Range<usize> {
    if bytes <= WHOLE_DOCUMENT_BYTES {
        return 0..lines;
    }
    // Before the first frame nothing is in view yet: start at the top.
    let end = if viewport.is_empty() {
        VIEWPORT_MARGIN
    } else {
        viewport.end
    };
    viewport.start.saturating_sub(VIEWPORT_MARGIN)..(end + VIEWPORT_MARGIN).min(lines)
}

/// The hints of a response as the editor takes them, placed on `rope`, the
/// text they were computed for.
fn editor_hints(
    hints: Vec<vireo_lsp::InlayHint>,
    rope: &Rope,
    encoding: PositionEncoding,
) -> Vec<InlayHint> {
    hints
        .into_iter()
        .map(|hint| InlayHint {
            offset: offset_from_lsp(rope, hint.position, encoding),
            label: hint.label,
            kind: match hint.kind {
                vireo_lsp::InlayKind::Type => InlayKind::Type,
                vireo_lsp::InlayKind::Parameter => InlayKind::Parameter,
                vireo_lsp::InlayKind::Other => InlayKind::Other,
            },
            padding_left: hint.padding_left,
            padding_right: hint.padding_right,
        })
        .collect()
}

impl Workspace {
    /// Asks the server of `editor`'s document for its hints after `delay`,
    /// in place of any request still waiting.
    pub(super) fn schedule_inlay_hints(
        &mut self,
        editor: &Entity<EditorView>,
        delay: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.doc_id(editor);
        if !self.window_settings.editor.inlay_hints.is_on()
            || self.document_language(editor).is_none()
        {
            self.inlay_tasks.remove(&id);
            return;
        }
        let editor = editor.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let asked = this.update_in(cx, |this, _, cx| {
                // The server must have the text the hints are asked for.
                this.lsp_changed(&editor, cx);
                let (path, server) = this.document_server(&editor)?;
                if !server.supports_inlay_hints() {
                    return None;
                }
                let (version, rope) = this.document_text(&editor)?;
                let view = editor.read(cx);
                let bytes = view.editor().buffer().len();
                let lines = requested_lines(rope.len_lines(), bytes, &view.viewport_lines());
                let range = Point {
                    row: lines.start,
                    column: 0,
                }..Point {
                    row: lines.end.saturating_sub(1),
                    column: usize::MAX,
                };
                let request = server.inlay_hints(&path, &rope, range);
                Some((version, rope, server.position_encoding(), request))
            });
            let Ok(Some((version, rope, encoding, request))) = asked else {
                return;
            };
            let Ok(hints) = request.await else { return };
            let hints = editor_hints(hints, &rope, encoding);
            let _ = this.update_in(cx, |this, _, cx| {
                this.inlay_tasks.remove(&this.doc_id(&editor));
                editor.update(cx, |view, cx| view.set_inlay_hints(version, hints, cx));
            });
        });
        self.inlay_tasks.insert(id, task);
    }

    /// Asks again for the hints of every open document of the server `key`.
    pub(super) fn refresh_inlay_hints(
        &mut self,
        key: &ServerKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for editor in self.editors_of(key) {
            self.schedule_inlay_hints(&editor, Duration::ZERO, window, cx);
        }
    }

    /// Takes the hints off the documents of the server `key`, whose server is gone.
    pub(super) fn clear_inlay_hints_of(&mut self, key: &ServerKey, cx: &mut Context<Self>) {
        for editor in self.editors_of(key) {
            self.inlay_tasks.remove(&self.doc_id(&editor));
            editor.update(cx, |view, cx| {
                let version = view.editor().buffer().version();
                view.set_inlay_hints(version, Vec::new(), cx);
            });
        }
    }

    /// Shows the hints or takes them off, as the setting says.
    pub(super) fn apply_inlay_hints(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editors: Vec<_> = self.hosts().cloned().collect();
        let on = self.window_settings.editor.inlay_hints.is_on();
        for editor in &editors {
            if on {
                self.schedule_inlay_hints(editor, Duration::ZERO, window, cx);
            } else {
                self.inlay_tasks.remove(&self.doc_id(editor));
                editor.update(cx, |view, cx| {
                    let version = view.editor().buffer().version();
                    view.set_inlay_hints(version, Vec::new(), cx);
                });
            }
        }
    }

    /// A large document only has hints for the part in view, so scrolling
    /// asks again.
    pub(super) fn inlay_viewport_moved(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if editor.read(cx).editor().buffer().len() > WHOLE_DOCUMENT_BYTES {
            self.schedule_inlay_hints(editor, SETTLE_DELAY, window, cx);
        }
    }

    /// The open documents the server `key` has.
    pub(super) fn editors_of(&self, key: &ServerKey) -> Vec<Entity<EditorView>> {
        self.hosts()
            .filter(|editor| self.document_server_key(editor) == Some(key))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use vireo_lsp::lsp_types::Position;

    use super::*;

    #[test]
    fn small_documents_are_asked_for_whole() {
        assert_eq!(requested_lines(5000, 100_000, &(10..40)), 0..5000);
        assert_eq!(
            requested_lines(5000, WHOLE_DOCUMENT_BYTES, &(0..0)),
            0..5000
        );
    }

    #[test]
    fn large_documents_are_asked_for_by_the_viewport() {
        let big = WHOLE_DOCUMENT_BYTES + 1;
        assert_eq!(requested_lines(50_000, big, &(1000..1040)), 900..1140);
        // Near the edges the range stays inside the document.
        assert_eq!(requested_lines(50_000, big, &(20..60)), 0..160);
        assert_eq!(requested_lines(1200, big, &(1150..1200)), 1050..1200);
        // Before the first frame, the top.
        assert_eq!(requested_lines(50_000, big, &(0..0)), 0..200);
    }

    #[test]
    fn hints_are_placed_with_the_servers_position_encoding() {
        // 'é' is two bytes and one UTF-16 unit; the emoji four bytes and two.
        let rope = Rope::from_str("é😀x\nabc\n");
        let hint = |line, character, kind| vireo_lsp::InlayHint {
            position: Position::new(line, character),
            label: ": T".to_owned(),
            kind,
            padding_left: true,
            padding_right: false,
        };
        let hints = vec![
            hint(0, 3, vireo_lsp::InlayKind::Type),
            hint(1, 1, vireo_lsp::InlayKind::Parameter),
        ];
        let utf16 = editor_hints(hints.clone(), &rope, PositionEncoding::Utf16);
        assert_eq!(utf16[0].offset, 6);
        assert_eq!(utf16[1].offset, 9);
        assert_eq!(utf16[0].kind, InlayKind::Type);
        assert_eq!(utf16[1].kind, InlayKind::Parameter);
        assert!(utf16[0].padding_left && !utf16[0].padding_right);
        let utf8 = editor_hints(hints, &rope, PositionEncoding::Utf8);
        // Byte 3 is inside the emoji: it lands before it.
        assert_eq!(utf8[0].offset, 2);
        assert_eq!(utf8[1].offset, 9);
        assert_eq!(utf8[0].label, ": T");
    }
}
