//! Commands that rewrite the text under the selections: joining and sorting lines,
//! changing case, trimming whitespace and commenting out a block.

use std::cmp::Ordering;
use std::ops::Range;

use ropey::Rope;

use super::Editor;
use crate::buffer::Edit;
use crate::movement::{self, line_end, line_start};
use crate::selection::Selection;

/// How [`Editor::transform_case`] changes letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    /// Every letter in capitals.
    Upper,
    /// Every letter in small letters.
    Lower,
    /// The first letter of each word in a capital, the others in small letters.
    Title,
}

impl Case {
    fn apply(self, text: &str) -> String {
        match self {
            Self::Upper => text.to_uppercase(),
            Self::Lower => text.to_lowercase(),
            Self::Title => title_case(text),
        }
    }
}

/// `text` with the first letter of each word in a capital and the rest in small
/// letters. An apostrophe inside a word does not start another.
fn title_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut starts_word = true;
    for c in text.chars() {
        if c.is_alphanumeric() {
            if starts_word {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            starts_word = false;
        } else {
            out.push(c);
            starts_word |= !matches!(c, '\'' | '\u{2019}');
        }
    }
    out
}

/// Where a selection is after its text was replaced.
enum Placed {
    /// The new text is selected.
    Text,
    /// A cursor, this far into the new text.
    Cursor(usize),
    /// This part of the new text is selected.
    Within(Range<usize>),
}

/// Some text replaced by other text, and where the selections that were in it go.
struct Swap {
    range: Range<usize>,
    text: String,
    placed: Placed,
}

impl Swap {
    fn new(range: Range<usize>, text: String, placed: Placed) -> Self {
        Self {
            range,
            text,
            placed,
        }
    }

    /// Whether a selection over `range` was in the text replaced.
    fn holds(&self, range: &Range<usize>) -> bool {
        self.range.start <= range.start && range.end <= self.range.end
    }

    /// How many bytes longer the new text is than the old.
    fn growth(&self) -> isize {
        let len = |len: usize| isize::try_from(len).unwrap_or_default();
        len(self.text.len()) - len(self.range.len())
    }
}

impl Editor {
    /// Changes the letters of the selected text to `case`; a cursor changes the word it
    /// is in.
    pub fn transform_case(&mut self, case: Case) {
        let guard = self.shared.rope();
        let swaps = self
            .selections
            .iter()
            .filter_map(|selection| {
                let range = selection.range();
                let target = if range.is_empty() {
                    movement::word_at_with(&guard, range.start, &self.settings.typing.word_chars)?
                } else {
                    range.clone()
                };
                let text = case.apply(&guard.byte_slice(target.clone()).to_string());
                let placed = if range.is_empty() {
                    Placed::Cursor(range.start - target.start)
                } else {
                    Placed::Text
                };
                Some(Swap::new(target, text, placed))
            })
            .collect();
        drop(guard);
        self.swap_text(swaps);
    }

    /// Puts the lines that are selected, two or more of them, in order. Lines are
    /// compared without regard to case, and by case where they are otherwise equal.
    pub fn sort_lines(&mut self, descending: bool) {
        let guard = self.shared.rope();
        let swaps = self
            .line_blocks()
            .into_iter()
            .filter(|(first, last)| last > first)
            .map(|(first, last)| {
                let start = guard.line_to_byte(first);
                let range = start..line_end(&guard, guard.line_to_byte(last));
                let text = guard.byte_slice(range.clone()).to_string();
                let mut lines: Vec<&str> = text.split('\n').collect();
                lines.sort_by(|a, b| {
                    let order = compare_lines(a, b);
                    if descending { order.reverse() } else { order }
                });
                Swap::new(range, lines.join("\n"), Placed::Text)
            })
            .collect();
        drop(guard);
        self.swap_text(swaps);
    }

    /// Joins each selected line with the next, or all the lines of a selection that
    /// spans several, into one. The indentation of a line that is joined goes, and so
    /// does the whitespace at the end of the line before it; a single space is left
    /// between them, except before a closing parenthesis. Cursors are left where the
    /// lines were joined.
    pub fn join_lines(&mut self) {
        let guard = self.shared.rope();
        let rows = guard.len_lines();
        let mut spans: Vec<(usize, usize)> = self
            .selections
            .iter()
            .map(|selection| {
                let range = selection.range();
                let first = guard.byte_to_line(range.start);
                let mut last = guard.byte_to_line(range.end);
                if last > first && range.end == guard.line_to_byte(last) {
                    last -= 1;
                }
                (first, last.max(first + 1))
            })
            .filter(|(_, last)| *last < rows)
            .collect();
        spans.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (first, last) in spans {
            match merged.last_mut() {
                Some((_, end)) if first <= *end => *end = (*end).max(last),
                _ => merged.push((first, last)),
            }
        }
        let line = |row: usize| {
            let from = guard.line_to_byte(row);
            guard.byte_slice(from..line_end(&guard, from)).to_string()
        };
        let swaps = merged
            .into_iter()
            .map(|(first, last)| {
                let head = line(first);
                let kept = head.trim_end_matches([' ', '\t']).len();
                let mut joined = String::new();
                for row in first + 1..=last {
                    let text = line(row);
                    let piece = text.trim_matches([' ', '\t']);
                    if piece.is_empty() {
                        continue;
                    }
                    if (kept > 0 || !joined.is_empty()) && !piece.starts_with(')') {
                        joined.push(' ');
                    }
                    joined.push_str(piece);
                }
                let start = guard.line_to_byte(first) + kept;
                let end = line_end(&guard, guard.line_to_byte(last));
                Swap::new(start..end, joined, Placed::Cursor(0))
            })
            .collect();
        drop(guard);
        self.swap_text(swaps);
    }

    /// Removes the spaces and tabs at the ends of the lines, wherever they are in the
    /// text. Returns whether any line had them.
    pub fn trim_trailing_whitespace(&mut self) -> bool {
        self.prepare_for_save(true, false)
    }

    /// Wraps what is selected in a block comment made of `open` and `close`, or takes
    /// the comment off it. A cursor takes the text of its line, without its indentation.
    pub fn toggle_block_comment(&mut self, open: &str, close: &str) {
        let guard = self.shared.rope();
        let swaps = self
            .selections
            .iter()
            .map(|selection| {
                let range = selection.range();
                let cursor = range.is_empty();
                let whole = if cursor {
                    line_start(&guard, range.start)..line_end(&guard, range.start)
                } else {
                    range.clone()
                };
                let text = guard.byte_slice(whole.clone()).to_string();
                let body_start = whole.start + text.len() - text.trim_start().len();
                let body_end = whole.end - (text.len() - text.trim_end().len());
                let body = body_start..body_end.max(body_start);
                let body_text = guard.byte_slice(body.clone()).to_string();
                if let Some((outer, inner)) = commented(&guard, &body, open, close) {
                    let placed = if cursor {
                        Placed::Cursor(inner.len())
                    } else {
                        Placed::Within(0..inner.len())
                    };
                    return Swap::new(outer, inner, placed);
                }
                let shift = open.len() + 1;
                let placed = if cursor {
                    let into = range.start.saturating_sub(body.start).min(body_text.len());
                    Placed::Cursor(shift + into)
                } else {
                    Placed::Within(shift..shift + body_text.len())
                };
                Swap::new(body, format!("{open} {body_text} {close}"), placed)
            })
            .collect();
        drop(guard);
        self.swap_text(swaps);
    }

    /// Replaces the text of each swap and puts the selections that were in it where the
    /// swap says. Selections elsewhere stay on their text. A swap that overlaps the one
    /// before it is left out. Nothing happens when no swap changes the text.
    fn swap_text(&mut self, mut swaps: Vec<Swap>) {
        swaps.sort_by_key(|swap| (swap.range.start, swap.range.end));
        let mut floor = 0;
        swaps.retain(|swap| {
            let apart = swap.range.start >= floor;
            floor = floor.max(swap.range.end);
            apart
        });
        let guard = self.shared.rope();
        let edits: Vec<Edit> = swaps
            .iter()
            .filter(|swap| guard.byte_slice(swap.range.clone()) != swap.text.as_str())
            .map(|swap| Edit {
                range: swap.range.clone(),
                text: swap.text.clone(),
            })
            .collect();
        drop(guard);
        if edits.is_empty() {
            return;
        }
        let before: Vec<Selection> = self.selections.iter().copied().collect();
        let newest = self.selections.newest_index();
        if self.apply(edits, true).is_none() {
            return;
        }
        // How far the swaps before each one moved it; the last entry is for the text after all.
        let mut moved = vec![0_isize];
        for swap in &swaps {
            moved.push(moved[moved.len() - 1] + swap.growth());
        }
        let shifted = |offset: usize| {
            let done = swaps.partition_point(|swap| swap.range.end <= offset);
            offset.saturating_add_signed(moved[done])
        };
        let mut items = Vec::with_capacity(before.len());
        let mut placed = vec![false; swaps.len()];
        let mut newest_item = 0;
        for (index, selection) in before.iter().enumerate() {
            let range = selection.range();
            let item = match swaps.iter().position(|swap| swap.holds(&range)) {
                Some(at) if placed[at] => None,
                Some(at) => {
                    placed[at] = true;
                    let start = swaps[at].range.start.saturating_add_signed(moved[at]);
                    Some(self.placed_selection(&swaps[at], start, selection.is_reversed()))
                }
                None => Some(Selection::new(
                    shifted(selection.anchor),
                    shifted(selection.head),
                )),
            };
            if let Some(item) = item {
                items.push(item);
            }
            if index == newest {
                newest_item = items.len().saturating_sub(1);
            }
        }
        self.set_keeping_newest(items, newest_item);
    }

    /// The selection `swap` leaves, with its text now at `start`.
    fn placed_selection(&self, swap: &Swap, start: usize, reversed: bool) -> Selection {
        let len = swap.text.len();
        let (from, to) = match &swap.placed {
            Placed::Text => (start, start + len),
            Placed::Cursor(offset) => {
                let at = self.floor_boundary(start + (*offset).min(len));
                (at, at)
            }
            Placed::Within(inner) => (start + inner.start.min(len), start + inner.end.min(len)),
        };
        if reversed {
            Selection::new(to, from)
        } else {
            Selection::new(from, to)
        }
    }
}

/// The comment `body` is in, as the range it takes and the text inside it: the delimiters
/// are either the ends of `body` or the text just outside it, and a space between them
/// and the text goes with them.
fn commented(
    rope: &Rope,
    body: &Range<usize>,
    open: &str,
    close: &str,
) -> Option<(Range<usize>, String)> {
    let text = rope.byte_slice(body.clone()).to_string();
    if text.len() >= open.len() + close.len()
        && let Some(inside) = text
            .strip_prefix(open)
            .and_then(|rest| rest.strip_suffix(close))
    {
        let inside = inside.strip_prefix(' ').unwrap_or(inside);
        let inside = inside.strip_suffix(' ').unwrap_or(inside);
        return Some((body.clone(), inside.to_owned()));
    }
    let before = rope.byte_slice(..body.start).to_string();
    let after = rope.byte_slice(body.end..).to_string();
    let opened = before.trim_end_matches(' ');
    let closed = after.trim_start_matches(' ');
    if !opened.ends_with(open) || !closed.starts_with(close) {
        return None;
    }
    let from = opened.len() - open.len();
    let to = body.end + (after.len() - closed.len()) + close.len();
    Some((from..to, text))
}

/// The order of two lines when sorted.
fn compare_lines(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::redundant_closure_for_method_calls,
        reason = "uniform `|e| e.command()` keeps the scenario table readable"
    )]

    use super::super::tests::{editor, render, run};
    use super::*;

    #[test]
    fn case_changes_the_selection_and_keeps_it_selected() {
        assert_eq!(
            run("a {bC d}e", |e| e.transform_case(Case::Upper)),
            "a {BC D}e"
        );
        assert_eq!(
            run("a {BC D}e", |e| e.transform_case(Case::Lower)),
            "a {bc d}e"
        );
        assert_eq!(
            run("<hello WORLD>", |e| e.transform_case(Case::Title)),
            "<Hello World>"
        );
    }

    #[test]
    fn case_changes_the_word_at_a_cursor() {
        assert_eq!(
            run("say hel|lo now", |e| e.transform_case(Case::Upper)),
            "say HEL|LO now"
        );
        assert_eq!(
            run("say hello| now", |e| e.transform_case(Case::Upper)),
            "say HELLO| now"
        );
        assert_eq!(
            run("say | now", |e| e.transform_case(Case::Upper)),
            "say | now"
        );
    }

    #[test]
    fn case_follows_text_that_changes_length() {
        assert_eq!(
            run("{straße} x|y {a}", |e| e.transform_case(Case::Upper)),
            "{STRASSE} X|Y {A}"
        );
    }

    #[test]
    fn title_case_keeps_apostrophes_inside_words() {
        assert_eq!(title_case("don't stop-me NOW"), "Don't Stop-Me Now");
        assert_eq!(title_case("snake_case 2nd"), "Snake_Case 2nd");
    }

    #[test]
    fn case_is_one_undo_step() {
        let mut e = editor("a {bc} d|e");
        e.transform_case(Case::Upper);
        assert_eq!(render(&e), "a {BC} D|E");
        e.undo();
        assert_eq!(render(&e), "a {bc} d|e");
    }

    #[test]
    fn two_cursors_in_one_word_change_it_once() {
        assert_eq!(
            run("ab|c a|bc", |e| e.transform_case(Case::Upper)),
            "AB|C A|BC"
        );
        assert_eq!(run("a|b|c", |e| e.transform_case(Case::Upper)), "A|BC");
    }

    #[test]
    fn sorting_orders_the_lines_selected() {
        assert_eq!(run("{b\nA\nc}\nz", |e| e.sort_lines(false)), "{A\nb\nc}\nz");
        assert_eq!(run("{b\nA\nc}\nz", |e| e.sort_lines(true)), "{c\nb\nA}\nz");
    }

    #[test]
    fn sorting_breaks_ties_by_case_and_keeps_other_lines() {
        assert_eq!(
            run("x\n{b\nB\na\nb}\ny", |e| e.sort_lines(false)),
            "x\n{a\nB\nb\nb}\ny"
        );
    }

    #[test]
    fn sorting_needs_two_lines() {
        assert_eq!(run("b|\na", |e| e.sort_lines(false)), "b|\na");
        assert_eq!(run("{b}\na", |e| e.sort_lines(false)), "{b}\na");
        assert_eq!(run("{a\nb}", |e| e.sort_lines(false)), "{a\nb}");
    }

    #[test]
    fn sorting_a_partly_selected_line_takes_the_whole_line() {
        assert_eq!(run("b{b\na}a\nzz", |e| e.sort_lines(false)), "{aa\nbb}\nzz");
    }

    #[test]
    fn joining_puts_the_next_line_after_the_cursor_line() {
        assert_eq!(
            run("one|  \n    two\nthree", |e| e.join_lines()),
            "one| two\nthree"
        );
        assert_eq!(run("a\nb|", |e| e.join_lines()), "a\nb|");
        assert_eq!(run("f(a|\n)", |e| e.join_lines()), "f(a|)");
    }

    #[test]
    fn joining_a_selection_joins_all_its_lines() {
        assert_eq!(run("{a\n b\n\n  c}\nd", |e| e.join_lines()), "{a b c}\nd");
    }

    #[test]
    fn joining_does_not_touch_the_indentation_of_the_first_line() {
        assert_eq!(run("  a|\n  b", |e| e.join_lines()), "  a| b");
        assert_eq!(run("  |\n  b", |e| e.join_lines()), "|b");
    }

    #[test]
    fn joining_works_for_every_cursor_and_undoes_in_one_step() {
        let mut e = editor("a|\nb\nc|\nd\ne");
        e.join_lines();
        assert_eq!(render(&e), "a| b\nc| d\ne");
        e.undo();
        assert_eq!(render(&e), "a|\nb\nc|\nd\ne");
    }

    #[test]
    fn cursors_on_neighboring_lines_join_them_once() {
        assert_eq!(run("a|\nb|\nc\nd", |e| e.join_lines()), "a| b c\nd");
    }

    #[test]
    fn trailing_whitespace_is_trimmed_everywhere() {
        let mut e = editor("a  \n b\t|\nc");
        assert!(e.trim_trailing_whitespace());
        assert_eq!(render(&e), "a\n b|\nc");
        assert!(!e.trim_trailing_whitespace());
    }

    #[test]
    fn a_selection_gets_a_block_comment_and_loses_it() {
        let mut e = editor("a {b c} d");
        e.toggle_block_comment("/*", "*/");
        assert_eq!(render(&e), "a /* {b c} */ d");
        e.toggle_block_comment("/*", "*/");
        assert_eq!(render(&e), "a {b c} d");
    }

    #[test]
    fn a_selection_of_a_whole_comment_loses_it() {
        assert_eq!(
            run("a {/* b */} d", |e| e.toggle_block_comment("/*", "*/")),
            "a {b} d"
        );
        assert_eq!(
            run("a /*{b}*/ d", |e| e.toggle_block_comment("/*", "*/")),
            "a {b} d"
        );
    }

    #[test]
    fn a_cursor_comments_out_its_line() {
        assert_eq!(
            run("  fo|o(1)\nbar", |e| e.toggle_block_comment("(*", "*)")),
            "  (* fo|o(1) *)\nbar"
        );
        assert_eq!(
            run("  (* fo|o(1) *)\nbar", |e| e
                .toggle_block_comment("(*", "*)")),
            "  foo(1)|\nbar"
        );
        assert_eq!(
            run("  |\nbar", |e| e.toggle_block_comment("/*", "*/")),
            "  /* | */\nbar"
        );
    }

    #[test]
    fn a_block_comment_is_one_undo_step_for_every_selection() {
        let mut e = editor("{a} {b}");
        e.toggle_block_comment("/*", "*/");
        assert_eq!(render(&e), "/* {a} */ /* {b} */");
        e.undo();
        assert_eq!(render(&e), "{a} {b}");
    }
}
