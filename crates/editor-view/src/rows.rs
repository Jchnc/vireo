//! Display rows: which row each line starts on once long lines wrap and
//! folded lines are hidden.

use std::ops::{Range, RangeInclusive};
use std::sync::Arc;

use vireo_editor_core::{Buffer, TextChange};

use crate::blocks::{Blocks, Count};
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

/// Rows of every line when wrapping, folding or with block rows, kept up to date through edits.
/// Without any, a line is a row and nothing is stored.
///
/// A line owns a slot of rows: the block rows above it, its own text, then the block rows below
/// it. Where a row is asked for the text, rows of blocks count as the nearest row of text.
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
    /// The rows blocks take, and the generation of the blocks they are of.
    blocks: Arc<[Count]>,
    blocks_generation: u64,
    /// Rows of each slot, none for the lines that do not show; the sum of those before a line
    /// is its first row. `None` while a line is a row.
    rows: Option<Fenwick>,
}

const UNKNOWN: u32 = u32::MAX;

/// The rows blocks take above and below line `line`.
fn block_counts(counts: &[Count], line: usize) -> (usize, usize) {
    counts
        .binary_search_by_key(&line, |count| count.line)
        .map_or((0, 0), |at| (counts[at].above, counts[at].below))
}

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
    /// wrapping) with the room `inlays` take, the lines `hidden` removed and
    /// the rows of `blocks` added. Only lines edited since the last call are
    /// measured again, unless the hints changed.
    pub(crate) fn update(
        &mut self,
        buffer: &Buffer,
        columns: Option<usize>,
        tab_width: usize,
        inlays: &Inlays,
        hidden: &HiddenLines,
        blocks: &Blocks,
    ) {
        let wrap = columns.map(|columns| (columns.max(1), tab_width.max(1)));
        let version = buffer.version();
        let line_count = buffer.line_count();
        if wrap.is_none() && hidden.is_empty() && blocks.is_empty() {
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
            if self.blocks_generation == blocks.generation() {
                if self.version == version {
                    return;
                }
                if self.follow_edits(buffer, inlays) {
                    self.version = version;
                    return;
                }
            } else if self.version == version {
                self.follow_blocks(blocks);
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
        self.blocks = Arc::clone(blocks.counts());
        self.blocks_generation = blocks.generation();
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
                let (above, below) = block_counts(&self.blocks, line);
                rows.set(line, rows.get(line), count as usize + above + below);
                *measured = count;
            }
        }
        true
    }

    /// Brings the rows along a change of the block rows alone: the slots of the lines whose
    /// blocks changed grow or shrink.
    fn follow_blocks(&mut self, blocks: &Blocks) {
        let new = blocks.counts();
        if let Some(rows) = self.rows.as_mut() {
            let (mut before, mut after) = (self.blocks.iter().peekable(), new.iter().peekable());
            loop {
                let line = match (before.peek(), after.peek()) {
                    (None, None) => break,
                    (Some(count), None) | (None, Some(count)) => count.line,
                    (Some(old), Some(new)) => old.line.min(new.line),
                };
                let taken = |side: &mut std::iter::Peekable<std::slice::Iter<'_, Count>>| {
                    side.next_if(|count| count.line == line)
                        .map_or(0, |count| count.above + count.below)
                };
                let (was, now) = (taken(&mut before), taken(&mut after));
                if !self.hidden.contains(line) {
                    let rows_now = rows.get(line);
                    rows.set(line, rows_now, rows_now - was + now);
                }
            }
        }
        self.blocks = Arc::clone(new);
        self.blocks_generation = blocks.generation();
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
        let mut blocks = self.blocks.iter().peekable();
        let counts = (0..line_count).map(|line| {
            while stretches.next_if(|stretch| stretch.end <= line).is_some() {}
            if stretches
                .peek()
                .is_some_and(|stretch| stretch.start <= line)
            {
                return 0;
            }
            while blocks.next_if(|count| count.line < line).is_some() {}
            let around = blocks
                .peek()
                .filter(|count| count.line == line)
                .map_or(0, |count| count.above + count.below);
            around
                + if wrapped {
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

    /// The rows blocks take above and below line `line`; none when it does not show.
    fn blocks_of(&self, line: usize) -> (usize, usize) {
        if self.blocks.is_empty() || self.hidden.contains(line) {
            return (0, 0);
        }
        block_counts(&self.blocks, line)
    }

    /// The first row of the slot of line `line`, where the blocks above it begin. A line that
    /// does not show starts on the row of the next one that does.
    pub(crate) fn slot_start(&self, line: usize) -> usize {
        self.rows.as_ref().map_or(line, |rows| rows.sum(line))
    }

    /// The row after the slot of line `line`: where the next line's blocks begin.
    pub(crate) fn end_of(&self, line: usize) -> usize {
        self.slot_start(line + 1)
    }

    /// Rows in the slot of line `line`: its text and its blocks; none when it does not show.
    pub(crate) fn slot_rows(&self, line: usize) -> usize {
        self.end_of(line) - self.slot_start(line)
    }

    /// The row the text of line `line` starts on, after the blocks above it. A line that does
    /// not show starts on the row of the next one that does.
    pub(crate) fn start_of(&self, line: usize) -> usize {
        self.slot_start(line) + self.blocks_of(line).0
    }

    /// Rows the text of line `line` takes; none when it does not show.
    pub(crate) fn rows_of(&self, line: usize) -> usize {
        let (above, below) = self.blocks_of(line);
        self.slot_rows(line) - above - below
    }

    /// The line whose slot has `row` and which of the slot's rows that is.
    pub(crate) fn locate_slot(&self, row: usize) -> (usize, usize) {
        let Some(rows) = &self.rows else {
            return (row, 0);
        };
        let line = rows.reach(row).min(rows.len().saturating_sub(1));
        (line, row - rows.sum(line))
    }

    /// The line on `row` and which of its rows of text that is. A row of a block counts as the
    /// row of text next to it.
    pub(crate) fn locate(&self, row: usize) -> (usize, usize) {
        let (line, offset) = self.locate_slot(row);
        if self.blocks.is_empty() {
            return (line, offset);
        }
        let above = self.blocks_of(line).0;
        let last = self.rows_of(line).saturating_sub(1);
        (line, offset.saturating_sub(above).min(last))
    }

    /// The line on `row` and which of its rows of text that is, or `None` for a row of a block.
    pub(crate) fn text_at(&self, row: usize) -> Option<(usize, usize)> {
        let (line, offset) = self.locate_slot(row);
        if self.blocks.is_empty() {
            return Some((line, offset));
        }
        let above = self.blocks_of(line).0;
        let sub = offset.checked_sub(above)?;
        (sub < self.rows_of(line)).then_some((line, sub))
    }

    /// The lines that have a row among the display rows `rows`.
    pub(crate) fn lines_in(&self, rows: Range<usize>) -> Visible {
        let mut lines = Vec::new();
        if rows.is_empty() {
            return Visible(lines);
        }
        let mut line = self.locate(rows.start).0.min(self.line_count);
        while line < self.line_count && self.slot_start(line) < rows.end {
            lines.push(line);
            line = self.hidden.next_visible(line + 1);
        }
        Visible(lines)
    }
}

impl LineRows for RowMap {
    fn end_of(&self, line: usize) -> usize {
        Self::end_of(self, line)
    }

    /// The last line whose text starts on `row` or before: a row of the blocks above a line
    /// belongs to the line before it.
    fn line_at(&self, row: usize) -> usize {
        let (line, offset) = self.locate_slot(row);
        if offset < self.blocks_of(line).0 {
            self.hidden.prev_visible(line.saturating_sub(1))
        } else {
            line
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use vireo_editor_core::Edit;

    use crate::blocks::{Block, BlockRow, BlockSide, Owner};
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
        map.update(
            &Buffer::new(text),
            columns,
            4,
            &Inlays::default(),
            hidden,
            &Blocks::default(),
        );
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
        map.update(
            &buffer,
            Some(4),
            4,
            &inlays,
            &hide(1, 3),
            &Blocks::default(),
        );
        assert_eq!(map.total(), 2);
        // The long line is measured once it shows.
        map.update(&buffer, Some(4), 4, &inlays, &none, &Blocks::default());
        assert_eq!(map.rows_of(1), 3);
        assert_eq!(map.total(), 6);
        // Edits while folded remeasure what they touch.
        map.update(
            &buffer,
            Some(4),
            4,
            &inlays,
            &hide(1, 3),
            &Blocks::default(),
        );
        buffer
            .edit(vec![Edit {
                range: 2..2,
                text: "xxxxxxxx\n".to_owned(),
            }])
            .expect("valid edit");
        map.update(
            &buffer,
            Some(4),
            4,
            &inlays,
            &hide(1, 4),
            &Blocks::default(),
        );
        let mut fresh = RowMap::default();
        fresh.update(
            &buffer,
            Some(4),
            4,
            &inlays,
            &hide(1, 4),
            &Blocks::default(),
        );
        assert_eq!(starts(&map), starts(&fresh));
        map.update(&buffer, Some(4), 4, &inlays, &none, &Blocks::default());
        fresh.update(&buffer, Some(4), 4, &inlays, &none, &Blocks::default());
        assert_eq!(starts(&map), starts(&fresh));
        assert_eq!(map.total(), 1 + 2 + 3 + 1 + 1);
    }

    #[test]
    fn edits_remeasure_only_what_changed() {
        let mut buffer = Buffer::new("a\nb\nc");
        let mut map = RowMap::default();
        let none = HiddenLines::default();
        map.update(
            &buffer,
            Some(4),
            4,
            &Inlays::default(),
            &none,
            &Blocks::default(),
        );
        assert_eq!(map.total(), 3);
        buffer
            .edit(vec![Edit {
                range: 2..3,
                text: "abcdefgh\nz\ny".to_owned(),
            }])
            .expect("valid edit");
        map.update(
            &buffer,
            Some(4),
            4,
            &Inlays::default(),
            &none,
            &Blocks::default(),
        );
        let fresh = {
            let mut map = RowMap::default();
            map.update(
                &buffer,
                Some(4),
                4,
                &Inlays::default(),
                &none,
                &Blocks::default(),
            );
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
                    map.update(&buffer, columns, 4, &inlays, &folded, &Blocks::default());
                    let mut fresh = RowMap::default();
                    fresh.update(&buffer, columns, 4, &inlays, &folded, &Blocks::default());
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
            map.update(
                &buffer,
                Some(columns),
                4,
                &inlays,
                &none,
                &Blocks::default(),
            );
            for row in 0..buffer.line_count() {
                let hints = inlays.line(buffer.rope(), row);
                let breaks = breaks(buffer.line(row).chars(), 4, columns, &hints);
                assert_eq!(map.rows_of(row), breaks.len() + 1, "{row} at {columns}");
            }
        }
        // Hints that arrive later remeasure lines that no edit touched.
        let plain = {
            let mut plain = RowMap::default();
            plain.update(
                &buffer,
                Some(20),
                4,
                &Inlays::default(),
                &none,
                &Blocks::default(),
            );
            plain.total()
        };
        map.update(
            &buffer,
            Some(20),
            4,
            &Inlays::default(),
            &none,
            &Blocks::default(),
        );
        assert_eq!(map.total(), plain);
        inlays.set(
            &buffer,
            buffer.version(),
            vec![hint(0, "a very long label indeed", InlayKind::Other)],
        );
        map.update(&buffer, Some(20), 4, &inlays, &none, &Blocks::default());
        assert!(map.total() > plain);
        // And edits keep following them.
        buffer
            .edit(vec![Edit {
                range: 0..0,
                text: "x\n".to_owned(),
            }])
            .expect("valid edit");
        inlays.sync(&buffer);
        map.update(&buffer, Some(20), 4, &inlays, &none, &Blocks::default());
        let mut fresh = RowMap::default();
        fresh.update(&buffer, Some(20), 4, &inlays, &none, &Blocks::default());
        assert_eq!(starts(&map), starts(&fresh));
    }

    // ---- block rows ----

    /// Blocks of `(line, above, below)` rows, as one owner gave them.
    fn blocks_for(buffer: &Buffer, rows: &[(usize, usize, usize)]) -> Blocks {
        let mut blocks = Blocks::default();
        set_blocks(&mut blocks, buffer, rows);
        blocks
    }

    fn set_blocks(blocks: &mut Blocks, buffer: &Buffer, rows: &[(usize, usize, usize)]) {
        let block = |id, line, side, count: usize| Block {
            id,
            line,
            side,
            rows: vec![BlockRow::default(); count],
        };
        let mut list = Vec::new();
        for (id, &(line, above, below)) in rows.iter().enumerate() {
            if above > 0 {
                list.push(block(id, line, BlockSide::Above, above));
            }
            if below > 0 {
                list.push(block(id, line, BlockSide::Below, below));
            }
        }
        blocks.set(buffer, Owner::Named("test".into()), buffer.version(), list);
    }

    fn map_with(
        text: &str,
        columns: Option<usize>,
        hidden: &HiddenLines,
        rows: &[(usize, usize, usize)],
    ) -> RowMap {
        let buffer = Buffer::new(text);
        let blocks = blocks_for(&buffer, rows);
        let mut map = RowMap::default();
        map.update(&buffer, columns, 4, &Inlays::default(), hidden, &blocks);
        map
    }

    #[test]
    fn blocks_take_rows_around_the_text_of_their_line() {
        // Line 1 has two rows above and one below; line 3 has one above.
        let map = map_with(
            "a\nb\nc\nd\ne",
            None,
            &HiddenLines::default(),
            &[(1, 2, 1), (3, 1, 0)],
        );
        assert_eq!(map.total(), 5 + 4);
        let slots: Vec<_> = (0..=5).map(|line| map.slot_start(line)).collect();
        assert_eq!(slots, [0, 1, 5, 6, 8, 9]);
        let texts: Vec<_> = (0..5).map(|line| map.start_of(line)).collect();
        assert_eq!(texts, [0, 3, 5, 7, 8]);
        assert_eq!((map.slot_rows(1), map.rows_of(1), map.end_of(1)), (4, 1, 5));
        assert_eq!((map.rows_of(0), map.rows_of(3)), (1, 1));
    }

    #[test]
    fn rows_of_blocks_count_as_the_nearest_row_of_text() {
        let map = map_with("a\nb\nc", None, &HiddenLines::default(), &[(1, 2, 1)]);
        // Rows: 0 `a`, 1 and 2 above `b`, 3 `b`, 4 below `b`, 5 `c`.
        let located: Vec<_> = (0..6).map(|row| map.locate(row)).collect();
        assert_eq!(located, [(0, 0), (1, 0), (1, 0), (1, 0), (1, 0), (2, 0)]);
        let text: Vec<_> = (0..6).map(|row| map.text_at(row)).collect();
        assert_eq!(
            text,
            [Some((0, 0)), None, None, Some((1, 0)), None, Some((2, 0))]
        );
        assert_eq!(map.locate_slot(2), (1, 1));
        assert_eq!(map.locate_slot(4), (1, 3));
    }

    #[test]
    fn a_block_below_a_wrapped_line_sits_after_all_its_rows() {
        let map = map_with(
            "abcdefghij\nxy",
            Some(4),
            &HiddenLines::default(),
            &[(0, 1, 2)],
        );
        // One row above, three of text, two below, then `xy`.
        assert_eq!((map.start_of(0), map.rows_of(0), map.end_of(0)), (1, 3, 6));
        assert_eq!(map.start_of(1), 6);
        assert_eq!(map.locate(3), (0, 2));
        assert_eq!(map.locate(5), (0, 2));
        assert_eq!(map.text_at(5), None);
    }

    #[test]
    fn blocks_on_folded_lines_are_not_shown() {
        let map = map_with(
            "a\nb\nc\nd",
            None,
            &hide(1, 3),
            &[(1, 2, 0), (2, 0, 3), (3, 1, 0)],
        );
        // `a`, then (folded away) b and c, then one row above `d` and `d`.
        assert_eq!(map.total(), 3);
        assert_eq!(
            (map.rows_of(1), map.slot_rows(1), map.slot_rows(2)),
            (0, 0, 0)
        );
        assert_eq!((map.start_of(3), map.slot_start(3)), (2, 1));
        assert_eq!(map.lines_in(0..3), Visible::new(vec![0, 3]));
    }

    #[test]
    fn lines_in_includes_a_line_whose_block_is_in_view() {
        let map = map_with(
            "a\nb\nc",
            None,
            &HiddenLines::default(),
            &[(1, 3, 0), (0, 0, 2)],
        );
        // Rows: 0 `a`, 1-2 below `a`, 3-5 above `b`, 6 `b`, 7 `c`.
        assert_eq!(map.lines_in(1..3), Visible::new(vec![0]));
        assert_eq!(map.lines_in(3..4), Visible::new(vec![1]));
        assert_eq!(map.lines_in(2..7), Visible::new(vec![0, 1]));
        assert_eq!(map.lines_in(6..8), Visible::new(vec![1, 2]));
    }

    #[test]
    fn rows_above_a_line_belong_to_the_line_before_for_the_pinned_headers() {
        let map = map_with("a\nb\nc", None, &HiddenLines::default(), &[(1, 2, 0)]);
        let at: Vec<_> = (0..5).map(|row| LineRows::line_at(&map, row)).collect();
        assert_eq!(at, [0, 0, 0, 1, 2]);
        assert_eq!(LineRows::end_of(&map, 0), 1);
        assert_eq!(LineRows::end_of(&map, 1), 4);
    }

    #[test]
    fn changing_only_the_blocks_moves_the_rows_without_measuring() {
        let buffer = Buffer::new("a\nb\nc\nd");
        let mut blocks = Blocks::default();
        let mut map = RowMap::default();
        let none = HiddenLines::default();
        let inlays = Inlays::default();
        for rows in [
            vec![(1, 1, 0)],
            vec![(1, 1, 0), (2, 0, 2)],
            vec![(2, 0, 2), (3, 3, 0)],
            vec![],
        ] {
            set_blocks(&mut blocks, &buffer, &rows);
            map.update(&buffer, None, 4, &inlays, &none, &blocks);
            let mut fresh = RowMap::default();
            fresh.update(&buffer, None, 4, &inlays, &none, &blocks);
            assert_eq!(starts(&map), starts(&fresh), "{rows:?}");
            assert_eq!(map.total(), fresh.total());
        }
        assert_eq!(map.total(), 4);
    }

    /// The first row of every slot and of every line's text, and then the total.
    fn slots(map: &RowMap) -> Vec<(usize, usize)> {
        (0..=map.line_count)
            .map(|line| (map.slot_start(line), map.start_of(line)))
            .collect()
    }

    #[test]
    fn rows_follow_random_edits_folds_and_blocks_as_if_measured_afresh() {
        let mut rng = Rng::new(0xb10c);
        let inlays = Inlays::default();
        for columns in [None, Some(5)] {
            for round in 0..200 {
                let mut buffer = Buffer::new(&numbered_lines(3 + rng.below(40)));
                let mut blocks = Blocks::default();
                let mut map = RowMap::default();
                let mut folded = HiddenLines::default();
                for step in 0..10 {
                    if step % 3 == 0 {
                        let start = 1 + rng.below(buffer.line_count());
                        let end = (start + 1 + rng.below(10)).min(buffer.line_count());
                        folded = HiddenLines::new((start < end).then_some(start..end));
                    }
                    if step % 2 == 0 {
                        let rows: Vec<(usize, usize, usize)> = (0..rng.below(6))
                            .map(|_| (rng.below(buffer.line_count()), rng.below(3), rng.below(3)))
                            .collect();
                        let mut sorted = rows;
                        sorted.sort_unstable_by_key(|row| row.0);
                        sorted.dedup_by_key(|row| row.0);
                        set_blocks(&mut blocks, &buffer, &sorted);
                    }
                    blocks.sync(&buffer);
                    map.update(&buffer, columns, 4, &inlays, &folded, &blocks);
                    let mut fresh = RowMap::default();
                    fresh.update(&buffer, columns, 4, &inlays, &folded, &blocks);
                    assert_eq!(slots(&map), slots(&fresh), "{columns:?} {round} {step}");
                    for row in 0..fresh.total() {
                        assert_eq!(map.locate(row), fresh.locate(row));
                        assert_eq!(map.text_at(row), fresh.text_at(row));
                    }
                    // The rows of the slots add up to the total.
                    let line_count = buffer.line_count();
                    assert_eq!(map.slot_start(line_count), map.total());
                    if rng.below(4) == 0 {
                        random_edits(&mut rng, &mut buffer, 1);
                    } else {
                        random_typing(&mut rng, &mut buffer);
                    }
                }
            }
        }
    }

    /// Prints what block rows cost in a large file: a lens above every hundredth line. Run with
    /// `--release --ignored --nocapture`.
    #[test]
    #[ignore = "timing report"]
    fn timing_of_blocks_in_a_large_file() {
        let line = "    let value = compute(alpha, beta, gamma) + other(delta);
";
        let text = line.repeat(100_000);
        let mut buffer = Buffer::new(&text);
        let inlays = Inlays::default();
        let none = HiddenLines::default();
        let lenses: Vec<(usize, usize, usize)> = (0..1000).map(|n| (n * 100, 1, 0)).collect();
        let mut blocks = Blocks::default();
        let start = Instant::now();
        set_blocks(&mut blocks, &buffer, &lenses);
        println!("setting 1,000 lenses: {:?}", start.elapsed());
        for (label, columns) in [("no wrap", None), ("wrap", Some(80))] {
            let mut map = RowMap::default();
            let start = Instant::now();
            map.update(&buffer, columns, 4, &inlays, &none, &blocks);
            let first = start.elapsed();
            let start = Instant::now();
            for _ in 0..1000 {
                map.update(&buffer, columns, 4, &inlays, &none, &blocks);
            }
            let idle = start.elapsed() / 1000;
            // Typing within a line keeps the rows as they are.
            buffer
                .edit(vec![Edit {
                    range: 5000..5000,
                    text: "x".to_owned(),
                }])
                .expect("valid edit");
            blocks.sync(&buffer);
            let start = Instant::now();
            map.update(&buffer, columns, 4, &inlays, &none, &blocks);
            let typed = start.elapsed();
            // A line break moves every lens below it.
            buffer
                .edit(vec![Edit {
                    range: 5000..5000,
                    text: "
"
                    .to_owned(),
                }])
                .expect("valid edit");
            let start = Instant::now();
            blocks.sync(&buffer);
            let synced = start.elapsed();
            let start = Instant::now();
            map.update(&buffer, columns, 4, &inlays, &none, &blocks);
            let broken = start.elapsed();
            let start = Instant::now();
            let mut seen = 0;
            for step in 0..1000 {
                let rows = map.total() / 1000 * step;
                seen += map.lines_in(rows..rows + 50).iter().count();
                seen += map.text_at(rows).map_or(0, |(line, _)| line);
            }
            let frames = start.elapsed() / 1000;
            println!(
                "{label}: first {first:?}, idle {idle:?}, typing {typed:?}, line break: blocks                  {synced:?} and rows {broken:?}, a frame's lookups {frames:?} ({seen})"
            );
        }
        // The same change of the lenses alone, as when a provider answers again.
        let mut map = RowMap::default();
        map.update(&buffer, None, 4, &inlays, &none, &blocks);
        let fewer: Vec<_> = lenses.iter().step_by(2).copied().collect();
        let mut changed = Blocks::default();
        set_blocks(&mut changed, &buffer, &fewer);
        let start = Instant::now();
        map.update(&buffer, None, 4, &inlays, &none, &changed);
        println!("500 lenses go: {:?}", start.elapsed());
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
            map.update(&buffer, columns, 4, &inlays, &hidden, &Blocks::default());
            let first = start.elapsed();
            let start = Instant::now();
            for _ in 0..100 {
                map.update(&buffer, columns, 4, &inlays, &hidden, &Blocks::default());
            }
            let idle = start.elapsed() / 100;
            buffer
                .edit(vec![Edit {
                    range: 5000..5000,
                    text: "x".to_owned(),
                }])
                .expect("valid edit");
            let start = Instant::now();
            map.update(&buffer, columns, 4, &inlays, &hidden, &Blocks::default());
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
