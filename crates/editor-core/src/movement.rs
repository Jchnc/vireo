//! Pure cursor movement over a rope. Offsets are byte offsets on character boundaries.

use std::borrow::Cow;
use std::ops::Range;

use ropey::Rope;
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete, UnicodeSegmentation};
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Whitespace,
    Word,
    Punctuation,
    Newline,
}

/// The class of `c`; `extra` are characters that count as part of a word besides letters, digits
/// and `_`, such as the `-` of an identifier in a configuration language.
fn classify(c: char, extra: &[char]) -> CharClass {
    if c == '\n' {
        CharClass::Newline
    } else if c.is_whitespace() {
        CharClass::Whitespace
    } else if c.is_alphanumeric() || c == '_' || extra.contains(&c) {
        CharClass::Word
    } else {
        CharClass::Punctuation
    }
}

fn provide_context(rope: &Rope, cursor: &mut GraphemeCursor, needed_before: usize) {
    let (chunk, chunk_start, _, _) = rope.chunk_at_byte(needed_before - 1);
    cursor.provide_context(chunk, chunk_start);
}

/// Start of the extended grapheme cluster that ends at or before `offset`.
pub fn prev_grapheme(rope: &Rope, offset: usize) -> usize {
    if offset == 0 {
        return 0;
    }
    let mut cursor = GraphemeCursor::new(offset, rope.len_bytes(), true);
    let (mut chunk, mut chunk_start, _, _) = rope.chunk_at_byte(offset);
    loop {
        match cursor.prev_boundary(chunk, chunk_start) {
            Ok(boundary) => return boundary.unwrap_or(0),
            Err(GraphemeIncomplete::PrevChunk) => {
                (chunk, chunk_start, _, _) = rope.chunk_at_byte(chunk_start - 1);
            }
            Err(GraphemeIncomplete::PreContext(n)) => provide_context(rope, &mut cursor, n),
            Err(_) => unreachable!("offset is in range and on a character boundary"),
        }
    }
}

/// End of the extended grapheme cluster that starts at or after `offset`.
pub fn next_grapheme(rope: &Rope, offset: usize) -> usize {
    let len = rope.len_bytes();
    if offset >= len {
        return len;
    }
    let mut cursor = GraphemeCursor::new(offset, len, true);
    let (mut chunk, mut chunk_start, _, _) = rope.chunk_at_byte(offset);
    loop {
        match cursor.next_boundary(chunk, chunk_start) {
            Ok(boundary) => return boundary.unwrap_or(len),
            Err(GraphemeIncomplete::NextChunk) => {
                (chunk, chunk_start, _, _) = rope.chunk_at_byte(chunk_start + chunk.len());
            }
            Err(GraphemeIncomplete::PreContext(n)) => provide_context(rope, &mut cursor, n),
            Err(_) => unreachable!("offset is in range and on a character boundary"),
        }
    }
}

/// Start of the previous word.
///
/// Skips whitespace, then a run of word characters or of punctuation. A line
/// break is a stop of its own: whitespace before it stops at the line start,
/// and at a line start the motion crosses to the end of the previous line.
pub fn prev_word_start(rope: &Rope, offset: usize) -> usize {
    prev_word_start_with(rope, offset, &[])
}

/// [`prev_word_start`] with `extra` as characters that belong to words.
pub fn prev_word_start_with(rope: &Rope, offset: usize, extra: &[char]) -> usize {
    let class_before = |pos: usize| {
        pos.checked_sub(1)
            .and_then(|p| rope.get_char(p))
            .map(|c| classify(c, extra))
    };
    let mut pos = rope.byte_to_char(offset);
    let mut skipped = false;
    while class_before(pos) == Some(CharClass::Whitespace) {
        pos -= 1;
        skipped = true;
    }
    match class_before(pos) {
        None => {}
        Some(CharClass::Newline) => {
            if !skipped {
                pos -= 1;
            }
        }
        Some(class) => {
            while class_before(pos) == Some(class) {
                pos -= 1;
            }
        }
    }
    rope.char_to_byte(pos)
}

/// End of the next word; the mirror of [`prev_word_start`].
pub fn next_word_end(rope: &Rope, offset: usize) -> usize {
    next_word_end_with(rope, offset, &[])
}

/// [`next_word_end`] with `extra` as characters that belong to words.
pub fn next_word_end_with(rope: &Rope, offset: usize, extra: &[char]) -> usize {
    let class_after = |pos: usize| rope.get_char(pos).map(|c| classify(c, extra));
    let mut pos = rope.byte_to_char(offset);
    let mut skipped = false;
    while class_after(pos) == Some(CharClass::Whitespace) {
        pos += 1;
        skipped = true;
    }
    match class_after(pos) {
        None => {}
        Some(CharClass::Newline) => {
            if !skipped {
                pos += 1;
            }
        }
        Some(class) => {
            while class_after(pos) == Some(class) {
                pos += 1;
            }
        }
    }
    rope.char_to_byte(pos)
}

#[cfg(test)]
pub(crate) fn word_range(rope: &Rope, offset: usize) -> Range<usize> {
    word_range_with(rope, offset, &[])
}

/// The run of same-class characters around `offset`; empty on an empty line. `extra` are
/// characters that belong to words besides letters, digits and `_`.
///
/// At a line end the run before the cursor is used, so double-clicking just
/// past a word selects it.
pub(crate) fn word_range_with(rope: &Rope, offset: usize, extra: &[char]) -> Range<usize> {
    let pos = rope.byte_to_char(offset);
    let class_at = |p: usize| rope.get_char(p).map(|c| classify(c, extra));
    let class = match (class_at(pos), pos.checked_sub(1).and_then(class_at)) {
        (Some(c), _) | (_, Some(c)) if c != CharClass::Newline => c,
        _ => return offset..offset,
    };
    let mut start = pos;
    while start > 0 && class_at(start - 1) == Some(class) {
        start -= 1;
    }
    let mut end = pos;
    while class_at(end) == Some(class) {
        end += 1;
    }
    rope.char_to_byte(start)..rope.char_to_byte(end)
}

/// The word at `offset`, or the one it is just past the end of. `extra` are characters that
/// belong to words besides letters, digits and `_`.
pub(crate) fn word_at_with(rope: &Rope, offset: usize, extra: &[char]) -> Option<Range<usize>> {
    let is_word = |word: &Range<usize>| {
        rope.get_char(rope.byte_to_char(word.start))
            .is_some_and(|c| classify(c, extra) == CharClass::Word)
    };
    let word = word_range_with(rope, offset, extra);
    if is_word(&word) {
        return Some(word);
    }
    let before = word_range_with(rope, prev_grapheme(rope, offset), extra);
    (offset > 0 && is_word(&before)).then_some(before)
}

/// The word `range` lies in, when it does not cover all of it already.
pub(crate) fn word_around_with(
    rope: &Rope,
    range: &Range<usize>,
    extra: &[char],
) -> Option<Range<usize>> {
    word_at_with(rope, range.start, extra)
        .filter(|word| range.end <= word.end && word != range)
        .filter(|word| word.start <= range.start)
}

/// Offset of the start of the line containing `offset`.
pub fn line_start(rope: &Rope, offset: usize) -> usize {
    rope.line_to_byte(rope.byte_to_line(offset))
}

/// Offset just before the `\n` ending the line containing `offset`.
pub fn line_end(rope: &Rope, offset: usize) -> usize {
    let line = rope.byte_to_line(offset);
    if line + 1 < rope.len_lines() {
        rope.line_to_byte(line + 1) - 1
    } else {
        rope.len_bytes()
    }
}

/// First non-whitespace character of the line, or the line start when already there.
pub fn smart_home(rope: &Rope, offset: usize) -> usize {
    let start = line_start(rope, offset);
    let text = Cow::from(rope.byte_slice(start..line_end(rope, offset)));
    let indent = start
        + text
            .find(|c: char| !c.is_whitespace())
            .unwrap_or(text.len());
    if offset == indent { start } else { indent }
}

/// Offset of the start of the document.
pub fn document_start() -> usize {
    0
}

/// Offset of the end of the document.
pub fn document_end(rope: &Rope) -> usize {
    rope.len_bytes()
}

fn advance_column(column: usize, grapheme: &str, tab_width: usize) -> usize {
    if grapheme == "\t" {
        column + tab_width - column % tab_width
    } else {
        column + grapheme.width()
    }
}

/// Display column of `offset` within its line.
///
/// Tabs advance to the next multiple of `tab_width`; wide characters take two
/// columns and combining sequences are measured as one grapheme.
pub fn display_column(rope: &Rope, offset: usize, tab_width: usize) -> usize {
    let tab_width = tab_width.max(1);
    let text = Cow::from(rope.byte_slice(line_start(rope, offset)..offset));
    text.graphemes(true)
        .fold(0, |column, g| advance_column(column, g, tab_width))
}

/// Offset in line `row` at display `column`, clamped to the line end.
///
/// A grapheme that straddles `column` is not entered, so the result is the
/// closest boundary at or before it.
pub fn offset_at_display_column(rope: &Rope, row: usize, column: usize, tab_width: usize) -> usize {
    let tab_width = tab_width.max(1);
    let start = rope.line_to_byte(row.min(rope.len_lines() - 1));
    let text = Cow::from(rope.byte_slice(start..line_end(rope, start)));
    let mut current = 0;
    for (index, grapheme) in text.grapheme_indices(true) {
        let next = advance_column(current, grapheme, tab_width);
        if next > column {
            return start + index;
        }
        current = next;
    }
    start + text.len()
}

/// Moves one line up keeping the goal column; returns the new offset and goal.
///
/// From the first line the cursor goes to the document start.
pub fn move_up(
    rope: &Rope,
    offset: usize,
    goal: Option<usize>,
    tab_width: usize,
) -> (usize, usize) {
    let goal = goal.unwrap_or_else(|| display_column(rope, offset, tab_width));
    let line = rope.byte_to_line(offset);
    if line == 0 {
        return (document_start(), goal);
    }
    (
        offset_at_display_column(rope, line - 1, goal, tab_width),
        goal,
    )
}

/// Moves one line down keeping the goal column; returns the new offset and goal.
///
/// From the last line the cursor goes to the document end.
pub fn move_down(
    rope: &Rope,
    offset: usize,
    goal: Option<usize>,
    tab_width: usize,
) -> (usize, usize) {
    let goal = goal.unwrap_or_else(|| display_column(rope, offset, tab_width));
    let line = rope.byte_to_line(offset);
    if line + 1 >= rope.len_lines() {
        return (document_end(rope), goal);
    }
    (
        offset_at_display_column(rope, line + 1, goal, tab_width),
        goal,
    )
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn rope(text: &str) -> Rope {
        Rope::from_str(text)
    }

    #[test]
    fn grapheme_steps_over_multibyte_and_combining() {
        let r = rope("aé日e\u{301}b");
        assert_eq!(next_grapheme(&r, 0), 1);
        assert_eq!(next_grapheme(&r, 1), 3);
        assert_eq!(next_grapheme(&r, 3), 6);
        assert_eq!(next_grapheme(&r, 6), 9);
        assert_eq!(next_grapheme(&r, 9), 10);
        assert_eq!(next_grapheme(&r, 10), 10);
        assert_eq!(prev_grapheme(&r, 10), 9);
        assert_eq!(prev_grapheme(&r, 9), 6);
        assert_eq!(prev_grapheme(&r, 6), 3);
        assert_eq!(prev_grapheme(&r, 0), 0);
    }

    #[test]
    fn grapheme_treats_zwj_and_flags_as_one_step() {
        let family = "👨\u{200d}👩\u{200d}👧";
        let flags = "🇫🇷🇩🇪";
        let r = rope(&format!("{family}{flags}x"));
        let fl = family.len();
        assert_eq!(next_grapheme(&r, 0), fl);
        assert_eq!(next_grapheme(&r, fl), fl + 8);
        assert_eq!(next_grapheme(&r, fl + 8), fl + 16);
        assert_eq!(prev_grapheme(&r, fl), 0);
        assert_eq!(prev_grapheme(&r, fl + 16), fl + 8);
        assert_eq!(prev_grapheme(&r, fl + 8), fl);
    }

    #[test]
    fn grapheme_steps_agree_with_segmentation_across_chunks() {
        let unit = format!("{}é🇫🇷e\u{301}", "👨\u{200d}👩\u{200d}👧");
        let text = unit.repeat(400);
        assert!(text.len() > 8 * 1024);
        let r = rope(&text);
        let expected: Vec<usize> = text
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain([text.len()])
            .collect();

        let mut forward = vec![0];
        while *forward.last().unwrap() < text.len() {
            forward.push(next_grapheme(&r, *forward.last().unwrap()));
        }
        assert_eq!(forward, expected);

        let mut backward = vec![text.len()];
        while *backward.last().unwrap() > 0 {
            backward.push(prev_grapheme(&r, *backward.last().unwrap()));
        }
        backward.reverse();
        assert_eq!(backward, expected);
    }

    #[test]
    fn word_motions_on_mixed_punctuation() {
        let r = rope("foo_bar.baz(  qux)\nnext");
        let mut pos = 0;
        for end in [7, 8, 11, 12, 17, 18, 19, 23] {
            pos = next_word_end(&r, pos);
            assert_eq!(pos, end);
        }
        assert_eq!(next_word_end(&r, 23), 23);
        let mut pos = 23;
        for start in [19, 18, 17, 14, 11, 8, 7, 0] {
            pos = prev_word_start(&r, pos);
            assert_eq!(pos, start);
        }
        assert_eq!(prev_word_start(&r, 0), 0);
    }

    #[test]
    fn word_motion_stops_at_line_boundaries() {
        let r = rope("ab  \n  cd");
        assert_eq!(next_word_end(&r, 0), 2);
        assert_eq!(next_word_end(&r, 2), 4);
        assert_eq!(next_word_end(&r, 4), 5);
        assert_eq!(next_word_end(&r, 5), 9);
        assert_eq!(prev_word_start(&r, 9), 7);
        assert_eq!(prev_word_start(&r, 7), 5);
        assert_eq!(prev_word_start(&r, 5), 4);
        assert_eq!(prev_word_start(&r, 4), 0);
    }

    #[test]
    fn word_motion_handles_unicode_words() {
        let r = rope("héllo wörld");
        assert_eq!(next_word_end(&r, 0), 6);
        assert_eq!(prev_word_start(&r, r.len_bytes()), 7);
    }

    #[test]
    fn word_range_selects_run_around_offset() {
        let r = rope("foo bar\n\nx");
        assert_eq!(word_range(&r, 1), 0..3);
        assert_eq!(word_range(&r, 3), 3..4);
        assert_eq!(word_range(&r, 4), 4..7);
        assert_eq!(word_range(&r, 7), 4..7);
        assert_eq!(word_range(&r, 8), 8..8);
        assert_eq!(word_range(&r, 10), 9..10);
        assert_eq!(word_range(&r, 0), 0..3);
    }

    #[test]
    fn line_boundaries() {
        let r = rope("ab\ncd\n");
        assert_eq!((line_start(&r, 1), line_end(&r, 1)), (0, 2));
        assert_eq!((line_start(&r, 2), line_end(&r, 2)), (0, 2));
        assert_eq!((line_start(&r, 3), line_end(&r, 3)), (3, 5));
        assert_eq!((line_start(&r, 6), line_end(&r, 6)), (6, 6));
        assert_eq!(document_start(), 0);
        assert_eq!(document_end(&r), 6);
    }

    #[test]
    fn smart_home_toggles_between_indent_and_line_start() {
        let r = rope("a\n  \tfoo bar\n   ");
        assert_eq!(smart_home(&r, 10), 5);
        assert_eq!(smart_home(&r, 5), 2);
        assert_eq!(smart_home(&r, 2), 5);
        assert_eq!(smart_home(&r, 8), 5);
        assert_eq!(smart_home(&r, 16), 13);
        assert_eq!(smart_home(&r, 13), 16);
    }

    #[test]
    fn display_columns_account_for_tabs_and_width() {
        let r = rope("a\tb日c\né\u{301}x");
        assert_eq!(display_column(&r, 0, 4), 0);
        assert_eq!(display_column(&r, 1, 4), 1);
        assert_eq!(display_column(&r, 2, 4), 4);
        assert_eq!(display_column(&r, 3, 4), 5);
        assert_eq!(display_column(&r, 6, 4), 7);
        assert_eq!(display_column(&r, 7, 4), 8);
        assert_eq!(display_column(&r, 3, 8), 9);
        assert_eq!(display_column(&r, 12, 4), 1);
        assert_eq!(display_column(&r, 13, 4), 2);
    }

    #[test]
    fn offset_at_display_column_never_splits_graphemes() {
        let r = rope("a\tb日c\nxy");
        assert_eq!(offset_at_display_column(&r, 0, 0, 4), 0);
        assert_eq!(offset_at_display_column(&r, 0, 2, 4), 1);
        assert_eq!(offset_at_display_column(&r, 0, 4, 4), 2);
        assert_eq!(offset_at_display_column(&r, 0, 5, 4), 3);
        assert_eq!(offset_at_display_column(&r, 0, 6, 4), 3);
        assert_eq!(offset_at_display_column(&r, 0, 7, 4), 6);
        assert_eq!(offset_at_display_column(&r, 0, 99, 4), 7);
        assert_eq!(offset_at_display_column(&r, 1, 1, 4), 9);
        assert_eq!(offset_at_display_column(&r, 1, 99, 4), 10);
        assert_eq!(offset_at_display_column(&r, 99, 0, 4), 8);
        let combining = rope("e\u{301}x");
        assert_eq!(offset_at_display_column(&combining, 0, 1, 4), 3);
    }

    #[test]
    fn vertical_moves_keep_goal_across_short_line() {
        let r = rope("abcdef\nx\nabcdef");
        let (offset, goal) = move_down(&r, 5, None, 4);
        assert_eq!((offset, goal), (8, 5));
        let (offset, goal) = move_down(&r, offset, Some(goal), 4);
        assert_eq!((offset, goal), (14, 5));
        let (offset, goal) = move_up(&r, offset, Some(goal), 4);
        assert_eq!((offset, goal), (8, 5));
        let (offset, goal) = move_up(&r, offset, Some(goal), 4);
        assert_eq!((offset, goal), (5, 5));
    }

    #[test]
    fn vertical_moves_hit_document_edges() {
        let r = rope("abc\ndef");
        assert_eq!(move_up(&r, 2, None, 4), (0, 2));
        assert_eq!(move_down(&r, 5, None, 4), (7, 1));
        let empty = rope("");
        assert_eq!(move_up(&empty, 0, None, 4), (0, 0));
        assert_eq!(move_down(&empty, 0, None, 4), (0, 0));
    }

    #[test]
    fn vertical_moves_through_wide_characters() {
        let r = rope("日本語\nabcdef");
        assert_eq!(move_down(&r, 3, None, 4), (12, 2));
        assert_eq!(move_up(&r, 12, None, 4), (3, 2));
        assert_eq!(move_up(&r, 13, None, 4), (3, 3));
    }

    fn mixed_text() -> impl Strategy<Value = String> {
        let piece = prop_oneof![
            "[a-zA-Z0-9_ ]{1,6}",
            Just("\n".to_owned()),
            Just("\t".to_owned()),
            Just("é".to_owned()),
            Just("日本".to_owned()),
            Just("e\u{301}".to_owned()),
            Just("👨\u{200d}👩\u{200d}👧".to_owned()),
            Just("🇫🇷".to_owned()),
            Just(".,;(".to_owned()),
        ];
        proptest::collection::vec(piece, 1500..2500).prop_map(|p| p.concat())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(24))]

        #[test]
        fn motions_return_boundaries_in_range(
            text in mixed_text(),
            picks in proptest::collection::vec(any::<prop::sample::Index>(), 8),
            tab_width in 1usize..9,
            goal in proptest::option::of(0usize..40),
        ) {
            prop_assume!(text.len() > 4096);
            let r = rope(&text);
            let chars = r.len_chars() + 1;
            for pick in picks {
                let offset = r.char_to_byte(pick.index(chars));
                let row = r.byte_to_line(offset);
                let column = display_column(&r, offset, tab_width);
                let results = [
                    prev_grapheme(&r, offset),
                    next_grapheme(&r, offset),
                    prev_word_start(&r, offset),
                    next_word_end(&r, offset),
                    line_start(&r, offset),
                    line_end(&r, offset),
                    smart_home(&r, offset),
                    move_up(&r, offset, goal, tab_width).0,
                    move_down(&r, offset, goal, tab_width).0,
                    offset_at_display_column(&r, row, column, tab_width),
                    word_range(&r, offset).start,
                    word_range(&r, offset).end,
                ];
                for result in results {
                    prop_assert!(result <= r.len_bytes());
                    prop_assert!(text.is_char_boundary(result));
                }
                prop_assert!(prev_grapheme(&r, offset) <= offset);
                prop_assert!(next_grapheme(&r, offset) >= offset);
                prop_assert!(prev_word_start(&r, offset) <= offset);
                prop_assert!(next_word_end(&r, offset) >= offset);
            }
        }
    }
}
