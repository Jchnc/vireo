//! Rows of a side-by-side comparison: the lines of two texts paired up, with
//! gaps where one side has nothing to match.

use std::ops::Range;

use imara_diff::{Algorithm, Diff, InternedInput};

/// How the two sides of a row compare.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowKind {
    /// The same line on both sides.
    Same,
    /// A line only the base text has.
    Removed,
    /// A line only the current text has.
    Added,
    /// A base line replaced by a current line.
    Changed,
}

/// One row of a side-by-side comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRow {
    /// How the sides compare.
    pub kind: RowKind,
    /// 0-based line of the base text, if this row shows one.
    pub base: Option<u32>,
    /// 0-based line of the current text, if this row shows one.
    pub current: Option<u32>,
}

/// Pairs the lines of `base` and `current`.
///
/// Unchanged lines share a row. Within a changed block, removed and added
/// lines are paired top to bottom as [`RowKind::Changed`]; the longer side
/// keeps the rest as [`RowKind::Removed`] or [`RowKind::Added`] rows with a
/// gap on the other side. A final newline does not add an empty last line.
#[must_use]
pub fn aligned_rows(base: &str, current: &str) -> Vec<DiffRow> {
    let input = InternedInput::new(base, current);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let base_len = line_count(base);
    let current_len = line_count(current);

    let mut rows = Vec::with_capacity(base_len.max(current_len) as usize);
    let (mut old, mut new) = (0u32, 0u32);
    for hunk in diff.hunks() {
        same_rows(&mut rows, old..hunk.before.start, new);
        let removed = hunk.before.end - hunk.before.start;
        let added = hunk.after.end - hunk.after.start;
        for offset in 0..removed.max(added) {
            let base = (offset < removed).then_some(hunk.before.start + offset);
            let current = (offset < added).then_some(hunk.after.start + offset);
            let kind = match (base, current) {
                (Some(_), Some(_)) => RowKind::Changed,
                (Some(_), None) => RowKind::Removed,
                _ => RowKind::Added,
            };
            rows.push(DiffRow {
                kind,
                base,
                current,
            });
        }
        old = hunk.before.end;
        new = hunk.after.end;
    }
    same_rows(&mut rows, old..base_len, new);
    rows
}

fn same_rows(rows: &mut Vec<DiffRow>, base: Range<u32>, current_start: u32) {
    let start = base.start;
    rows.extend(base.map(|line| DiffRow {
        kind: RowKind::Same,
        base: Some(line),
        current: Some(current_start + (line - start)),
    }));
}

fn line_count(text: &str) -> u32 {
    let newlines = text.bytes().filter(|&b| b == b'\n').count();
    let partial = usize::from(!text.is_empty() && !text.ends_with('\n'));
    u32::try_from(newlines + partial).unwrap_or(u32::MAX)
}

/// The part of each line that differs, as byte ranges of `base` and
/// `current`, found by trimming what both lines start and end with.
///
/// Empty ranges mean that side only lost or gained text, as when a word is
/// inserted.
#[must_use]
pub fn changed_span(base: &str, current: &str) -> (Range<usize>, Range<usize>) {
    let prefix = base
        .char_indices()
        .zip(current.chars())
        .find(|((_, a), b)| a != b)
        .map_or(base.len().min(current.len()), |((index, _), _)| index);
    // The suffix may not overlap the prefix on either side.
    let room = base.len().min(current.len()) - prefix;
    let suffix = base[prefix..]
        .chars()
        .rev()
        .zip(current[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .scan(0, |total, len| {
            *total += len;
            Some(*total)
        })
        .take_while(|total| *total <= room)
        .last()
        .unwrap_or(0);
    (prefix..base.len() - suffix, prefix..current.len() - suffix)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(rows: &[DiffRow]) -> Vec<(RowKind, Option<u32>, Option<u32>)> {
        rows.iter().map(|r| (r.kind, r.base, r.current)).collect()
    }

    use RowKind::{Added, Changed, Removed, Same};

    #[test]
    fn identical_texts_pair_every_line() {
        assert_eq!(
            kinds(&aligned_rows("a\nb\n", "a\nb\n")),
            vec![(Same, Some(0), Some(0)), (Same, Some(1), Some(1))]
        );
        assert_eq!(aligned_rows("", ""), vec![]);
    }

    #[test]
    fn added_and_removed_lines_leave_gaps() {
        assert_eq!(
            kinds(&aligned_rows("a\nc\n", "a\nb\nc\n")),
            vec![
                (Same, Some(0), Some(0)),
                (Added, None, Some(1)),
                (Same, Some(1), Some(2)),
            ]
        );
        assert_eq!(
            kinds(&aligned_rows("a\nb\nc\n", "a\nc\n")),
            vec![
                (Same, Some(0), Some(0)),
                (Removed, Some(1), None),
                (Same, Some(2), Some(1)),
            ]
        );
    }

    #[test]
    fn replaced_lines_pair_then_overflow() {
        assert_eq!(
            kinds(&aligned_rows("a\nb\nz\n", "a\nX\nY\nz\n")),
            vec![
                (Same, Some(0), Some(0)),
                (Changed, Some(1), Some(1)),
                (Added, None, Some(2)),
                (Same, Some(2), Some(3)),
            ]
        );
        assert_eq!(
            kinds(&aligned_rows("a\nb\nc\nz\n", "a\nX\nz\n")),
            vec![
                (Same, Some(0), Some(0)),
                (Changed, Some(1), Some(1)),
                (Removed, Some(2), None),
                (Same, Some(3), Some(2)),
            ]
        );
    }

    #[test]
    fn new_and_deleted_files() {
        assert_eq!(
            kinds(&aligned_rows("", "a\nb")),
            vec![(Added, None, Some(0)), (Added, None, Some(1))]
        );
        assert_eq!(
            kinds(&aligned_rows("a\n", "")),
            vec![(Removed, Some(0), None)]
        );
    }

    #[test]
    fn spans_cover_the_differing_middle() {
        assert_eq!(changed_span("let a = 1;", "let a = 22;"), (8..9, 8..10));
        assert_eq!(changed_span("foo()", "foo(x)"), (4..4, 4..5));
        assert_eq!(changed_span("same", "same"), (4..4, 4..4));
        // Repeated letters must not let prefix and suffix overlap.
        assert_eq!(changed_span("aa", "aaa"), (2..2, 2..3));
        assert_eq!(changed_span("é1", "é2"), (2..3, 2..3));
    }
}
