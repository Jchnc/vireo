//! Platform text input: typing, IME composition and candidate window placement.

use std::ops::Range;

use vireo_ui::gpui::{
    Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window, point, px, size,
};

use crate::geometry::utf16_to_byte;
use crate::view::EditorView;

impl EditorView {
    fn utf16_from_byte(&self, byte: usize) -> usize {
        let buffer = self.editor.buffer();
        let rope = buffer.rope();
        rope.char_to_utf16_cu(rope.byte_to_char(byte.min(rope.len_bytes())))
    }

    fn byte_from_utf16(&self, utf16: usize) -> usize {
        let buffer = self.editor.buffer();
        let rope = buffer.rope();
        rope.char_to_byte(rope.utf16_cu_to_char(utf16.min(rope.len_utf16_cu())))
    }

    fn bytes_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.byte_from_utf16(range.start)..self.byte_from_utf16(range.end)
    }

    fn utf16_from_bytes(&self, range: &Range<usize>) -> Range<usize> {
        self.utf16_from_byte(range.start)..self.utf16_from_byte(range.end)
    }
}

impl EntityInputHandler for EditorView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.bytes_from_utf16(&range_utf16);
        *adjusted_range = Some(self.utf16_from_bytes(&range));
        Some(self.editor.buffer().slice(range).to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let newest = self.editor().selections().newest();
        Some(UTF16Selection {
            range: self.utf16_from_bytes(&newest.range()),
            reversed: newest.is_reversed(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|marked| self.utf16_from_bytes(marked))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16.map(|range| self.bytes_from_utf16(&range));
        let typing = range.is_none() && self.marked.is_none();
        if typing {
            // Keyboard typing closes brackets and quotes; composition and
            // replacements of an explicit range stay literal.
            self.apply(window, cx, |editor| editor.type_text(text));
            self.typed(text, cx);
        } else {
            self.replace_selection_or_marked(range, text, window, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|range| self.bytes_from_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.editor().selections().newest().range());
        let start = range.start;
        self.apply(window, cx, |editor| editor.replace_range(range, new_text));

        let (from, to) =
            new_selected_range_utf16.map_or((new_text.len(), new_text.len()), |selected| {
                (
                    utf16_to_byte(new_text, selected.start),
                    utf16_to_byte(new_text, selected.end),
                )
            });
        self.apply(window, cx, |editor| {
            editor.set_cursor(start + from, false);
            if to > from {
                editor.set_cursor(start + to, true);
            }
        });
        // Applying edits clears the composition, so it is set last.
        self.marked = (!new_text.is_empty()).then(|| start..start + new_text.len());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.bytes_from_utf16(&range_utf16);
        let line_height = px(self.layout?.line_height);
        let start = self.position_of(range.start, window)?;
        let end = self.position_of(range.end, window)?;
        // A range that ends on a later row is reported up to the end of its
        // first row, which is where the candidate window should anchor.
        let end_x = if (end.y - start.y).abs() < line_height / 2.0 {
            end.x
        } else {
            start.x
        };
        Some(Bounds::new(
            point(start.x, start.y),
            size((end_x - start.x).max(px(2.0)), line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.offset_for_position(point, window)?;
        Some(self.utf16_from_byte(offset))
    }
}
