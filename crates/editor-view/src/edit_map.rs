//! Following positions through the changes of a buffer in one pass.
//!
//! The changes of one version arrive from the end of the text towards its
//! start, so a position is only touched by the few changes around it and
//! simply moves by the sum of the ones above it. A [`Run`] holds such a
//! stretch of changes and finds those few by bisection, which keeps a
//! thousand cursors from walking every anchor a thousand times.

use vireo_editor_core::TextChange;

/// Where a change starts and ends, in bytes or in lines.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Span {
    pub start: usize,
    /// End of the replaced text before the change.
    pub old_end: usize,
    /// End of the inserted text after the change.
    pub new_end: usize,
}

impl Span {
    pub(crate) fn bytes(change: &TextChange) -> Self {
        Self {
            start: change.start,
            old_end: change.old_end,
            new_end: change.new_end,
        }
    }

    pub(crate) fn lines(change: &TextChange) -> Self {
        Self {
            start: change.start_point.row,
            old_end: change.old_end_point.row,
            new_end: change.new_end_point.row,
        }
    }
}

/// Whether `change` adds, removes or replaces line breaks. An edit inside
/// one line leaves every line number where it was.
pub(crate) fn moves_lines(change: &TextChange) -> bool {
    let first = change.start_point.row;
    first != change.old_end_point.row || first != change.new_end_point.row
}

/// Changes applied one after the other, each ending at or before the start
/// of the previous one.
pub(crate) struct Run<'a> {
    changes: &'a [TextChange],
    spans: Vec<Span>,
    /// Entry `k` is how far a position past the end of change `k` moves
    /// through changes `k..`, as a wrapping sum: the real distance can be
    /// negative, but a position that moves is always far enough from the
    /// start of the text for the result to be in range.
    shifts: Vec<usize>,
}

impl<'a> Run<'a> {
    /// Splits `changes`, given in the order they were applied, into runs,
    /// seen through `span`.
    pub(crate) fn split(changes: &'a [TextChange], span: fn(&TextChange) -> Span) -> Vec<Self> {
        let spans: Vec<Span> = changes.iter().map(span).collect();
        let mut runs = Vec::new();
        let mut from = 0;
        for chunk in spans.chunk_by(|above, below| below.old_end <= above.start) {
            let to = from + chunk.len();
            let mut shifts = vec![0_usize; chunk.len() + 1];
            for (at, span) in chunk.iter().enumerate().rev() {
                shifts[at] = shifts[at + 1]
                    .wrapping_add(span.new_end)
                    .wrapping_sub(span.old_end);
            }
            runs.push(Self {
                changes: &changes[from..to],
                spans: chunk.to_vec(),
                shifts,
            });
            from = to;
        }
        runs
    }

    pub(crate) fn len(&self) -> usize {
        self.spans.len()
    }

    pub(crate) fn change(&self, at: usize) -> &TextChange {
        &self.changes[at]
    }

    pub(crate) fn span(&self, at: usize) -> Span {
        self.spans[at]
    }

    /// Adds to `position`, which lies past the end of change `at`, the
    /// distance changes `at..` move it. Every one of them does, since each
    /// ends where the one before it starts or earlier.
    pub(crate) fn shifted(&self, at: usize, position: usize) -> usize {
        position.wrapping_add(self.shifts[at])
    }

    /// The first change from `from` on that starts at or before `position`;
    /// the ones before it start past it and leave it alone.
    pub(crate) fn skip_above(&self, from: usize, position: usize) -> usize {
        from + self.spans[from..].partition_point(|span| span.start > position)
    }
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::Point;

    use super::*;

    fn change(start: usize, old_end: usize, new_end: usize) -> TextChange {
        let point = |row| Point { row, column: 0 };
        TextChange {
            start,
            old_end,
            new_end,
            start_point: point(start),
            old_end_point: point(old_end),
            new_end_point: point(new_end),
        }
    }

    #[test]
    fn descending_changes_form_one_run_and_a_climb_starts_another() {
        let changes = [
            change(90, 92, 95),
            change(50, 50, 51),
            change(50, 50, 52),
            change(10, 20, 20),
            change(30, 31, 31),
        ];
        let runs = Run::split(&changes, Span::bytes);
        let sizes: Vec<_> = runs.iter().map(Run::len).collect();
        assert_eq!(sizes, [4, 1]);
    }

    #[test]
    fn positions_move_by_the_changes_from_their_own_on() {
        let changes = [change(90, 92, 95), change(50, 50, 51), change(10, 20, 18)];
        let run = &Run::split(&changes, Span::bytes)[0];
        // +3, +1 and -2: past the first change all three apply.
        assert_eq!(run.shifted(0, 100), 102);
        // Past the second change only it and the third do.
        assert_eq!(run.shifted(1, 60), 59);
        assert_eq!(run.shifted(2, 25), 23);
        // Changes that start past a position are skipped.
        assert_eq!(run.skip_above(0, 95), 0);
        assert_eq!(run.skip_above(0, 60), 1);
        assert_eq!(run.skip_above(0, 5), 3);
        assert_eq!(run.skip_above(1, 50), 1);
    }
}

/// A seeded source of random edits, for tests that compare two ways of
/// following positions through them.
#[cfg(test)]
pub(crate) mod testing {
    use std::fmt::Write as _;

    use vireo_editor_core::{Buffer, Edit};

    /// `SplitMix64`: small, and the same on every machine.
    pub(crate) struct Rng(u64);

    impl Rng {
        pub(crate) fn new(seed: u64) -> Self {
            Self(seed)
        }

        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        /// A number below `bound`, which must not be zero.
        pub(crate) fn below(&mut self, bound: usize) -> usize {
            usize::try_from(self.next() % u64::try_from(bound).expect("fits")).expect("fits")
        }
    }

    /// `lines` short lines, numbered, each ended by a line break.
    pub(crate) fn numbered_lines(lines: usize) -> String {
        let mut text = String::new();
        for n in 0..lines {
            writeln!(text, "line {n}").expect("a string takes writes");
        }
        text
    }

    const INSERTED: [&str; 6] = ["", "x", "\n", "ab\ncd", "\n\n\n", "tail\n"];

    /// Types a few characters at random places, as several cursors would.
    pub(crate) fn random_typing(rng: &mut Rng, buffer: &mut Buffer) {
        let len = buffer.len();
        let mut at: Vec<usize> = (0..=rng.below(4)).map(|_| rng.below(len + 1)).collect();
        at.sort_unstable();
        buffer
            .edit(at.into_iter().map(|offset| Edit {
                range: offset..offset,
                text: "xxxx".to_owned(),
            }))
            .expect("the edits are sorted and apart");
    }

    /// Applies `versions` rounds of edits to `buffer`, each a handful of
    /// insertions, deletions and replacements that may span line breaks and
    /// crowd into the same lines.
    pub(crate) fn random_edits(rng: &mut Rng, buffer: &mut Buffer, versions: usize) {
        for _ in 0..versions {
            let len = buffer.len();
            let mut cuts: Vec<usize> = (0..2 * (1 + rng.below(8)))
                .map(|_| rng.below(len + 1))
                .collect();
            cuts.sort_unstable();
            let edits = cuts.as_chunks::<2>().0.iter().map(|pair| {
                // Half of them insert; the rest replace what they cover.
                let end = if rng.below(2) == 0 { pair[0] } else { pair[1] };
                Edit {
                    range: pair[0]..end,
                    text: INSERTED[rng.below(INSERTED.len())].to_owned(),
                }
            });
            buffer
                .edit(edits.collect::<Vec<_>>())
                .expect("the edits are sorted and apart");
        }
    }
}
