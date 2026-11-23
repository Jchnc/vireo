use std::ops::Range;

use imara_diff::{Algorithm, Diff, InternedInput};

/// How a range of rows differs from the base text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    /// The rows are new.
    Added,
    /// The rows replace lines of the base text.
    Modified,
    /// Lines were removed just above the (empty) row range.
    Deleted,
}

/// A change in the current text, expressed in its 0-based rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineChange {
    /// Kind of change.
    pub kind: ChangeKind,
    /// Affected rows of the current text. Empty for [`ChangeKind::Deleted`], where `start` is the
    /// row that now follows the removed lines.
    pub rows: Range<u32>,
}

/// A run of lines that differ between a base text and the current one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// Kind of change.
    pub kind: ChangeKind,
    /// The lines of the base text the hunk replaces, 0-based. Empty for [`ChangeKind::Added`].
    pub base_rows: Range<u32>,
    /// The lines of the current text it holds, 0-based. Empty for [`ChangeKind::Deleted`], where
    /// `start` is the row that now follows the removed lines.
    pub rows: Range<u32>,
}

/// The changed row ranges of `current` against `base`; see [`hunks`].
#[must_use]
pub fn line_changes(base: &str, current: &str) -> Vec<LineChange> {
    hunks(base, current)
        .into_iter()
        .map(|hunk| LineChange {
            kind: hunk.kind,
            rows: hunk.rows,
        })
        .collect()
}

/// Compares `base` with `current` line by line and returns the hunks between them, in order.
///
/// Both texts are expected to use `\n` line endings. Line terminators take part in the comparison,
/// so adding or dropping the final newline marks the last line as modified, like `git diff` does.
/// A hunk that removes and adds lines is one [`ChangeKind::Modified`] hunk; a removal at the very
/// end is anchored to the last row of the text.
#[must_use]
pub fn hunks(base: &str, current: &str) -> Vec<Hunk> {
    if base == current {
        return Vec::new();
    }
    let input = InternedInput::new(base, current);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    // Moves ambiguous hunks to where a reader expects them (e.g. whole blocks, not their braces).
    diff.postprocess_lines(&input);

    // The editor buffer has one more row than there are lines when the text ends with a newline.
    let last_row =
        u32::try_from(current.bytes().filter(|&b| b == b'\n').count()).unwrap_or(u32::MAX);

    diff.hunks()
        .map(|hunk| {
            let (kind, rows) = if hunk.after.is_empty() {
                let row = hunk.after.start.min(last_row);
                (ChangeKind::Deleted, row..row)
            } else if hunk.before.is_empty() {
                (ChangeKind::Added, hunk.after)
            } else {
                (ChangeKind::Modified, hunk.after)
            };
            Hunk {
                kind,
                base_rows: hunk.before,
                rows,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    fn change(kind: ChangeKind, rows: Range<u32>) -> LineChange {
        LineChange { kind, rows }
    }

    use ChangeKind::{Added, Deleted, Modified};

    #[test]
    fn identical_texts_have_no_changes() {
        assert_eq!(line_changes("a\nb\n", "a\nb\n"), vec![]);
        assert_eq!(line_changes("", ""), vec![]);
    }

    #[test]
    fn hunks_name_the_base_lines_they_replace() {
        let got = hunks("a\nb\nc\nd\ne\n", "a\nB\nB2\nc\ne\nf\n");
        let hunk = |kind, base_rows, rows| Hunk {
            kind,
            base_rows,
            rows,
        };
        assert_eq!(
            got,
            vec![
                hunk(Modified, 1..2, 1..3),
                hunk(Deleted, 3..4, 4..4),
                hunk(Added, 5..5, 5..6),
            ]
        );
    }

    #[test]
    fn table() {
        let cases: &[(&str, &str, &str, Vec<LineChange>)] = &[
            (
                "added at start",
                "b\nc\n",
                "a\nb\nc\n",
                vec![change(Added, 0..1)],
            ),
            (
                "added in middle",
                "a\nc\n",
                "a\nb\nc\n",
                vec![change(Added, 1..2)],
            ),
            (
                "added at end",
                "a\nb\n",
                "a\nb\nc\nd\n",
                vec![change(Added, 2..4)],
            ),
            (
                "deleted at start",
                "a\nb\nc\n",
                "b\nc\n",
                vec![change(Deleted, 0..0)],
            ),
            (
                "deleted in middle",
                "a\nb\nc\n",
                "a\nc\n",
                vec![change(Deleted, 1..1)],
            ),
            (
                "deleted at end",
                "a\nb\nc\n",
                "a\nb\n",
                vec![change(Deleted, 2..2)],
            ),
            (
                "deleted at end without newline",
                "a\nb\nc",
                "a\nb",
                vec![change(Modified, 1..2)],
            ),
            (
                "modified",
                "a\nb\nc\n",
                "a\nX\nc\n",
                vec![change(Modified, 1..2)],
            ),
            (
                "modified grows",
                "a\nb\nc\n",
                "a\nX\nY\nc\n",
                vec![change(Modified, 1..3)],
            ),
            (
                "modified shrinks",
                "a\nb\nc\nd\n",
                "a\nX\nd\n",
                vec![change(Modified, 1..2)],
            ),
            (
                "mixed",
                "a\nb\nc\nd\ne\nf\n",
                "a\nB\nc\nnew\nd\nf\n",
                vec![
                    change(Modified, 1..2),
                    change(Added, 3..4),
                    change(Deleted, 5..5),
                ],
            ),
            ("empty base", "", "a\nb\n", vec![change(Added, 0..2)]),
            ("empty current", "a\nb\n", "", vec![change(Deleted, 0..0)]),
            (
                "trailing newline added",
                "a\nb",
                "a\nb\n",
                vec![change(Modified, 1..2)],
            ),
            (
                "trailing newline removed",
                "a\nb\n",
                "a\nb",
                vec![change(Modified, 1..2)],
            ),
            (
                // The extra blank line is ambiguous; sliders settle on the lower one.
                "blank line added",
                "a\n\nb\n",
                "a\n\n\nb\n",
                vec![change(Added, 2..3)],
            ),
        ];
        for (name, base, current, expected) in cases {
            let got = line_changes(base, current);
            assert_eq!(&got, expected, "case: {name}");
        }
    }

    #[test]
    fn deletion_past_the_end_is_clamped_to_the_last_row() {
        // `current` has two rows; the removed line follows the last one.
        assert_eq!(
            line_changes("a\nb\nc", "a\nb"),
            vec![change(Modified, 1..2)],
            "terminator change counts as a modification",
        );
        // With a final newline the buffer has a trailing empty row to anchor to.
        assert_eq!(
            line_changes("a\nb\nc\n", "a\nb\n"),
            vec![change(Deleted, 2..2)]
        );
        // Without one the anchor is the last row itself.
        assert_eq!(
            line_changes("a\nb\nc\n", "a\nb\nX"),
            vec![change(Modified, 2..3)]
        );
        assert_eq!(
            line_changes("a\nb\n\n", "a\nb"),
            vec![change(Modified, 1..2)]
        );
    }

    #[test]
    fn large_files_diff_quickly() {
        let mut base = String::new();
        for i in 0..50_000 {
            writeln!(base, "line {i}").expect("write to string");
        }
        let mut current = String::with_capacity(base.len());
        for (i, line) in base.lines().enumerate() {
            match i % 5000 {
                1 => current.push_str("changed\n"),
                2 => {}
                _ => {
                    current.push_str(line);
                    current.push('\n');
                }
            }
        }
        let start = std::time::Instant::now();
        let changes = line_changes(&base, &current);
        let elapsed = start.elapsed();
        assert_eq!(changes.len(), 10);
        // Generous bound so debug builds on busy machines pass; release is far below 20 ms.
        assert!(elapsed.as_millis() < 2000, "took {elapsed:?}");
    }
}
