use std::ops::Range;

use lsp_types::{Position, PositionEncodingKind, Range as LspRange};
use ropey::{Rope, RopeSlice};
use vireo_editor_core::Point;

/// Unit of the `character` offset in LSP positions, as negotiated with the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PositionEncoding {
    /// Bytes of UTF-8, which is what Vireo points use already.
    Utf8,
    /// UTF-16 code units. The protocol default and the only encoding every server supports.
    #[default]
    Utf16,
}

impl PositionEncoding {
    /// The encoding a server announced; anything unknown or absent means UTF-16.
    pub fn from_kind(kind: Option<&PositionEncodingKind>) -> Self {
        match kind {
            Some(kind) if *kind == PositionEncodingKind::UTF8 => Self::Utf8,
            _ => Self::Utf16,
        }
    }
}

// The line without its break, so a column past the end clamps before the `\n`.
fn line_without_break(rope: &Rope, row: usize) -> RopeSlice<'_> {
    let line = rope.line(row);
    let len = line.len_bytes();
    if len > 0 && line.byte(len - 1) == b'\n' {
        line.byte_slice(..len - 1)
    } else {
        line
    }
}

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Converts a point to an LSP position. Rows and columns past the end are clamped
/// to the end of the text, and a column inside a character moves back to its start.
pub fn lsp_position(rope: &Rope, point: Point, encoding: PositionEncoding) -> Position {
    let last_row = rope.len_lines() - 1;
    let row = point.row.min(last_row);
    let line = line_without_break(rope, row);
    let byte = if point.row > last_row {
        line.len_bytes()
    } else {
        point.column.min(line.len_bytes())
    };
    let chars = line.byte_to_char(byte);
    let character = match encoding {
        PositionEncoding::Utf8 => line.char_to_byte(chars),
        PositionEncoding::Utf16 => line.char_to_utf16_cu(chars),
    };
    Position::new(to_u32(row), to_u32(character))
}

/// Converts an LSP position to a point, clamping rows and columns that lie outside the
/// text. A UTF-16 offset in the middle of a surrogate pair resolves to the start of that
/// character.
pub fn point_from_lsp(rope: &Rope, position: Position, encoding: PositionEncoding) -> Point {
    let last_row = rope.len_lines() - 1;
    let past_end = usize::try_from(position.line).map_or(true, |line| line > last_row);
    let row = if past_end {
        last_row
    } else {
        position.line as usize
    };
    let line = line_without_break(rope, row);
    let character = position.character as usize;
    let column = if past_end {
        line.len_bytes()
    } else {
        match encoding {
            PositionEncoding::Utf8 => {
                let byte = character.min(line.len_bytes());
                line.char_to_byte(line.byte_to_char(byte))
            }
            PositionEncoding::Utf16 => {
                let units = character.min(line.len_utf16_cu());
                line.char_to_byte(line.utf16_cu_to_char(units))
            }
        }
    };
    Point { row, column }
}

/// Converts a range of points to an LSP range; see [`lsp_position`].
pub fn lsp_range(rope: &Rope, range: Range<Point>, encoding: PositionEncoding) -> LspRange {
    LspRange::new(
        lsp_position(rope, range.start, encoding),
        lsp_position(rope, range.end, encoding),
    )
}

/// Converts an LSP range to a range of points; see [`point_from_lsp`].
pub fn range_from_lsp(rope: &Rope, range: LspRange, encoding: PositionEncoding) -> Range<Point> {
    point_from_lsp(rope, range.start, encoding)..point_from_lsp(rope, range.end, encoding)
}

/// Converts an LSP position to a byte offset into `rope`; see [`point_from_lsp`].
pub fn offset_from_lsp(rope: &Rope, position: Position, encoding: PositionEncoding) -> usize {
    let point = point_from_lsp(rope, position, encoding);
    rope.line_to_byte(point.row) + point.column
}

#[cfg(test)]
mod tests {
    use super::*;

    // 'é' is 2 bytes / 1 unit, the emoji is 4 bytes / 2 units, '日' is 3 bytes / 1 unit.
    const TEXT: &str = "aé😀日z\nsecond\n";

    fn rope() -> Rope {
        Rope::from_str(TEXT)
    }

    fn point(row: usize, column: usize) -> Point {
        Point { row, column }
    }

    #[test]
    fn utf8_positions_equal_byte_columns() {
        let rope = rope();
        let position = lsp_position(&rope, point(0, 7), PositionEncoding::Utf8);
        assert_eq!(position, Position::new(0, 7));
        assert_eq!(
            point_from_lsp(&rope, position, PositionEncoding::Utf8),
            point(0, 7)
        );
    }

    #[test]
    fn utf16_counts_code_units_across_surrogate_pairs() {
        let rope = rope();
        // After 'a', 'é' and the emoji: 1 + 1 + 2 units, 1 + 2 + 4 bytes.
        let position = lsp_position(&rope, point(0, 7), PositionEncoding::Utf16);
        assert_eq!(position, Position::new(0, 4));
        assert_eq!(
            point_from_lsp(&rope, position, PositionEncoding::Utf16),
            point(0, 7)
        );
        // After '日'.
        assert_eq!(
            lsp_position(&rope, point(0, 10), PositionEncoding::Utf16),
            Position::new(0, 5)
        );
    }

    #[test]
    fn utf16_offset_inside_a_surrogate_pair_resolves_to_its_start() {
        let rope = rope();
        // Unit 3 is the low surrogate of the emoji, which starts at byte 3.
        let resolved = point_from_lsp(&rope, Position::new(0, 3), PositionEncoding::Utf16);
        assert_eq!(resolved, point(0, 3));
    }

    #[test]
    fn columns_inside_a_character_move_back_to_its_start() {
        let rope = rope();
        // Byte 2 is the second byte of 'é'.
        assert_eq!(
            lsp_position(&rope, point(0, 2), PositionEncoding::Utf16),
            Position::new(0, 1)
        );
        assert_eq!(
            lsp_position(&rope, point(0, 2), PositionEncoding::Utf8),
            Position::new(0, 1)
        );
        assert_eq!(
            point_from_lsp(&rope, Position::new(0, 2), PositionEncoding::Utf8),
            point(0, 1)
        );
    }

    #[test]
    fn out_of_range_values_clamp() {
        let rope = rope();
        let end_of_first = point(0, "aé😀日z".len());
        assert_eq!(
            point_from_lsp(&rope, Position::new(0, 999), PositionEncoding::Utf16),
            end_of_first
        );
        assert_eq!(
            lsp_position(&rope, point(0, 999), PositionEncoding::Utf16),
            Position::new(0, 6)
        );
        // The text ends with a newline, so the last row is the empty one.
        assert_eq!(
            point_from_lsp(&rope, Position::new(99, 5), PositionEncoding::Utf8),
            point(2, 0)
        );
        assert_eq!(
            lsp_position(&rope, point(99, 5), PositionEncoding::Utf8),
            Position::new(2, 0)
        );
    }

    #[test]
    fn column_past_the_end_stops_before_the_newline() {
        let rope = rope();
        assert_eq!(
            lsp_position(&rope, point(1, 100), PositionEncoding::Utf16),
            Position::new(1, 6)
        );
    }

    #[test]
    fn ranges_and_offsets_convert() {
        let rope = rope();
        let range = lsp_range(&rope, point(0, 1)..point(1, 3), PositionEncoding::Utf16);
        assert_eq!(
            range,
            LspRange::new(Position::new(0, 1), Position::new(1, 3))
        );
        assert_eq!(
            range_from_lsp(&rope, range, PositionEncoding::Utf16),
            point(0, 1)..point(1, 3)
        );
        let offset = offset_from_lsp(&rope, Position::new(1, 2), PositionEncoding::Utf16);
        assert_eq!(&TEXT[offset..=offset], "c");
    }

    #[test]
    fn empty_text_has_one_empty_line() {
        let rope = Rope::new();
        assert_eq!(
            lsp_position(&rope, point(3, 3), PositionEncoding::Utf16),
            Position::new(0, 0)
        );
        assert_eq!(
            point_from_lsp(&rope, Position::new(3, 3), PositionEncoding::Utf16),
            point(0, 0)
        );
    }

    #[test]
    fn encoding_from_server_choice() {
        assert_eq!(
            PositionEncoding::from_kind(Some(&PositionEncodingKind::UTF8)),
            PositionEncoding::Utf8
        );
        assert_eq!(
            PositionEncoding::from_kind(Some(&PositionEncodingKind::UTF32)),
            PositionEncoding::Utf16
        );
        assert_eq!(PositionEncoding::from_kind(None), PositionEncoding::Utf16);
    }
}
