//! Where a problem a task reported lands in the text of an open file.

use std::ops::Range;

use vireo_editor_core::{Buffer, Point};

/// The byte offset of the one-based `line` and `column` (counted in
/// characters). A column past the end of the line is its end. `None` when
/// the file has no such line.
pub(crate) fn offset(buffer: &Buffer, line: u32, column: u32) -> Option<usize> {
    let row = usize::try_from(line.checked_sub(1)?).ok()?;
    if row >= buffer.line_count() {
        return None;
    }
    let text = buffer.line(row).to_string();
    let text = text.trim_end_matches(['\n', '\r']);
    let wanted = usize::try_from(column.saturating_sub(1)).ok()?;
    let byte = text
        .char_indices()
        .nth(wanted)
        .map_or(text.len(), |(byte, _)| byte);
    Some(buffer.point_to_offset(Point { row, column: byte }))
}

/// The bytes to underline for a problem at the one-based `line` and
/// `column` (counted in characters). The span ends just before
/// `end_column` when the tool gave one, otherwise it covers the word at the
/// place, or the one character there. `None` when the file has no such line.
pub(crate) fn underline(
    buffer: &Buffer,
    line: u32,
    column: u32,
    end_column: Option<u32>,
) -> Option<Range<usize>> {
    let row = usize::try_from(line.checked_sub(1)?).ok()?;
    if row >= buffer.line_count() {
        return None;
    }
    let text = buffer.line(row).to_string();
    let text = text.trim_end_matches(['\n', '\r']);
    let start = usize::try_from(column.saturating_sub(1)).ok()?;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let byte = |index: usize| chars.get(index).map_or(text.len(), |(byte, _)| *byte);
    let end = if let Some(end) = end_column {
        usize::try_from(end.saturating_sub(1)).ok()?.max(start + 1)
    } else {
        let word = chars[start.min(chars.len())..]
            .iter()
            .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
            .count();
        start + word.max(1)
    };
    Some(
        buffer.point_to_offset(Point {
            row,
            column: byte(start),
        })..buffer.point_to_offset(Point {
            row,
            column: byte(end),
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(buffer: &Buffer, range: Range<usize>) -> String {
        buffer.slice(range).to_string()
    }

    #[test]
    fn an_offset_counts_characters_and_stops_at_the_end_of_the_line() {
        let buffer = Buffer::new("let s = \"héllo\"; foo();\nnext\n");

        let at = offset(&buffer, 1, 18).expect("an offset");
        assert_eq!(text(&buffer, at..at + 3), "foo");
        let end = offset(&buffer, 1, 99).expect("an offset");
        assert_eq!(end, "let s = \"héllo\"; foo();".len());
        assert_eq!(offset(&buffer, 2, 1), Some(end + 1));
        assert_eq!(offset(&buffer, 9, 1), None);
        assert_eq!(offset(&buffer, 0, 1), None);
    }

    #[test]
    fn a_span_with_an_end_covers_exactly_that() {
        let buffer = Buffer::new("fn main() {\n    let n: u32 = \"four\";\n}\n");

        let range = underline(&buffer, 2, 18, Some(24)).expect("a range");

        assert_eq!(text(&buffer, range), "\"four\"");
    }

    #[test]
    fn without_an_end_the_word_at_the_place_is_underlined() {
        let buffer = Buffer::new("let total = missing_function(3);\n");

        let range = underline(&buffer, 1, 13, None).expect("a range");

        assert_eq!(text(&buffer, range), "missing_function");
    }

    #[test]
    fn where_no_word_starts_one_character_is_underlined() {
        let buffer = Buffer::new("a + (b);\n");

        assert_eq!(
            text(&buffer, underline(&buffer, 1, 3, None).expect("a range")),
            "+"
        );
        // Past the end of the line, the last position.
        let end = underline(&buffer, 1, 40, None).expect("a range");
        assert_eq!(end.start, end.end);
    }

    #[test]
    fn columns_count_characters_not_bytes() {
        let buffer = Buffer::new("let s = \"héllo wörld\"; foo();\n");

        let range = underline(&buffer, 1, 24, None).expect("a range");

        assert_eq!(text(&buffer, range), "foo");
    }

    #[test]
    fn an_end_before_the_start_still_marks_a_character() {
        let buffer = Buffer::new("abc def\n");

        let range = underline(&buffer, 1, 5, Some(2)).expect("a range");

        assert_eq!(text(&buffer, range), "d");
    }

    #[test]
    fn later_lines_start_after_the_earlier_ones() {
        let buffer = Buffer::new("one\ntwo\r\nthree\n");

        let range = underline(&buffer, 3, 1, None).expect("a range");

        assert_eq!(text(&buffer, range), "three");
    }

    #[test]
    fn lines_the_file_does_not_have_give_nothing() {
        let buffer = Buffer::new("one\n");

        assert_eq!(underline(&buffer, 0, 1, None), None);
        assert_eq!(underline(&buffer, 9, 1, None), None);
    }
}
