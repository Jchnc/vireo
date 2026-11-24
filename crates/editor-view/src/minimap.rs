//! The minimap: a small picture of the whole text along the right edge of the editor, with a
//! slider over the part in view.
//!
//! This module holds the geometry: how many display rows each minimap row stands for, which of
//! them show, where the slider is and which row a click means. It works on numbers alone, so
//! nothing here depends on the size of the file but the count of rows it is given.

use std::ops::Range;

use crate::geometry::{count_f32, floor_index, scroll_for_thumb};

mod marks;
mod tiles;
mod view;

pub(crate) use tiles::{Block, LineBlocks, PLAIN, Shape, Source, Tiles};

/// What the view keeps for its minimap.
#[derive(Default)]
pub(crate) struct MinimapState {
    /// Whether the pointer is over the minimap.
    pub hover: bool,
    /// What each line draws, kept between frames.
    pub tiles: Tiles,
}

/// Columns of text the minimap draws; the rest of a long line is cut off.
pub(crate) const COLUMNS: usize = 90;
/// Room kept around the text, and the lanes for marks that live in it.
pub(crate) const PADDING: f32 = 6.0;
/// Narrowest editor that gets a minimap; a narrower one needs all its room for the text.
const MIN_EDITOR_WIDTH: f32 = 420.0;
/// The most of the editor's width the minimap may take.
const MAX_SHARE: f32 = 0.25;
/// Past this many display rows the minimap shows a sample of the rows rather than every one, so
/// the whole file fits and stays a picture of all of it.
pub(crate) const COARSE_ROWS: usize = 50_000;
/// Shortest slider, so there is always something to grab.
const MIN_SLIDER: f32 = 12.0;
/// A minimap row is this many cells high: two for the blocks and one of air.
const ROW_CELLS: f32 = 3.0;

/// Width of the minimap in an editor `editor_width` wide, in pixels; none when the editor is too
/// narrow to spare it. A cell is `scale` pixels, and a column of text is one cell wide.
pub(crate) fn width(scale: usize, editor_width: f32) -> Option<f32> {
    if editor_width < MIN_EDITOR_WIDTH {
        return None;
    }
    let wanted = count_f32(COLUMNS * scale) + 2.0 * PADDING;
    Some(wanted.min((editor_width * MAX_SHARE).floor()))
}

/// What the minimap is asked to show.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Input {
    /// Pixels for each column of text, from 1 to 3.
    pub scale: usize,
    /// Height of the minimap in pixels.
    pub height: f32,
    /// Display rows in the text.
    pub rows: usize,
    /// Pixels a row takes in the editor.
    pub line_height: f32,
    /// How far the editor is scrolled, and how far it can be.
    pub scroll: f32,
    pub max_scroll: f32,
    /// Height of the editor's viewport in pixels.
    pub viewport: f32,
}

/// Where everything is in the minimap, for one state of the editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Metrics {
    /// Pixels for each column of text.
    pub cell: f32,
    /// Pixels from one minimap row to the next.
    pub pitch: f32,
    /// Display rows each minimap row stands for: one, or more for a file too large to draw whole.
    pub stride: usize,
    /// The first minimap row in view. The minimap scrolls along with the editor when the text is
    /// taller than it is.
    pub top: usize,
    /// Minimap rows that fit.
    pub capacity: usize,
    /// Where the slider starts and how long it is, in pixels from the top.
    pub slider: (f32, f32),
    /// How far the slider can travel, including its own length.
    pub track: f32,
    rows: usize,
    line_height: f32,
    max_scroll: f32,
}

impl Metrics {
    pub(crate) fn new(input: Input) -> Self {
        let cell = count_f32(input.scale.max(1));
        let pitch = cell * ROW_CELLS;
        let capacity = floor_index(input.height / pitch).max(1);
        let line_height = input.line_height.max(1.0);
        let viewport_rows = input.viewport / line_height;
        // What the scroll range covers, in display rows: the top row can rise to the last row.
        let extent_rows = input.max_scroll / line_height + viewport_rows;
        let stride = if input.rows > COARSE_ROWS {
            floor_index((extent_rows / count_f32(capacity)).ceil()).max(1)
        } else {
            1
        };
        let extent = extent_rows / count_f32(stride);
        let fraction = if input.max_scroll > 0.0 {
            (input.scroll / input.max_scroll).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let spare = extent - count_f32(capacity);
        let top = if spare > 0.0 {
            floor_index((fraction * spare).round())
        } else {
            0
        };
        let track = extent.min(count_f32(capacity)) * pitch;
        let length = (viewport_rows / count_f32(stride) * pitch)
            .max(MIN_SLIDER)
            .min(track);
        Self {
            cell,
            pitch,
            stride,
            top,
            capacity,
            slider: (fraction * (track - length).max(0.0), length),
            track,
            rows: input.rows,
            line_height,
            max_scroll: input.max_scroll,
        }
    }

    /// The display row a minimap row draws: the first of the rows it stands for, or the middle one
    /// when it stands for several.
    pub(crate) fn row_drawn(&self, cell_row: usize) -> usize {
        (cell_row * self.stride + self.stride / 2).min(self.rows.saturating_sub(1))
    }

    /// The minimap row that shows display row `row`, if it is in view.
    pub(crate) fn cell_row_of(&self, row: usize) -> Option<usize> {
        let cell_row = row / self.stride;
        (self.top..self.top + self.capacity)
            .contains(&cell_row)
            .then_some(cell_row)
    }

    /// The display rows the minimap shows, as a whole or sampled.
    pub(crate) fn window(&self) -> Range<usize> {
        let end = ((self.top + self.capacity) * self.stride).min(self.rows);
        (self.top * self.stride).min(end)..end
    }

    /// Where the display rows `rows` are in the minimap, as the pixel they start at from its top
    /// and the height they cover, never less than a row's blocks; none when out of view.
    pub(crate) fn span_of(&self, rows: Range<usize>) -> Option<(f32, f32)> {
        let first = (rows.start / self.stride).max(self.top);
        let last = rows
            .end
            .max(rows.start + 1)
            .div_ceil(self.stride)
            .min(self.top + self.capacity);
        (first < last).then(|| {
            (
                self.y_of(first),
                count_f32(last - first) * self.pitch - self.cell,
            )
        })
    }

    /// Pixels from the top of the minimap to the top of minimap row `cell_row`.
    pub(crate) fn y_of(&self, cell_row: usize) -> f32 {
        count_f32(cell_row.saturating_sub(self.top)) * self.pitch
    }

    /// The minimap rows in view, from the top.
    pub(crate) fn visible(&self) -> Range<usize> {
        let end = self
            .rows
            .div_ceil(self.stride)
            .min(self.top + self.capacity);
        self.top..end.max(self.top)
    }

    /// The display row under pixel `y` from the top of the minimap.
    pub(crate) fn row_at(&self, y: f32) -> usize {
        self.row_drawn(self.top + floor_index(y / self.pitch))
    }

    /// Whether pixel `y` from the top is on the slider.
    pub(crate) fn on_slider(&self, y: f32) -> bool {
        (self.slider.0..=self.slider.0 + self.slider.1).contains(&y)
    }

    /// The scroll that puts the row under pixel `y` in the middle of the editor.
    pub(crate) fn scroll_for_click(&self, y: f32, viewport: f32) -> f32 {
        let middle = count_f32(self.row_at(y)) + 0.5;
        (middle * self.line_height - viewport / 2.0).clamp(0.0, self.max_scroll.max(0.0))
    }

    /// The scroll for a slider whose top is at pixel `start` from the top of the minimap.
    pub(crate) fn scroll_for_slider(&self, start: f32) -> f32 {
        scroll_for_thumb(start, self.slider.1, self.track, self.max_scroll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: f32 = 20.0;

    fn input(rows: usize, scroll: f32) -> Input {
        Input {
            scale: 1,
            height: 600.0,
            rows,
            line_height: LINE,
            scroll,
            max_scroll: count_f32(rows - 1) * LINE,
            viewport: 600.0,
        }
    }

    #[test]
    fn a_narrow_editor_gets_no_minimap_and_a_wide_one_a_capped_one() {
        assert_eq!(width(1, 300.0), None);
        let wide = width(1, 1600.0).expect("room");
        assert!((wide - (count_f32(COLUMNS) + 2.0 * PADDING)).abs() < f32::EPSILON);
        // Larger scales grow it, up to a share of the editor.
        assert!((width(3, 1600.0).expect("room") - 282.0).abs() < f32::EPSILON);
        assert!((width(3, 800.0).expect("room") - 200.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_short_file_is_drawn_from_the_top_with_a_slider_as_tall_as_the_view() {
        // 100 rows of 3 pixels: 300 pixels, and the viewport shows 30 of them.
        let metrics = Metrics::new(input(100, 0.0));
        assert_eq!((metrics.stride, metrics.top), (1, 0));
        assert!((metrics.slider.0).abs() < f32::EPSILON);
        assert!((metrics.slider.1 - 90.0).abs() < 0.01);
        // Scrolled to the end the slider reaches the end of what is drawn.
        let end = Metrics::new(input(100, 99.0 * LINE));
        assert_eq!(end.top, 0);
        assert!((end.slider.0 + end.slider.1 - end.track).abs() < 0.01);
        assert!(end.track <= 600.0 + 0.01);
    }

    #[test]
    fn a_tall_file_scrolls_the_minimap_along_and_keeps_the_slider_inside() {
        let rows = 10_000;
        let start = Metrics::new(input(rows, 0.0));
        let end = Metrics::new(input(rows, count_f32(rows - 1) * LINE));
        let middle = Metrics::new(input(rows, count_f32(rows - 1) * LINE / 2.0));
        assert_eq!(start.top, 0);
        assert!(middle.top > 0 && middle.top < end.top);
        // 600 pixels hold 200 rows at 3 pixels each.
        assert_eq!(start.capacity, 200);
        assert_eq!(start.visible(), 0..200);
        assert_eq!(end.visible().len(), end.capacity.min(rows - end.top));
        assert!((end.slider.0 + end.slider.1 - 600.0).abs() < 0.01);
        // 600 pixels hold 200 rows at 3 pixels each; the minimap never scrolls past the last.
        assert!(end.top + 200 <= rows + 30);
    }

    #[test]
    fn clicks_map_to_the_row_under_the_pointer() {
        let metrics = Metrics::new(input(1000, 0.0));
        assert_eq!(metrics.row_at(0.0), 0);
        assert_eq!(metrics.row_at(2.9), 0);
        assert_eq!(metrics.row_at(3.0), 1);
        assert_eq!(metrics.row_at(299.0), 99);
        // Below the text, the last row.
        let short = Metrics::new(input(10, 0.0));
        assert_eq!(short.row_at(500.0), 9);
        assert!((metrics.y_of(99) - 297.0).abs() < f32::EPSILON);
        // Scrolled along, rows are counted from the top of what shows.
        let far = Metrics::new(input(10_000, 5_000.0 * LINE));
        assert!(far.top > 0);
        assert_eq!(far.row_at(0.0), far.top);
        assert!((far.y_of(far.top + 10) - 30.0).abs() < f32::EPSILON);
    }

    #[test]
    fn rows_have_a_place_in_the_minimap_only_while_in_view() {
        let metrics = Metrics::new(input(1000, 0.0));
        assert_eq!(metrics.cell_row_of(99), Some(99));
        assert_eq!(metrics.cell_row_of(500), None);
        assert_eq!(metrics.window(), 0..200);
        // Two rows are 5 pixels of blocks and a gap, the same as two minimap rows less one cell.
        let (y, height) = metrics.span_of(10..12).expect("in view");
        assert!((y - 30.0).abs() < f32::EPSILON && (height - 5.0).abs() < f32::EPSILON);
        // An empty range, such as removed lines, still shows one row.
        assert!((metrics.span_of(4..4).expect("in view").1 - 2.0).abs() < f32::EPSILON);
        assert_eq!(metrics.span_of(300..310), None);
        // A range that starts above the view is cut at its top.
        let far = Metrics::new(input(10_000, 5_000.0 * LINE));
        let (y, _) = far.span_of(0..far.top + 3).expect("its end is in view");
        assert!(y.abs() < f32::EPSILON);
    }

    #[test]
    fn a_sampled_minimap_groups_rows_into_its_own() {
        let rows = 1_000_000;
        let metrics = Metrics::new(input(rows, 0.0));
        assert!(metrics.stride > 1);
        assert_eq!(metrics.window().end, rows);
        // Rows of one group share a place; the next group is a minimap row below.
        let stride = metrics.stride;
        assert_eq!(metrics.cell_row_of(0), metrics.cell_row_of(stride - 1));
        assert_eq!(metrics.cell_row_of(stride), Some(1));
        let (y, height) = metrics.span_of(0..2 * stride).expect("in view");
        assert!(y.abs() < f32::EPSILON && (height - 5.0).abs() < f32::EPSILON);
        assert!(metrics.cell_row_of(rows - 1).is_some());
    }

    #[test]
    fn a_click_centres_its_row_in_the_editor() {
        let metrics = Metrics::new(input(1000, 0.0));
        // Row 100 is at pixel 300; its middle is centred in a viewport of 600 pixels.
        let scroll = metrics.scroll_for_click(300.0, 600.0);
        assert!((scroll - (100.5 * LINE - 300.0)).abs() < 0.01);
        // Near the top it stops at the top; at the end it centres the last row.
        assert!(metrics.scroll_for_click(3.0, 600.0).abs() < f32::EPSILON);
        let max = 999.0 * LINE;
        let far = Metrics::new(input(1000, max));
        let last = far.scroll_for_click(10_000.0, 600.0);
        assert!((last - (999.5 * LINE - 300.0)).abs() < 0.01);
    }

    #[test]
    fn dragging_the_slider_covers_the_whole_scroll_range() {
        for rows in [100, 10_000, 200_000] {
            let metrics = Metrics::new(input(rows, 0.0));
            let max = count_f32(rows - 1) * LINE;
            assert!(metrics.scroll_for_slider(0.0).abs() < f32::EPSILON);
            let end = metrics.scroll_for_slider(metrics.track - metrics.slider.1);
            assert!((end - max).abs() < 1.0, "{rows} rows: {end} of {max}");
            // The slider is where dragging it to its own position would put the scroll.
            let scroll = max / 3.0;
            let placed = Metrics::new(input(rows, scroll));
            let back = placed.scroll_for_slider(placed.slider.0);
            assert!((back - scroll).abs() < 1.0, "{rows} rows");
        }
    }

    #[test]
    fn a_huge_file_is_sampled_to_fit() {
        let rows = 1_000_000;
        let metrics = Metrics::new(input(rows, 0.0));
        assert!(metrics.stride > 1);
        assert_eq!(metrics.top, 0);
        // Everything fits in the 200 rows of the minimap, give or take rounding.
        assert!(rows.div_ceil(metrics.stride) <= 210);
        // Each minimap row draws one of the rows it stands for, and the last rows have a place.
        let drawn = metrics.row_drawn(5);
        assert!((5 * metrics.stride..6 * metrics.stride).contains(&drawn));
        assert_eq!(metrics.row_drawn(1_000_000), rows - 1);
        // The count of rows decides the mode, not the size of the window.
        assert_eq!(Metrics::new(input(COARSE_ROWS, 0.0)).stride, 1);
        assert!(Metrics::new(input(COARSE_ROWS + 1, 0.0)).stride > 1);
        // A click anywhere still reaches every part of the file.
        let last = metrics.scroll_for_click(599.0, 600.0);
        assert!(last > 0.9 * count_f32(rows - 1) * LINE);
    }

    #[test]
    fn the_slider_is_never_shorter_than_a_grip() {
        let metrics = Metrics::new(input(400_000, 0.0));
        assert!(metrics.slider.1 >= MIN_SLIDER - 0.01);
        assert!(metrics.on_slider(1.0));
        assert!(!metrics.on_slider(metrics.slider.1 + 1.0));
    }
}
