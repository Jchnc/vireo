//! Display rows: which row each line starts on once long lines wrap and
//! folded lines are hidden.

use std::ops::{Range, RangeInclusive};

use vireo_editor_core::{Buffer, TextChange};

use crate::edit_map::moves_lines;
use crate::fenwick::Fenwick;
use crate::inlays::Inlays;
use crate::sticky::LineRows;
use crate::wrap::row_count;

/// Lines folded away: sorted, disjoint stretches of line numbers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HiddenLines(Vec<Range<usize>>);

impl HiddenLines {
    /// The stretches `ranges`, which must be sorted and disjoint, and start
    /// after line 0.
    pub(crate) fn new(ranges: impl IntoIterator<Item = Range<usize>>) -> Self {
        Self(ranges.into_iter().collect())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The stretch that holds `line`.
    fn around(&self, line: usize) -> Option<&Range<usize>> {
        let at = self.0.partition_point(|stretch| stretch.end <= line);
        self.0.get(at).filter(|stretch| stretch.start <= line)
    }

    pub(crate) fn contains(&self, line: usize) -> bool {
        self.around(line).is_some()
    }

    /// The first line at or after `line` that shows.
    pub(crate) fn next_visible(&self, line: usize) -> usize {
        self.around(line).map_or(line, |stretch| stretch.end)
    }

    /// The last line at or before `line` that shows.
    pub(crate) fn prev_visible(&self, line: usize) -> usize {
        self.around(line)
            .map_or(line, |stretch| stretch.start.saturating_sub(1))
    }
}

/// The lines with a row in the viewport, ascending.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Visible(Vec<usize>);

impl Visible {
    pub(crate) fn new(lines: Vec<usize>) -> Self {
        Self(lines)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().copied()
    }

    /// The first and last line, or `None` when none shows.
    pub(crate) fn bounds(&self) -> Option<(usize, usize)> {
        Some((*self.0.first()?, *self.0.last()?))
    }

    /// How many visible lines come before `line`, which is where it would be.
    pub(crate) fn lower_bound(&self, line: usize) -> usize {
        self.0.partition_point(|shown| *shown < line)
    }

    /// Where `line` is among the visible ones.
    pub(crate) fn index_of(&self, line: usize) -> Option<usize> {
        self.0.binary_search(&line).ok()
    }

    pub(crate) fn contains(&self, line: usize) -> bool {
        self.index_of(line).is_some()
    }

    /// Index and line number of the visible lines among `lines`.
    pub(crate) fn within(
        &self,
        lines: RangeInclusive<usize>,
    ) -> impl Iterator<Item = (usize, usize)> + '_ {
        let from = self.0.partition_point(|line| line < lines.start());
        let to = self.0.partition_point(|line| line <= lines.end());
        (from..to.max(from)).map(|index| (index, self.0[index]))
    }

    /// Contiguous stretches of line numbers the visible lines form.
    pub(crate) fn stretches(&self) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        for line in self.iter() {
            match out.last_mut() {
                Some(last) if last.end == line => last.end += 1,
                _ => out.push(line..line + 1),
            }
        }
        out
    }
}

/// Rows of every line when wrapping or folding, kept up to date through
/// edits. Without either, a line is a row and nothing is stored.
#[derive(Clone, Default)]
pub(crate) struct RowMap {
    /// `(columns, tab width)` while wrapping.
    wrap: Option<(usize, usize)>,
    version: u64,
    /// Generation of the inlay hints the rows were measured with.
    hints: u64,
    hidden: HiddenLines,
    line_count: usize,
    /// Rows of each line when wrapped; `UNKNOWN` until measured.
    measured: Vec<u32>,
    /// Rows of each line, none for the lines that do not show; the sum of
    /// those before a line is its first row. `None` while a line is a row.
    rows: Option<Fenwick>,
}

const UNKNOWN: u32 = u32::MAX;

/// Rows the text of `line` takes.
fn measure_line(
    buffer: &Buffer,
    line: usize,
    columns: usize,
    tab_width: usize,
    inlays: &Inlays,
) -> u32 {
    let rope = buffer.rope();
    let hints = inlays.line(rope, line);
    u32::try_from(row_count(rope.line(line), tab_width, columns, &hints)).unwrap_or(UNKNOWN - 1)
}

impl RowMap {
    /// Brings the map up to `buffer` wrapped at `columns` (`None` when not
    /// wrapping) with the room `inlays` take and the lines `hidden`
    /// removed. Only lines edited since the last call are measured again,
    /// unless the hints changed.
    pub(crate) fn update(
        &mut self,
        buffer: &Buffer,
        columns: Option<usize>,
        tab_width: usize,
        inlays: &Inlays,
        hidden: &HiddenLines,
    ) {
        let wrap = columns.map(|columns| (columns.max(1), tab_width.max(1)));
        let version = buffer.version();
        let line_count = buffer.line_count();
        if wrap.is_none() && hidden.is_empty() {
            *self = Self {
                version,
                line_count,
                ..Self::default()
            };
            return;
        }
        let measured_current = self.wrap == wrap
            && self.hints == inlays.generation()
            && (wrap.is_none() || self.measured.len() == self.line_count);
        let built = self
            .rows
            .as_ref()
            .is_some_and(|rows| rows.len() == line_count);
        if measured_current && self.hidden == *hidden && built {
            if self.version == version {
                return;
            }
            if self.follow_edits(buffer, inlays) {
                self.version = version;
                return;
            }
        }
        match wrap {
            Some((columns, tab_width)) => {
                let spliced = measured_current
                    && buffer
                        .changes_since(self.version)
                        .is_some_and(|changes| self.splice(&changes, line_count));
                if !spliced {
                    self.measured = vec![UNKNOWN; line_count];
                }
                self.measure(buffer, columns, tab_width, inlays, hidden);
            }
            None => self.measured = Vec::new(),
        }
        self.hidden.clone_from(hidden);
        self.rebuild_rows(line_count);
        self.wrap = wrap;
        self.version = version;
        self.hints = inlays.generation();
        self.line_count = line_count;
    }

    /// Brings the rows along edits that stayed within their lines by
    /// measuring just those. False when the edits are not known or moved
    /// lines, which leaves the rows as they were.
    fn follow_edits(&mut self, buffer: &Buffer, inlays: &Inlays) -> bool {
        let Some(changes) = buffer.changes_since(self.version) else {
            return false;
        };
        if changes.iter().any(moves_lines) {
            return false;
        }
        let (Some((columns, tab_width)), Some(rows)) = (self.wrap, self.rows.as_mut()) else {
            // Rows that do not wrap stay as they are.
            return true;
        };
        let mut edited: Vec<usize> = changes
            .iter()
            .map(|change| change.start_point.row)
            .collect();
        edited.sort_unstable();
        edited.dedup();
        for line in edited {
            let Some(measured) = self.measured.get_mut(line) else {
                return false;
            };
            *measured = UNKNOWN;
            if !self.hidden.contains(line) {
                let count = measure_line(buffer, line, columns, tab_width, inlays);
                rows.set(line, rows.get(line), count as usize);
                *measured = count;
            }
        }
        true
    }

    /// Measures the lines that show and have not been measured.
    fn measure(
        &mut self,
        buffer: &Buffer,
        columns: usize,
        tab_width: usize,
        inlays: &Inlays,
        hidden: &HiddenLines,
    ) {
        let mut line = 0;
        while line < self.measured.len() {
            line = hidden.next_visible(line);
            let Some(rows) = self.measured.get_mut(line) else {
                break;
            };
            if *rows == UNKNOWN {
                *rows = measure_line(buffer, line, columns, tab_width, inlays);
            }
            line += 1;
        }
    }

    /// Recomputes the rows of every line from what was measured.
    fn rebuild_rows(&mut self, line_count: usize) {
        let wrapped = !self.measured.is_empty();
        let mut stretches = self.hidden.0.iter().peekable();
        let counts = (0..line_count).map(|line| {
            while stretches.next_if(|stretch| stretch.end <= line).is_some() {}
            if stretches
                .peek()
                .is_some_and(|stretch| stretch.start <= line)
            {
                0
            } else if wrapped {
                self.measured[line] as usize
            } else {
                1
            }
        });
        self.rows = Some(Fenwick::new(counts));
    }

    /// Marks the lines `changes` touched as unmeasured; false when the
    /// result does not match the text, which then needs a full measure.
    fn splice(&mut self, changes: &[TextChange], line_count: usize) -> bool {
        for change in changes {
            let start = change.start_point.row;
            let old_end = change.old_end_point.row;
            let new_end = change.new_end_point.row;
            if start > old_end || old_end >= self.measured.len() {
                return false;
            }
            self.measured.splice(
                start..=old_end,
                std::iter::repeat_n(UNKNOWN, new_end - start + 1),
            );
        }
        self.measured.len() == line_count
    }

    /// The columns rows wrap at, while wrapping.
    pub(crate) fn columns(&self) -> Option<usize> {
        self.wrap.map(|(columns, _)| columns)
    }

    /// The lines that do not show.
    #[cfg(test)]
    pub(crate) fn hidden(&self) -> &HiddenLines {
        &self.hidden
    }

    /// Rows in the whole text.
    pub(crate) fn total(&self) -> usize {
        self.rows.as_ref().map_or(self.line_count, Fenwick::total)
    }

    /// The row line `line` starts on. A line that does not show starts on
    /// the row of the next one that does.
    pub(crate) fn start_of(&self, line: usize) -> usize {
        self.rows.as_ref().map_or(line, |rows| rows.sum(line))
    }

    /// Rows line `line` takes; none when it does not show.
    pub(crate) fn rows_of(&self, line: usize) -> usize {
        self.start_of(line + 1) - self.start_of(line)
    }

    /// The line on `row` and which of its rows that is.
    pub(crate) fn locate(&self, row: usize) -> (usize, usize) {
        let Some(rows) = &self.rows else {
            return (row, 0);
        };
        let line = rows.reach(row).min(rows.len().saturating_sub(1));
        (line, row - rows.sum(line))
    }

    /// The lines that have a row among the display rows `rows`.
    pub(crate) fn lines_in(&self, rows: Range<usize>) -> Visible {
        let mut lines = Vec::new();
        if rows.is_empty() {
            return Visible(lines);
        }
        let mut line = self.locate(rows.start).0.min(self.line_count);
        while line < self.line_count && self.start_of(line) < rows.end {
            lines.push(line);
            line = self.hidden.next_visible(line + 1);
        }
        Visible(lines)
    }
}

impl LineRows for RowMap {
    fn start_of(&self, line: usize) -> usize {
        Self::start_of(self, line)
    }

    fn line_at(&self, row: usize) -> usize {
        self.locate(row).0
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use vireo_editor_core::Edit;

    use crate::edit_map::testing::{Rng, numbered_lines, random_edits, random_typing};
    use crate::inlays::{InlayHint, InlayKind};
    use crate::wrap::breaks;

    use super::*;

    fn hidden(ranges: &[Range<usize>]) -> HiddenLines {
        HiddenLines::new(ranges.iter().cloned())
    }

    /// Lines `start..end` hidden.
    fn hide(start: usize, end: usize) -> HiddenLines {
        HiddenLines::new(std::iter::once(start..end))
    }

    fn map(text: &str, columns: Option<usize>, hidden: &HiddenLines) -> RowMap {
        let mut map = RowMap::default();
        map.update(&Buffer::new(text), columns, 4, &Inlays::default(), hidden);
        map
    }

    #[test]
    fn hidden_lines_find_the_lines_around_them() {
        let hidden = hidden(&[2..5, 8..9]);
        assert!(!hidden.contains(1));
        assert!(hidden.contains(2) && hidden.contains(4) && !hidden.contains(5));
        assert!(hidden.contains(8) && !hidden.contains(9));
        assert_eq!((hidden.next_visible(1), hidden.next_visible(3)), (1, 5));
        assert_eq!((hidden.next_visible(8), hidden.next_visible(9)), (9, 9));
        assert_eq!((hidden.prev_visible(4), hidden.prev_visible(5)), (1, 5));
        assert_eq!(hidden.prev_visible(8), 7);
        assert!(HiddenLines::default().is_empty());
    }

    #[test]
    fn visible_lines_answer_where_and_which() {
        let visible = Visible::new(vec![3, 4, 9, 10, 11, 20]);
        assert_eq!(visible.bounds(), Some((3, 20)));
        assert_eq!(visible.index_of(9), Some(2));
        assert!(!visible.contains(5));
        let within: Vec<_> = visible.within(4..=10).collect();
        assert_eq!(within, [(1, 4), (2, 9), (3, 10)]);
        assert_eq!(visible.within(12..=19).count(), 0);
        assert_eq!(visible.within(30..=40).count(), 0);
        assert_eq!(visible.stretches(), [3..5, 9..12, 20..21]);
        assert_eq!(Visible::default().bounds(), None);
    }

    #[test]
    fn without_wrapping_or_folding_a_line_is_a_row() {
        let map = map("a\nb\nc", None, &HiddenLines::default());
        assert_eq!(
            (map.total(), map.start_of(2), map.locate(2)),
            (3, 2, (2, 0))
        );
        assert_eq!(map.rows_of(1), 1);
        assert_eq!(map.lines_in(1..3), Visible::new(vec![1, 2]));
    }

    #[test]
    fn counts_wrapped_rows_and_locates_them() {
        let map = map("abc\nabcdefghij\nx", Some(4), &HiddenLines::default());
        assert_eq!(map.total(), 5);
        assert_eq!((map.start_of(1), map.start_of(2)), (1, 4));
        assert_eq!(map.rows_of(1), 3);
        assert_eq!(map.locate(0), (0, 0));
        assert_eq!(map.locate(3), (1, 2));
        assert_eq!(map.locate(4), (2, 0));
    }

    #[test]
    fn hidden_lines_take_no_rows() {
        // Lines 1 and 2 are folded into line 0.
        let map = map("a\nb\nc\nd\ne", None, &hide(1, 3));
        assert_eq!(map.total(), 3);
        assert_eq!(
            (0..5).map(|line| map.start_of(line)).collect::<Vec<_>>(),
            [0, 1, 1, 1, 2]
        );
        assert_eq!(map.rows_of(0), 1);
        assert_eq!((map.rows_of(1), map.rows_of(2)), (0, 0));
        // Rows land on the lines that show.
        assert_eq!(
            (0..3).map(|row| map.locate(row).0).collect::<Vec<_>>(),
            [0, 3, 4]
        );
        assert_eq!(map.lines_in(0..3), Visible::new(vec![0, 3, 4]));
        assert_eq!(map.lines_in(1..2), Visible::new(vec![3]));
        assert!(map.lines_in(2..2).is_empty());
    }

    #[test]
    fn folds_and_wraps_agree_on_rows_and_lines() {
        let text = "abcdefghij\nklmnopqrs\nxy\nabcdefghijkl\nz";
        // Wrapped at 4: 3, 3, 1, 3, 1 rows. Hide lines 1 and 2.
        let folded = map(text, Some(4), &hide(1, 3));
        assert_eq!(folded.total(), 3 + 3 + 1);
        assert_eq!(
            (0..5).map(|line| folded.rows_of(line)).collect::<Vec<_>>(),
            [3, 0, 0, 3, 1]
        );
        for row in 0..folded.total() {
            let (line, sub) = folded.locate(row);
            assert!(!folded.hidden().contains(line), "row {row} is on {line}");
            assert_eq!(folded.start_of(line) + sub, row);
            assert!(sub < folded.rows_of(line));
        }
        assert_eq!(folded.lines_in(2..5), Visible::new(vec![0, 3]));
        assert_eq!(folded.lines_in(0..folded.total()).stretches(), [0..1, 3..5]);
    }

    #[test]
    fn a_fold_to_the_end_of_the_text_leaves_the_header_last() {
        let map = map("a\nb\nc", None, &hide(1, 3));
        assert_eq!(map.total(), 1);
        assert_eq!(map.locate(0), (0, 0));
        assert_eq!(map.lines_in(0..1), Visible::new(vec![0]));
    }

    #[test]
    fn unfolding_and_edits_keep_the_rows_right() {
        let mut buffer = Buffer::new("a\nbbbbbbbbbbbb\nc\nd");
        let mut map = RowMap::default();
        let none = HiddenLines::default();
        let inlays = Inlays::default();
        map.update(&buffer, Some(4), 4, &inlays, &hide(1, 3));
        assert_eq!(map.total(), 2);
        // The long line is measured once it shows.
        map.update(&buffer, Some(4), 4, &inlays, &none);
        assert_eq!(map.rows_of(1), 3);
        assert_eq!(map.total(), 6);
        // Edits while folded remeasure what they touch.
        map.update(&buffer, Some(4), 4, &inlays, &hide(1, 3));
        buffer
            .edit(vec![Edit {
                range: 2..2,
                text: "xxxxxxxx\n".to_owned(),
            }])
            .expect("valid edit");
        map.update(&buffer, Some(4), 4, &inlays, &hide(1, 4));
        let mut fresh = RowMap::default();
        fresh.update(&buffer, Some(4), 4, &inlays, &hide(1, 4));
        assert_eq!(starts(&map), starts(&fresh));
        map.update(&buffer, Some(4), 4, &inlays, &none);
        fresh.update(&buffer, Some(4), 4, &inlays, &none);
        assert_eq!(starts(&map), starts(&fresh));
        assert_eq!(map.total(), 1 + 2 + 3 + 1 + 1);
    }

    #[test]
    fn edits_remeasure_only_what_changed() {
        let mut buffer = Buffer::new("a\nb\nc");
        let mut map = RowMap::default();
        let none = HiddenLines::default();
        map.update(&buffer, Some(4), 4, &Inlays::default(), &none);
        assert_eq!(map.total(), 3);
        buffer
            .edit(vec![Edit {
                range: 2..3,
                text: "abcdefgh\nz\ny".to_owned(),
            }])
            .expect("valid edit");
        map.update(&buffer, Some(4), 4, &Inlays::default(), &none);
        let fresh = {
            let mut map = RowMap::default();
            map.update(&buffer, Some(4), 4, &Inlays::default(), &none);
            starts(&map)
        };
        assert_eq!(starts(&map), fresh);
        assert_eq!(map.total(), 6);
    }

    /// The first row of every line and then the total.
    fn starts(map: &RowMap) -> Vec<usize> {
        (0..=map.line_count)
            .map(|line| map.start_of(line))
            .collect()
    }

    #[test]
    fn rows_follow_random_edits_as_if_measured_afresh() {
        let mut rng = Rng::new(0x20a5);
        let inlays = Inlays::default();
        for columns in [None, Some(5)] {
            for round in 0..200 {
                let mut buffer = Buffer::new(&numbered_lines(3 + rng.below(40)));
                let mut map = RowMap::default();
                let mut folded = HiddenLines::default();
                for step in 0..8 {
                    // Folds stay for a few edits, so that edits within lines
                    // meet them.
                    if step % 3 == 0 {
                        let start = 1 + rng.below(buffer.line_count());
                        let end = (start + 1 + rng.below(10)).min(buffer.line_count());
                        folded = HiddenLines::new((start < end).then_some(start..end));
                    }
                    map.update(&buffer, columns, 4, &inlays, &folded);
                    let mut fresh = RowMap::default();
                    fresh.update(&buffer, columns, 4, &inlays, &folded);
                    assert_eq!(starts(&map), starts(&fresh), "{columns:?} {round} {step}");
                    for row in 0..fresh.total() {
                        assert_eq!(map.locate(row), fresh.locate(row));
                    }
                    // Typing, mostly, and now and then edits that move lines.
                    if rng.below(4) == 0 {
                        random_edits(&mut rng, &mut buffer, 1);
                    } else {
                        random_typing(&mut rng, &mut buffer);
                    }
                }
            }
        }
    }

    fn hint(offset: usize, label: &str, kind: InlayKind) -> InlayHint {
        InlayHint {
            offset,
            label: label.to_owned(),
            kind,
            padding_left: false,
            padding_right: false,
        }
    }

    #[test]
    fn rows_agree_with_the_breaks_of_every_line_with_hints() {
        let text = "let first = compute(alpha, beta);\nshort\n\twith tab and more words here\n\n";
        let mut buffer = Buffer::new(text);
        let mut inlays = Inlays::default();
        inlays.set(
            &buffer,
            buffer.version(),
            vec![
                hint(9, ": Vec<String>", InlayKind::Type),
                hint(21, "left:", InlayKind::Parameter),
                hint(28, "right:", InlayKind::Parameter),
                hint(33, "// end", InlayKind::Other),
                hint(40, ": u8", InlayKind::Type),
                hint(text.len() - 1, "p:", InlayKind::Parameter),
            ],
        );
        let none = HiddenLines::default();
        let mut map = RowMap::default();
        for columns in [6, 12, 20, 30, 80] {
            map.update(&buffer, Some(columns), 4, &inlays, &none);
            for row in 0..buffer.line_count() {
                let hints = inlays.line(buffer.rope(), row);
                let breaks = breaks(buffer.line(row).chars(), 4, columns, &hints);
                assert_eq!(map.rows_of(row), breaks.len() + 1, "{row} at {columns}");
            }
        }
        // Hints that arrive later remeasure lines that no edit touched.
        let plain = {
            let mut plain = RowMap::default();
            plain.update(&buffer, Some(20), 4, &Inlays::default(), &none);
            plain.total()
        };
        map.update(&buffer, Some(20), 4, &Inlays::default(), &none);
        assert_eq!(map.total(), plain);
        inlays.set(
            &buffer,
            buffer.version(),
            vec![hint(0, "a very long label indeed", InlayKind::Other)],
        );
        map.update(&buffer, Some(20), 4, &inlays, &none);
        assert!(map.total() > plain);
        // And edits keep following them.
        buffer
            .edit(vec![Edit {
                range: 0..0,
                text: "x\n".to_owned(),
            }])
            .expect("valid edit");
        inlays.sync(&buffer);
        map.update(&buffer, Some(20), 4, &inlays, &none);
        let mut fresh = RowMap::default();
        fresh.update(&buffer, Some(20), 4, &inlays, &none);
        assert_eq!(starts(&map), starts(&fresh));
    }

    /// Prints how long a large map takes to rebuild; run with `--ignored
    /// --nocapture`.
    #[test]
    #[ignore = "timing report"]
    fn timing_of_a_large_file() {
        let line = "    let value = compute(alpha, beta, gamma) + other(delta);\n";
        let text = line.repeat(200_000);
        let mut buffer = Buffer::new(&text);
        let inlays = Inlays::default();
        // A hundred folds of 1,000 lines each.
        let folded = HiddenLines::new((0..100).map(|i| i * 2000 + 1..i * 2000 + 1000));
        for (label, columns, hidden) in [
            ("folds, no wrap", None, folded.clone()),
            ("wrap, no folds", Some(80), HiddenLines::default()),
            ("wrap and folds", Some(80), folded),
        ] {
            let mut map = RowMap::default();
            let start = Instant::now();
            map.update(&buffer, columns, 4, &inlays, &hidden);
            let first = start.elapsed();
            let start = Instant::now();
            for _ in 0..100 {
                map.update(&buffer, columns, 4, &inlays, &hidden);
            }
            let idle = start.elapsed() / 100;
            buffer
                .edit(vec![Edit {
                    range: 5000..5000,
                    text: "x".to_owned(),
                }])
                .expect("valid edit");
            let start = Instant::now();
            map.update(&buffer, columns, 4, &inlays, &hidden);
            let edited = start.elapsed();
            let start = Instant::now();
            let lines = map.lines_in(100_000..100_050);
            let lookup = start.elapsed();
            println!(
                "{label}: first {first:?}, idle {idle:?}, edit {edited:?}, lines_in {lookup:?} ({} lines)",
                lines.iter().count()
            );
        }
    }
}
