//! JSON as people write it by hand: with comments, trailing commas and a byte
//! order mark. Every user file of Vireo that is JSON is read through here.
//!
//! The helpers change nothing about where things are: a comment, a comma or a
//! byte order mark is replaced by spaces, so a byte offset or a line in the
//! cleaned text is the same in the text that was read. That keeps the places
//! an error or a squiggle points at right, and lets a file be edited in place.

use std::ops::Range;

/// `text` as plain JSON: comments, trailing commas and a byte order mark
/// replaced by spaces.
pub(crate) fn lenient_json(text: &str) -> String {
    blank_trailing_commas(&blank_comments(&blank_byte_order_mark(text)))
}

/// `text` with a leading byte order mark, which some editors write, replaced
/// by as many spaces.
fn blank_byte_order_mark(text: &str) -> String {
    match text.strip_prefix('\u{feff}') {
        Some(rest) => format!("{}{rest}", " ".repeat('\u{feff}'.len_utf8())),
        None => text.to_owned(),
    }
}

/// `text` with every comment replaced by spaces, so that offsets and
/// lines stay where they were.
pub(crate) fn blank_comments(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    let mut index = 0;
    let mut in_string = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if in_string {
            match byte {
                b'\\' => index += 1,
                b'"' => in_string = false,
                _ => {}
            }
            index += 1;
            continue;
        }
        let end = match (byte, bytes.get(index + 1)) {
            (b'"', _) => {
                in_string = true;
                None
            }
            (b'/', Some(b'/')) => Some(
                bytes[index..]
                    .iter()
                    .position(|&byte| byte == b'\n')
                    .map_or(bytes.len(), |newline| index + newline),
            ),
            (b'/', Some(b'*')) => Some(
                text[index + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |close| index + 2 + close + 2),
            ),
            _ => None,
        };
        if let Some(end) = end {
            for blank in &mut bytes[index..end] {
                if *blank != b'\n' {
                    *blank = b' ';
                }
            }
            index = end;
        } else {
            index += 1;
        }
    }
    // Only whole comments were overwritten, with ASCII.
    String::from_utf8(bytes).unwrap_or_default()
}

/// `text` without the commas before a closing bracket, as JSON has none.
pub(crate) fn blank_trailing_commas(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    for index in code_indices(&bytes) {
        if bytes[index] != b',' {
            continue;
        }
        let next = bytes[index + 1..]
            .iter()
            .find(|byte| !byte.is_ascii_whitespace());
        if matches!(next, Some(b']' | b'}')) {
            bytes[index] = b' ';
        }
    }
    String::from_utf8(bytes).unwrap_or_default()
}

/// Offsets of the bytes outside string literals.
pub(crate) fn code_indices(bytes: &[u8]) -> Vec<usize> {
    let mut indices = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
        } else if byte == b'"' {
            in_string = true;
        } else {
            indices.push(index);
        }
    }
    indices
}

/// The line and column, both counted from 1 in characters, of byte `offset`
/// in `text`.
pub(crate) fn line_and_column(text: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &text[..offset];
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count())
        + 1;
    (line, column)
}

/// The byte offset of `line` and `column` (both counted from 1, the column in
/// bytes as `serde_json` counts it) in `text`.
pub(crate) fn offset_of(text: &str, line: usize, column: usize) -> usize {
    let start: usize = text
        .split_inclusive('\n')
        .take(line.saturating_sub(1))
        .map(str::len)
        .sum();
    let mut at = (start + column.saturating_sub(1)).min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Removes the element at `span`, an object or a member of an object, from the
/// list or object of `text` it is in: with the comma that separates it from its
/// neighbour, and the line it was alone on, comment and all.
pub(crate) fn cut_element(text: &mut String, span: &Range<usize>) {
    let blanked = blank_comments(text);
    let bytes = blanked.as_bytes();
    let line_start = text[..span.start].rfind('\n').map_or(0, |at| at + 1);
    let indented = text[line_start..span.start].trim().is_empty();
    let line_end = |from: usize| text[from..].find('\n').map_or(text.len(), |at| from + at);
    // What is left of the line once the element is gone: a comment about it
    // goes with it.
    let alone = |from: usize| indented && blanked[from..line_end(from)].trim().is_empty();
    let next = (span.end..bytes.len()).find(|&at| !bytes[at].is_ascii_whitespace());
    let range = match next {
        Some(comma) if bytes[comma] == b',' => {
            let end = comma + 1;
            if alone(end) {
                line_start..(line_end(end) + 1).min(text.len())
            } else {
                // The space after the comma goes with it.
                let spaces = bytes[end..]
                    .iter()
                    .take_while(|&&byte| byte == b' ' || byte == b'\t')
                    .count();
                span.start..end + spaces
            }
        }
        _ => {
            let previous = (0..span.start)
                .rev()
                .find(|&at| !bytes[at].is_ascii_whitespace());
            match previous {
                Some(comma) if bytes[comma] == b',' => comma..span.end,
                _ if alone(span.end) => line_start..(line_end(span.end) + 1).min(text.len()),
                _ => span.clone(),
            }
        }
    };
    text.replace_range(range, "");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_commas_and_the_mark_are_blanked_where_they_stand() {
        let text = "\u{feff}// a\n{ \"x\": [1, 2,], /* b */ \"y\": \"//\", }\n";
        let clean = lenient_json(text);
        assert_eq!(clean.len(), text.len());
        assert_eq!(clean.matches('\n').count(), text.matches('\n').count());
        let value: serde_json::Value = serde_json::from_str(&clean).expect("plain json");
        assert_eq!(value["x"], serde_json::json!([1, 2]));
        assert_eq!(value["y"], "//");
    }

    #[test]
    fn locations_are_counted_in_characters_and_offsets_in_bytes() {
        assert_eq!(line_and_column("ab\ncd", 4), (2, 2));
        assert_eq!(line_and_column("é\nxé", 5), (2, 2));
        assert_eq!(line_and_column("é", 1), (1, 1));
        assert_eq!(offset_of("ab\ncd", 2, 2), 4);
        assert_eq!(offset_of("é\nxé", 2, 2), 4);
        assert_eq!(offset_of("ab", 9, 9), 2);
    }

    #[test]
    fn cutting_an_element_takes_its_comma_and_its_line() {
        let mut text = "[\n  1, // one\n  2,\n  3\n]".to_owned();
        cut_element(&mut text, &(4..5));
        assert_eq!(text, "[\n  2,\n  3\n]");
        let mut last = "[\n  1,\n  2\n]".to_owned();
        cut_element(&mut last, &(9..10));
        assert_eq!(last, "[\n  1\n]");
        let mut inline = "[1, 2, 3]".to_owned();
        cut_element(&mut inline, &(4..5));
        assert_eq!(inline, "[1, 3]");
    }
}
