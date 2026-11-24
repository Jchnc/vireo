//! The expression under the pointer, which hovering a variable while stopped asks the
//! debugger for.

use std::ops::Range;

/// Whether `ch` can be part of a name in the languages that are debugged.
fn is_name(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// The expression at byte `column` of `line`: the name there, with the names of the fields it
/// is reached through before it, so that hovering `y` in `point.y` evaluates `point.y`. The
/// range is where it is in the line.
pub(crate) fn expression_at(line: &str, column: usize) -> Option<(Range<usize>, String)> {
    let column = column.min(line.len());
    let boundary = (0..=column).rev().find(|at| line.is_char_boundary(*at))?;
    let before = &line[..boundary];
    let after = &line[boundary..];
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, ch)| is_name(*ch))
        .last()
        .map_or(boundary, |(at, _)| at);
    let end = boundary
        + after
            .char_indices()
            .find(|(_, ch)| !is_name(*ch))
            .map_or(after.len(), |(at, _)| at);
    if start == end {
        return None;
    }
    let name = &line[start..end];
    // A number is a value of its own, with nothing to look up.
    if name.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let start = reach(line, start);
    Some((start..end, line[start..end].to_owned()))
}

/// Where the chain of fields that leads to the name at `start` begins.
fn reach(line: &str, start: usize) -> usize {
    let mut start = start;
    loop {
        let Some(dot) = line[..start].strip_suffix('.') else {
            return start;
        };
        let name_start = dot
            .char_indices()
            .rev()
            .take_while(|(_, ch)| is_name(*ch))
            .last()
            .map(|(at, _)| at);
        match name_start {
            Some(at) => start = at,
            None => return start,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: &str, column: usize) -> Option<String> {
        expression_at(line, column).map(|(_, text)| text)
    }

    #[test]
    fn the_name_under_the_pointer_is_the_expression() {
        let line = "    let total = count + offset;";

        assert_eq!(at(line, 9).as_deref(), Some("total"));
        assert_eq!(at(line, 13).as_deref(), Some("total"));
        assert_eq!(at(line, 20).as_deref(), Some("count"));
        assert_eq!(expression_at(line, 20), Some((16..21, "count".to_owned())));
    }

    #[test]
    fn a_field_is_reached_through_the_names_before_it() {
        let line = "self.items.len()";

        assert_eq!(at(line, 6).as_deref(), Some("self.items"));
        assert_eq!(at(line, 2).as_deref(), Some("self"));
        assert_eq!(at(line, 12).as_deref(), Some("self.items.len"));
    }

    #[test]
    fn spaces_punctuation_and_numbers_are_nothing_to_look_up() {
        assert_eq!(at("a + b", 2), None);
        assert_eq!(at("x = 42;", 5), None);
        assert_eq!(at("", 0), None);
        assert_eq!(at("f(1).g", 3), None);
    }

    #[test]
    fn multibyte_names_and_columns_inside_a_character_work() {
        let line = "let größe = 3;";

        assert_eq!(at(line, 6).as_deref(), Some("größe"));
        // Byte 7 is the middle of the `ö`.
        assert_eq!(at(line, 7).as_deref(), Some("größe"));
    }
}
