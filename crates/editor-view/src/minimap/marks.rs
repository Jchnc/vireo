//! What the minimap marks besides the text: changes since the last commit, problems, find
//! matches and selections.
//!
//! Every mark is found from what lies in the part of the file the minimap shows, by bisection
//! where the data is ordered; a file whose minimap is a sample of it is thinned to
//! [`MAX_MARKS`] of each kind. So the work of a frame follows the height of the minimap, not the
//! size of the file or the count of matches.

use std::ops::Range;

use vireo_ui::gpui::{Context, Hsla};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::{Metrics, PADDING};
use crate::element::Mark;
use crate::features::{LineChangeKind, Severity, severity_color};
use crate::find::FindBar;
use crate::geometry::count_f32;
use crate::rows::RowMap;
use crate::view::EditorView;

/// The most marks of one kind a frame draws.
const MAX_MARKS: usize = 2048;
/// Width of the lanes for changes and problems along the edges, and their distance from them.
const LANE_WIDTH: f32 = 2.0;
const LANE_INSET: f32 = 2.0;
/// Longest a find match is drawn, in columns.
const MAX_MATCH_COLUMNS: usize = 40;
/// How much of its color each kind of mark keeps.
const BAND_OPACITY: f32 = 0.55;
const MATCH_OPACITY: f32 = 0.8;
const CURRENT_MATCH_OPACITY: f32 = 1.0;

/// The marks of a frame, those drawn under the text and those over it.
#[derive(Default)]
pub(crate) struct Marks {
    pub under: Vec<Mark>,
    pub over: Vec<Mark>,
}

/// `items`, thinned by taking every few of them when there are more than [`MAX_MARKS`].
pub(crate) fn thinned<T>(items: &[T]) -> impl Iterator<Item = &T> {
    items.iter().step_by(items.len().div_ceil(MAX_MARKS).max(1))
}

/// The display rows of lines `lines`; at least one, as a line folded away has none and so
/// stands for the row of the line that shows after it.
pub(crate) fn rows_of_lines(rows: &RowMap, lines: Range<usize>) -> Range<usize> {
    let start = rows.start_of(lines.start);
    start..rows.start_of(lines.end).max(start + 1)
}

/// How the lines are placed in a row of a wrapped line: the row of the line a column falls on
/// and the column on it.
pub(crate) fn place_column(rows: &RowMap, line: usize, column: usize) -> (usize, usize) {
    match rows.columns() {
        Some(wrap) => {
            let sub = (column / wrap).min(rows.rows_of(line).saturating_sub(1));
            (rows.start_of(line) + sub, column % wrap)
        }
        None => (rows.start_of(line), column),
    }
}

impl EditorView {
    /// The marks for the minimap of `metrics`, `width` pixels wide with room for `columns`.
    pub(crate) fn minimap_marks(
        &self,
        metrics: &Metrics,
        (width, columns): (f32, usize),
        cx: &Context<Self>,
    ) -> Marks {
        let lines = self.minimap_lines(metrics);
        let mut marks = Marks {
            under: self.selection_marks(metrics, width, cx),
            over: self.change_marks(metrics, &lines, cx),
        };
        marks.over.extend(self.problem_marks(metrics, width, cx));
        marks
            .over
            .extend(self.match_marks(metrics, &lines, columns, cx));
        marks
    }

    /// The lines whose rows the minimap shows, from the first to the last.
    fn minimap_lines(&self, metrics: &Metrics) -> Range<usize> {
        let window = metrics.window();
        if window.is_empty() {
            return 0..0;
        }
        let first = self.rows.locate(window.start).0;
        let last = self.rows.locate(window.end - 1).0;
        first..last + 1
    }

    /// Bars in the left lane for the lines changed since the last commit.
    fn change_marks(
        &self,
        metrics: &Metrics,
        lines: &Range<usize>,
        cx: &Context<Self>,
    ) -> Vec<Mark> {
        let colors = &cx.vireo_theme().colors;
        let hunks = &self.changes.hunks;
        let from = hunks.partition_point(|hunk| (hunk.rows.end as usize) < lines.start);
        let to = hunks.partition_point(|hunk| (hunk.rows.start as usize) <= lines.end);
        thinned(&hunks[from..to.max(from)])
            .filter_map(|hunk| {
                let (start, end) = (hunk.rows.start as usize, hunk.rows.end as usize);
                let (y, height) = metrics.span_of(rows_of_lines(&self.rows, start..end))?;
                let tone = match hunk.kind {
                    LineChangeKind::Added => colors.success,
                    LineChangeKind::Modified => colors.accent,
                    LineChangeKind::Deleted => colors.error,
                };
                Some(Mark::new(
                    LANE_INSET,
                    y,
                    LANE_WIDTH,
                    height,
                    color(tone).into(),
                ))
            })
            .collect()
    }

    /// Ticks in the right lane for the diagnostics, the most serious of those on a row.
    fn problem_marks(&self, metrics: &Metrics, width: f32, cx: &Context<Self>) -> Vec<Mark> {
        let buffer = self.editor.buffer();
        let diagnostics = self.features.current(&buffer);
        let mut found: Vec<(usize, Severity)> = thinned(&diagnostics)
            .filter_map(|diagnostic| {
                let line = buffer.offset_to_point(diagnostic.range.start).row;
                let row = self.rows.start_of(line);
                Some((metrics.cell_row_of(row)?, diagnostic.severity))
            })
            .collect();
        found.sort_unstable();
        found.dedup_by_key(|(cell_row, _)| *cell_row);
        found
            .into_iter()
            .map(|(cell_row, severity)| {
                let tone = severity_color(severity, cx);
                let height = metrics.cell * 2.0;
                Mark::new(
                    width - LANE_INSET - LANE_WIDTH,
                    metrics.y_of(cell_row),
                    LANE_WIDTH,
                    height,
                    tone,
                )
            })
            .collect()
    }

    /// Blocks where the text found by the search is, the current match brightest.
    fn match_marks(
        &self,
        metrics: &Metrics,
        lines: &Range<usize>,
        columns: usize,
        cx: &Context<Self>,
    ) -> Vec<Mark> {
        let Some(found) = self.find.as_ref().map(FindBar::found) else {
            return Vec::new();
        };
        let buffer = self.editor.buffer();
        let rope = buffer.rope();
        let tone: Hsla = color(cx.vireo_theme().colors.accent).into();
        let (first, last) = (
            rope.line_to_byte(lines.start.min(rope.len_lines())),
            rope.line_to_byte(lines.end.min(rope.len_lines())),
        );
        let matches: Vec<_> = if metrics.stride > 1 {
            thinned(found.matches())
                .map(|range| (range, false))
                .collect()
        } else {
            found.within(first, last).collect()
        };
        matches
            .into_iter()
            .filter_map(|(range, current)| {
                let at = buffer.offset_to_point(range.start);
                let (row, column) = place_column(&self.rows, at.row, at.column);
                let (y, height) = metrics.span_of(row..row + 1)?;
                let len = (range.end - range.start).clamp(1, MAX_MATCH_COLUMNS);
                let shown = columns.checked_sub(column).filter(|room| *room > 0)?;
                let opacity = if current {
                    CURRENT_MATCH_OPACITY
                } else {
                    MATCH_OPACITY
                };
                Some(Mark::new(
                    PADDING + count_f32(column) * metrics.cell,
                    y,
                    count_f32(len.min(shown)) * metrics.cell,
                    height,
                    tone.opacity(opacity),
                ))
            })
            .collect()
    }

    /// Bands behind the rows of the selections.
    fn selection_marks(&self, metrics: &Metrics, width: f32, cx: &Context<Self>) -> Vec<Mark> {
        let buffer = self.editor.buffer();
        let tone = Hsla::from(color(cx.vireo_theme().colors.selection)).opacity(BAND_OPACITY);
        let selections: Vec<_> = self.editor.selections().iter().collect();
        thinned(&selections)
            .filter(|selection| !selection.is_empty())
            .filter_map(|selection| {
                let range = selection.range();
                let first = buffer.offset_to_point(range.start).row;
                let last = buffer.offset_to_point(range.end).row;
                let (y, height) = metrics.span_of(rows_of_lines(&self.rows, first..last + 1))?;
                Some(Mark::new(1.0, y, width - 1.0, height, tone))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::Buffer;

    use super::*;
    use crate::blocks::Blocks;
    use crate::inlays::Inlays;
    use crate::rows::HiddenLines;

    fn map(text: &str, columns: Option<usize>, hidden: &HiddenLines) -> RowMap {
        let buffer = Buffer::new(text);
        let mut map = RowMap::default();
        map.update(
            &buffer,
            columns,
            4,
            &Inlays::default(),
            hidden,
            &Blocks::default(),
        );
        map
    }

    #[test]
    fn lines_map_to_their_rows() {
        let plain = map("a\nb\nc\nd\ne\n", None, &HiddenLines::default());
        assert_eq!(rows_of_lines(&plain, 1..3), 1..3);
        assert_eq!(rows_of_lines(&plain, 4..5), 4..5);
    }

    #[test]
    fn folded_lines_have_no_rows_of_their_own() {
        // Lines 2 to 4 are folded away.
        let folded = map(
            "a\nb\nc\nd\ne\nf\ng\n",
            None,
            &HiddenLines::new(std::iter::once(2..5)),
        );
        // What follows the fold moves up; the fold itself stands for one row.
        assert_eq!(rows_of_lines(&folded, 1..6), 1..3);
        assert_eq!(rows_of_lines(&folded, 2..5), 2..3);
        assert_eq!(rows_of_lines(&folded, 5..6), 2..3);
    }

    #[test]
    fn a_wrapped_line_takes_several_rows_and_a_column_finds_its_row() {
        let wrapped = map(
            "aaaa bbbb cccc dddd\nx\n",
            Some(10),
            &HiddenLines::default(),
        );
        assert_eq!(rows_of_lines(&wrapped, 0..1), 0..2);
        assert_eq!(rows_of_lines(&wrapped, 1..2), 2..3);
        assert_eq!(place_column(&wrapped, 0, 3), (0, 3));
        assert_eq!(place_column(&wrapped, 0, 12), (1, 2));
        // A column past the last row stays on it.
        assert_eq!(place_column(&wrapped, 0, 95).0, 1);
        assert_eq!(place_column(&wrapped, 1, 0), (2, 0));
        let plain = map("aaaa bbbb cccc dddd\n", None, &HiddenLines::default());
        assert_eq!(place_column(&plain, 0, 12), (0, 12));
    }

    #[test]
    fn a_crowd_of_marks_is_thinned_and_a_few_are_kept() {
        let few: Vec<usize> = (0..100).collect();
        assert_eq!(thinned(&few).count(), 100);
        let many: Vec<usize> = (0..1_000_000).collect();
        let kept: Vec<_> = thinned(&many).collect();
        assert!(kept.len() <= MAX_MARKS && kept.len() > MAX_MARKS / 2);
        // The first is always kept, and the rest are spread over the whole.
        assert_eq!(*kept[0], 0);
        assert!(*kept[kept.len() - 1] > 900_000);
        assert_eq!(thinned::<usize>(&[]).count(), 0);
    }
}
