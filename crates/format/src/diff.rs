use std::ops::Range;

use imara_diff::{Algorithm, Diff, InternedInput};

/// A replacement of a range of bytes of the old text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// What is replaced.
    pub range: Range<usize>,
    /// What replaces it.
    pub text: String,
}

/// The edits that turn some lines of the old text into their new form. They only make sense
/// together, so a selection takes a whole change or none of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The bytes of the old lines the change reaches, from the start of the first to the end of
    /// the last, line break included; empty, at the start of a line, for lines that are added.
    pub lines: Range<usize>,
    /// The smallest edits that make the change, in order and apart.
    pub edits: Vec<Edit>,
}

/// The changes that turn `old` into `new`, in order; none when they are the same.
///
/// Lines that did not change are never touched, and inside the lines that did only the
/// characters that differ are replaced, so that marks and cursors on the rest stay where they
/// were.
pub fn diff(old: &str, new: &str) -> Vec<Change> {
    if old == new {
        return Vec::new();
    }
    let input = InternedInput::new(old, new);
    let mut lines = Diff::compute(Algorithm::Histogram, &input);
    lines.postprocess_lines(&input);
    let (old_starts, new_starts) = (line_starts(old), line_starts(new));
    lines
        .hunks()
        .map(|hunk| {
            let before = byte_range(&old_starts, &hunk.before, old.len());
            let after = byte_range(&new_starts, &hunk.after, new.len());
            let mut edits = Vec::new();
            if hunk.before.len() == hunk.after.len() {
                // Line by line, so that a hunk of re-indented lines is one small edit for each.
                for (old_line, new_line) in line_ranges(&old_starts, &hunk.before, old.len())
                    .zip(line_ranges(&new_starts, &hunk.after, new.len()))
                {
                    edits.extend(trimmed(old, new, old_line, new_line));
                }
            } else {
                edits.extend(trimmed(old, new, before.clone(), after));
            }
            Change {
                lines: before,
                edits,
            }
        })
        .collect()
}

impl Change {
    /// Whether the change reaches the bytes in `range`: a selection formats the lines it touches.
    /// A change that adds lines is taken when it lies within the range or at its ends.
    pub fn touches(&self, range: &Range<usize>) -> bool {
        if self.lines.is_empty() {
            range.start <= self.lines.start && self.lines.start <= range.end
        } else {
            self.lines.start < range.end.max(range.start + 1) && range.start < self.lines.end
        }
    }
}

/// The changes among `changes` that reach the bytes in `range`.
///
/// Changes next to each other can belong together, as the halves of a rule that was spread over
/// lines do: taking one without the other leaves a mess, so what is taken from a formatter's
/// answer is checked, as [`crate::run`] does.
pub fn changes_in(changes: Vec<Change>, range: &Range<usize>) -> Vec<Change> {
    changes
        .into_iter()
        .filter(|change| change.touches(range))
        .collect()
}

/// `text` with `changes`, which are the changes of `text`, made.
pub fn apply(text: &str, changes: &[Change]) -> String {
    let mut result = text.to_owned();
    for edit in edits(changes).collect::<Vec<_>>().into_iter().rev() {
        result.replace_range(edit.range.clone(), &edit.text);
    }
    result
}

/// The edits of `changes`, in order.
pub fn edits(changes: &[Change]) -> impl Iterator<Item = &Edit> {
    changes.iter().flat_map(|change| change.edits.iter())
}

/// The offsets at which the lines of `text` start; the last is the end of the text unless it
/// ends with a line break.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
    if starts.last() != Some(&text.len()) {
        starts.push(text.len());
    }
    starts
}

fn byte_range(starts: &[usize], lines: &Range<u32>, len: usize) -> Range<usize> {
    let at = |line: u32| starts.get(line as usize).copied().unwrap_or(len);
    at(lines.start)..at(lines.end)
}

fn line_ranges<'a>(
    starts: &'a [usize],
    lines: &Range<u32>,
    len: usize,
) -> impl Iterator<Item = Range<usize>> + 'a {
    let at = move |line: u32| starts.get(line as usize).copied().unwrap_or(len);
    let lines = lines.clone();
    lines.map(move |line| at(line)..at(line + 1))
}

/// The edit that turns `old[old_range]` into `new[new_range]` by replacing only the middle that
/// differs, if they differ.
fn trimmed(old: &str, new: &str, old_range: Range<usize>, new_range: Range<usize>) -> Option<Edit> {
    let (before, after) = (&old[old_range.clone()], &new[new_range.clone()]);
    let prefix: usize = before
        .chars()
        .zip(after.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let suffix: usize = before[prefix..]
        .chars()
        .rev()
        .zip(after[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let removed = prefix..before.len() - suffix;
    let added = prefix..after.len() - suffix;
    if removed.is_empty() && added.is_empty() {
        return None;
    }
    Some(Edit {
        range: old_range.start + removed.start..old_range.start + removed.end,
        text: after[added].to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `old` with `changes` applied.
    fn apply(old: &str, changes: &[Change]) -> String {
        let mut text = old.to_owned();
        for edit in edits(changes).collect::<Vec<_>>().into_iter().rev() {
            text.replace_range(edit.range.clone(), &edit.text);
        }
        text
    }

    #[test]
    fn same_text_has_no_changes() {
        assert_eq!(diff("a\nb\n", "a\nb\n"), Vec::new());
        assert_eq!(diff("", ""), Vec::new());
    }

    #[test]
    fn every_edit_turns_the_old_text_into_the_new() {
        let cases = [
            ("a\nb\nc\n", "a\nB\nc\n"),
            ("a\nb\nc\n", "a\nc\n"),
            ("a\nc\n", "a\nb\nc\n"),
            ("a", "a\n"),
            ("a\n", "a"),
            ("", "x\n"),
            ("x\n", ""),
            ("  a\n    b\n", "a\nb\n"),
            ("héllo wörld\nsame\n", "hello world\nsame\n"),
            ("one\ntwo\nthree\nfour\n", "uno\ntwo\ncuatro\n"),
            ("{\"a\":1}", "{ \"a\": 1 }\n"),
        ];
        for (old, new) in cases {
            assert_eq!(apply(old, &diff(old, new)), new, "{old:?} -> {new:?}");
        }
    }

    #[test]
    fn a_reindented_line_changes_only_its_indent() {
        let old = "keep\n      moved(x)\nkeep\n";
        let new = "keep\n  moved(x)\nkeep\n";
        let changes = diff(old, new);
        assert_eq!(changes.len(), 1);
        assert_eq!(
            changes[0].edits,
            [Edit {
                range: 7..11,
                text: String::new()
            }]
        );
        assert_eq!(changes[0].lines, 5..old.len() - 5);
    }

    #[test]
    fn each_line_of_an_equal_sized_hunk_is_its_own_edit() {
        let old = "a\n    b\n    c\nd\n";
        let new = "a\n  b\n  c\nd\n";
        let changes = diff(old, new);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].edits.len(), 2);
        assert_eq!(apply(old, &changes), new);
    }

    #[test]
    fn a_selection_takes_the_changes_it_touches() {
        let old = "a\nb\nc\nd\n";
        let new = "A\nb\nc\nD\n";
        let changes = diff(old, new);
        assert_eq!(changes.len(), 2);
        // The second line alone.
        assert_eq!(changes_in(changes.clone(), &(2..3)), Vec::new());
        // The last two lines.
        let taken = changes_in(changes.clone(), &(4..8));
        assert_eq!(apply(old, &taken), "a\nb\nc\nD\n");
        // The whole text.
        assert_eq!(changes_in(changes, &(0..old.len())).len(), 2);
    }

    #[test]
    fn a_cursor_in_a_changed_line_takes_its_change() {
        let changes = diff("a\nb  \nc\n", "a\nb\nc\n");
        assert_eq!(changes_in(changes, &(3..3)).len(), 1);
    }
}
