//! Pure layout math: tab expansion, gutter sizing, scrolling and scrollbars.
//!
//! Everything here works on plain `f32` pixels and `usize` rows so it can be
//! tested without a window.

use std::ops::Range;

use unicode_width::UnicodeWidthChar;
use vireo_ui::zoom;

/// Lines longer than this are shaped only up to this many display bytes, which
/// keeps minified files from stalling a frame.
pub(crate) const MAX_SHAPED_BYTES: usize = 16 * 1024;

/// Lines longer than this, in bytes, are shaped a part at a time: the columns in view and a
/// margin around them. The text system takes about two microseconds a character, so shaping
/// the whole of such a line would cost a frame with each key typed in it, and past
/// [`MAX_SHAPED_BYTES`] it could not be shaped at all.
pub(crate) const WINDOWED_LINE_BYTES: usize = 2 * 1024;

/// Columns shaped beyond each side of the ones in view for a very long line, so that
/// scrolling a little further does not shape it again.
pub(crate) const WINDOW_MARGIN: usize = 256;

/// Lines are colored only this far, in characters, and drawn in the plain color past it. The
/// text system takes longer than a frame to shape a line of thousands of colored runs, which is
/// what a minified file's one line is, and the colors of what is far to the right of the view
/// are not worth the stall.
pub(crate) const MAX_COLORED_BYTES: usize = 4 * 1024;

const MIN_GUTTER_DIGITS: usize = 3;
const GUTTER_PADDING_LEFT: f32 = 16.0;
const GUTTER_PADDING_RIGHT: f32 = 20.0;
/// Width of the column of fold chevrons, between the numbers and the marks.
const FOLD_COLUMN: f32 = 16.0;
pub(crate) const MIN_THUMB_LENGTH: f32 = 28.0;

/// Converts a row or column count to pixels; counts stay far below 2^24.
#[expect(
    clippy::cast_precision_loss,
    reason = "row and column counts are far below f32's exact integer range"
)]
pub(crate) fn count_f32(count: usize) -> f32 {
    count as f32
}

/// Converts a non-negative pixel quotient to a row index, flooring it.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to be non-negative and flooring is intended"
)]
pub(crate) fn floor_index(value: f32) -> usize {
    value.max(0.0).floor() as usize
}

/// The column boundary nearest to horizontal position `x` on a grid of
/// `cell`-wide columns; a click in the left half of a cell is before it.
pub(crate) fn nearest_column(x: f32, cell: f32) -> usize {
    if cell > 0.0 {
        floor_index((x / cell).round())
    } else {
        0
    }
}

/// A tab replaced by spaces in the displayed line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tab {
    source: usize,
    display: usize,
    width: usize,
}

/// Mapping between byte offsets of a source line and its tab-expanded display
/// text. Lines without tabs map by identity and store nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TabMap {
    tabs: Vec<Tab>,
}

/// Expands tabs to the next multiple of `tab_width` display columns.
///
/// The text is cut at [`MAX_SHAPED_BYTES`] on a character boundary.
#[cfg(test)]
pub(crate) fn expand_tabs(line: &str, tab_width: usize) -> (String, TabMap) {
    expand_tabs_from(line, tab_width, 0)
}

/// [`expand_tabs`] for `line`, which is the part of a longer line that starts at display
/// column `column`.
pub(crate) fn expand_tabs_from(line: &str, tab_width: usize, column: usize) -> (String, TabMap) {
    let tab_width = tab_width.max(1);
    if !line.contains('\t') {
        let mut end = line.len().min(MAX_SHAPED_BYTES);
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        return (line[..end].to_owned(), TabMap::default());
    }

    let mut text = String::with_capacity(line.len() + tab_width);
    let mut tabs = Vec::new();
    let mut column = column;
    for (source, ch) in line.char_indices() {
        if text.len() >= MAX_SHAPED_BYTES {
            break;
        }
        if ch == '\t' {
            let width = tab_width - column % tab_width;
            tabs.push(Tab {
                source,
                display: text.len(),
                width,
            });
            text.extend(std::iter::repeat_n(' ', width));
            column += width;
        } else {
            text.push(ch);
            column += ch.width().unwrap_or(0);
        }
    }
    (text, TabMap { tabs })
}

impl TabMap {
    /// Display byte index for a source byte offset.
    pub(crate) fn to_display(&self, source: usize) -> usize {
        let before = self.tabs.partition_point(|tab| tab.source < source);
        let grown: usize = self.tabs[..before].iter().map(|tab| tab.width - 1).sum();
        source + grown
    }

    /// Source byte offset for a display byte index.
    ///
    /// An index inside a tab snaps to the nearer edge of that tab, so a click
    /// on either half of a wide tab lands on the matching side.
    pub(crate) fn to_source(&self, display: usize) -> usize {
        let before = self
            .tabs
            .partition_point(|tab| tab.display + tab.width <= display);
        let grown: usize = self.tabs[..before].iter().map(|tab| tab.width - 1).sum();
        match self.tabs.get(before) {
            Some(tab) if tab.display < display => {
                let into_tab = display - tab.display;
                if into_tab * 2 < tab.width {
                    tab.source
                } else {
                    tab.source + 1
                }
            }
            _ => display - grown,
        }
    }
}

/// Byte index in `text` of UTF-16 code unit offset `utf16`, clamped to the end.
pub(crate) fn utf16_to_byte(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        if units >= utf16 {
            return index;
        }
        units += ch.len_utf16();
    }
    text.len()
}

/// Number of decimal digits of `n`.
fn digit_count(mut n: usize) -> usize {
    let mut digits = 1;
    while n >= 10 {
        n /= 10;
        digits += 1;
    }
    digits
}

/// Room left of the line numbers, for the dots of breakpoints and the play buttons, at the zoom
/// now: the gutter and its marks grow with the text.
pub(crate) fn gutter_padding_left() -> f32 {
    zoom::scale(GUTTER_PADDING_LEFT)
}

/// Room right of the line numbers, for the bars of changed lines and the marks beside them, at the
/// zoom now.
pub(crate) fn gutter_padding_right() -> f32 {
    zoom::scale(GUTTER_PADDING_RIGHT)
}

/// Width of the fold column, which only exists while folding is on.
pub(crate) fn fold_width(folding: bool) -> f32 {
    if folding {
        zoom::scale(FOLD_COLUMN)
    } else {
        0.0
    }
}

/// Width of the line number gutter including its padding and a fold column
/// of width `folds`, or of the narrow one that only holds change marks when
/// `numbers` is off.
pub(crate) fn gutter_width(line_count: usize, digit_width: f32, numbers: bool, folds: f32) -> f32 {
    if !numbers {
        return gutter_padding_right() + folds;
    }
    let digits = digit_count(line_count).max(MIN_GUTTER_DIGITS);
    gutter_padding_left() + count_f32(digits) * digit_width + folds + gutter_padding_right()
}

/// Display width of a line's leading spaces and tabs, or `None` for a
/// line that is blank.
pub(crate) fn indent_columns(chars: impl Iterator<Item = char>, tab_width: usize) -> Option<usize> {
    let tab_width = tab_width.max(1);
    let mut column = 0;
    for ch in chars {
        match ch {
            ' ' => column += 1,
            '\t' => column += tab_width - column % tab_width,
            '\n' | '\r' => return None,
            _ => return Some(column),
        }
    }
    None
}

/// Narrowest wrap, so a thin view still shows words rather than letters.
const MIN_WRAP_COLUMNS: usize = 20;

/// Columns that fit in `text_width` beside the scrollbar, for wrapping.
pub(crate) fn wrap_columns(text_width: f32, digit_width: f32) -> usize {
    let room = text_width - crate::view::BAR_THICKNESS - digit_width;
    floor_index(room / digit_width.max(1.0)).max(MIN_WRAP_COLUMNS)
}

/// Rows that intersect the viewport, including partially visible ones.
pub(crate) fn visible_rows(
    scroll_top: f32,
    viewport_height: f32,
    line_height: f32,
    line_count: usize,
) -> Range<usize> {
    let first = floor_index(scroll_top / line_height).min(line_count);
    let last = floor_index((scroll_top + viewport_height) / line_height) + 1;
    first..last.min(line_count)
}

/// Largest vertical scroll: the last line may rise to the top of the viewport.
pub(crate) fn max_scroll_top(line_count: usize, line_height: f32) -> f32 {
    count_f32(line_count.saturating_sub(1)) * line_height
}

/// Largest horizontal scroll for content of `content_width` in `viewport_width`.
pub(crate) fn max_scroll_left(content_width: f32, viewport_width: f32) -> f32 {
    (content_width - viewport_width).max(0.0)
}

pub(crate) fn clamp_scroll(offset: f32, max: f32) -> f32 {
    offset.clamp(0.0, max.max(0.0))
}

/// Scroll offset that brings `[start, end]` into the viewport with `margin`
/// to spare, moving as little as possible.
///
/// A target larger than the viewport aligns its start.
pub(crate) fn reveal(scroll: f32, viewport: f32, start: f32, end: f32, margin: f32) -> f32 {
    let margin = margin.min(((viewport - (end - start)) / 2.0).max(0.0));
    if start - margin < scroll {
        start - margin
    } else if end + margin > scroll + viewport {
        end + margin - viewport
    } else {
        scroll
    }
}

/// Scroll offset that puts the middle of `[start, end]` in the middle of
/// the viewport; the caller clamps it to what can scroll.
pub(crate) fn centred(viewport: f32, start: f32, end: f32) -> f32 {
    (start + end - viewport) / 2.0
}

/// Position and length of a scrollbar thumb along its track.
pub(crate) fn thumb(scroll: f32, max_scroll: f32, viewport: f32, track: f32) -> Option<(f32, f32)> {
    if max_scroll <= 0.0 || track <= 0.0 {
        return None;
    }
    let content = max_scroll + viewport;
    let length = (viewport / content * track).clamp(MIN_THUMB_LENGTH.min(track), track);
    let position = scroll / max_scroll * (track - length);
    Some((position, length))
}

/// Scroll offset for a thumb whose start sits at `thumb_start` on the track.
pub(crate) fn scroll_for_thumb(
    thumb_start: f32,
    thumb_length: f32,
    track: f32,
    max_scroll: f32,
) -> f32 {
    let travel = track - thumb_length;
    if travel <= 0.0 {
        return 0.0;
    }
    clamp_scroll(thumb_start / travel * max_scroll, max_scroll)
}

/// How a drag extends the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Granularity {
    Character,
    Word,
    Line,
}

impl Granularity {
    pub(crate) fn from_click_count(click_count: usize) -> Self {
        match click_count {
            0 | 1 => Self::Character,
            2 => Self::Word,
            _ => Self::Line,
        }
    }
}

/// Scroll speed in pixels per tick for a pointer `distance` beyond an edge.
pub(crate) fn drag_scroll_speed(distance: f32, line_height: f32) -> f32 {
    let lines = (distance.abs() / line_height).min(8.0) + 1.0;
    distance.signum() * lines * line_height * 0.25
}

/// How far to scroll in one tick of a drag along one axis, where the pointer is at `position`
/// and the text shows between `low` and `high`: nothing while the pointer is inside, and the
/// farther beyond an edge it is, the more, also when it is far outside the window.
pub(crate) fn drag_scroll_step(position: f32, low: f32, high: f32, line_height: f32) -> f32 {
    let beyond = if position < low {
        position - low
    } else if position > high {
        position - high
    } else {
        return 0.0;
    };
    drag_scroll_speed(beyond, line_height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_centred_in_the_viewport() {
        // A 20px line at 400 in a viewport 200 high: its middle, 410, lands
        // at 100 from the top.
        assert!((centred(200.0, 400.0, 420.0) - 310.0).abs() < f32::EPSILON);
        // A wrapped line centres as a whole.
        assert!((centred(200.0, 400.0, 460.0) - 330.0).abs() < f32::EPSILON);
        // Near the top the offset goes negative, which the caller clamps.
        assert!(centred(200.0, 0.0, 20.0) < 0.0);
    }

    #[test]
    fn pointer_snaps_to_the_nearest_column_boundary() {
        assert_eq!(nearest_column(0.0, 8.0), 0);
        assert_eq!(nearest_column(3.9, 8.0), 0);
        assert_eq!(nearest_column(4.1, 8.0), 1);
        assert_eq!(nearest_column(20.0, 8.0), 3);
        assert_eq!(nearest_column(-12.0, 8.0), 0);
        assert_eq!(nearest_column(10.0, 0.0), 0);
    }

    #[test]
    fn expands_tabs_to_next_stop() {
        let (text, map) = expand_tabs("a\tb\t", 4);
        assert_eq!(text, "a   b   ");
        assert_eq!(map.to_display(0), 0);
        assert_eq!(map.to_display(1), 1);
        assert_eq!(map.to_display(2), 4);
        assert_eq!(map.to_display(3), 5);
        assert_eq!(map.to_display(4), 8);
    }

    #[test]
    fn tab_at_line_start_takes_full_width() {
        let (text, _) = expand_tabs("\tx", 4);
        assert_eq!(text, "    x");
    }

    #[test]
    fn wide_characters_count_two_columns_for_tab_stops() {
        let (text, _) = expand_tabs("日\tx", 4);
        assert_eq!(text, "日  x");
    }

    #[test]
    fn display_maps_back_to_source() {
        let (_, map) = expand_tabs("a\tb", 4);
        assert_eq!(map.to_source(0), 0);
        assert_eq!(map.to_source(1), 1);
        assert_eq!(map.to_source(4), 2);
        assert_eq!(map.to_source(5), 3);
    }

    #[test]
    fn click_inside_tab_snaps_to_nearer_edge() {
        let (_, map) = expand_tabs("a\tb", 8);
        assert_eq!(map.to_source(2), 1);
        assert_eq!(map.to_source(3), 1);
        assert_eq!(map.to_source(6), 2);
        assert_eq!(map.to_source(7), 2);
    }

    #[test]
    fn lines_without_tabs_map_by_identity() {
        let (text, map) = expand_tabs("héllo", 4);
        assert_eq!(text, "héllo");
        assert_eq!(map.to_display(3), 3);
        assert_eq!(map.to_source(3), 3);
    }

    #[test]
    fn long_lines_are_cut_on_a_char_boundary() {
        let line = "é".repeat(MAX_SHAPED_BYTES);
        let (text, _) = expand_tabs(&line, 4);
        assert!(text.len() <= MAX_SHAPED_BYTES);
        assert!(line.starts_with(&text));
    }

    #[test]
    fn indentation_is_measured_in_columns() {
        assert_eq!(indent_columns("    x".chars(), 4), Some(4));
        assert_eq!(indent_columns("\t  x".chars(), 4), Some(6));
        assert_eq!(indent_columns("x".chars(), 4), Some(0));
        assert_eq!(indent_columns("   \n".chars(), 4), None);
        assert_eq!(indent_columns("".chars(), 4), None);
    }

    #[test]
    fn utf16_offsets_map_to_byte_indices() {
        assert_eq!(utf16_to_byte("ab", 1), 1);
        assert_eq!(utf16_to_byte("é😀x", 1), 2);
        assert_eq!(utf16_to_byte("é😀x", 3), 6);
        assert_eq!(utf16_to_byte("ab", 9), 2);
    }

    #[test]
    fn gutter_has_a_three_digit_minimum_and_grows() {
        assert_eq!(
            gutter_width(1, 10.0, true, 0.0),
            gutter_width(999, 10.0, true, 0.0)
        );
        assert!(gutter_width(1000, 10.0, true, 0.0) > gutter_width(999, 10.0, true, 0.0));
        assert_eq!(
            gutter_width(100_000, 10.0, true, 0.0),
            gutter_padding_left() + 60.0 + gutter_padding_right()
        );
    }

    #[test]
    fn gutter_without_numbers_is_narrow_and_fixed() {
        assert_eq!(
            gutter_width(5, 10.0, false, 0.0),
            gutter_width(500_000, 10.0, false, 0.0)
        );
        assert!(gutter_width(5, 10.0, false, 0.0) < gutter_width(5, 10.0, true, 0.0));
    }

    #[test]
    fn the_fold_column_widens_the_gutter_only_while_folding() {
        assert_eq!(fold_width(false), 0.0);
        let folds = fold_width(true);
        assert_eq!(folds, FOLD_COLUMN);
        for numbers in [true, false] {
            assert_eq!(
                gutter_width(50, 10.0, numbers, folds),
                gutter_width(50, 10.0, numbers, 0.0) + FOLD_COLUMN
            );
        }
    }

    #[test]
    fn visible_rows_include_partial_rows_and_clamp() {
        assert_eq!(visible_rows(0.0, 100.0, 20.0, 1000), 0..6);
        assert_eq!(visible_rows(30.0, 100.0, 20.0, 1000), 1..7);
        assert_eq!(visible_rows(0.0, 100.0, 20.0, 3), 0..3);
        assert_eq!(visible_rows(10_000.0, 100.0, 20.0, 3), 3..3);
    }

    #[test]
    fn scroll_range_allows_last_line_at_top() {
        assert_eq!(max_scroll_top(100, 20.0), 1980.0);
        assert_eq!(max_scroll_top(0, 20.0), 0.0);
        assert_eq!(clamp_scroll(-5.0, 100.0), 0.0);
        assert_eq!(clamp_scroll(500.0, 100.0), 100.0);
        assert_eq!(max_scroll_left(50.0, 100.0), 0.0);
        assert_eq!(max_scroll_left(150.0, 100.0), 50.0);
    }

    #[test]
    fn reveal_moves_minimally_with_margin() {
        assert_eq!(reveal(0.0, 200.0, 40.0, 60.0, 20.0), 0.0);
        assert_eq!(reveal(100.0, 200.0, 40.0, 60.0, 20.0), 20.0);
        assert_eq!(reveal(0.0, 200.0, 180.0, 200.0, 20.0), 20.0);
    }

    #[test]
    fn reveal_shrinks_margin_in_small_viewports() {
        let scroll = reveal(0.0, 50.0, 100.0, 120.0, 60.0);
        assert!(scroll <= 100.0 && scroll + 50.0 >= 120.0);
    }

    #[test]
    fn thumb_tracks_scroll_position() {
        assert_eq!(thumb(0.0, 0.0, 100.0, 100.0), None);
        let (start, length) = thumb(0.0, 100.0, 100.0, 100.0).expect("scrollable");
        assert_eq!((start, length), (0.0, 50.0));
        let (start, length) = thumb(100.0, 100.0, 100.0, 100.0).expect("scrollable");
        assert_eq!(start + length, 100.0);
    }

    #[test]
    fn thumb_keeps_a_minimum_length() {
        let (_, length) = thumb(0.0, 1_000_000.0, 100.0, 100.0).expect("scrollable");
        assert_eq!(length, MIN_THUMB_LENGTH);
    }

    #[test]
    fn dragging_the_thumb_inverts_its_position() {
        let (start, length) = thumb(40.0, 100.0, 100.0, 100.0).expect("scrollable");
        let scroll = scroll_for_thumb(start, length, 100.0, 100.0);
        assert!((scroll - 40.0).abs() < 1e-3);
    }

    #[test]
    fn click_count_selects_granularity() {
        assert_eq!(Granularity::from_click_count(1), Granularity::Character);
        assert_eq!(Granularity::from_click_count(2), Granularity::Word);
        assert_eq!(Granularity::from_click_count(3), Granularity::Line);
        assert_eq!(Granularity::from_click_count(4), Granularity::Line);
    }

    #[test]
    fn drag_scroll_speeds_up_with_distance_and_keeps_direction() {
        assert!(drag_scroll_speed(40.0, 20.0) > drag_scroll_speed(5.0, 20.0));
        assert!(drag_scroll_speed(-40.0, 20.0) < 0.0);
    }

    #[test]
    fn a_drag_scrolls_only_beyond_an_edge_and_toward_it() {
        // Text between 100 and 500: still inside, on either edge.
        assert!(drag_scroll_step(300.0, 100.0, 500.0, 20.0).abs() < f32::EPSILON);
        assert!(drag_scroll_step(100.0, 100.0, 500.0, 20.0).abs() < f32::EPSILON);
        assert!(drag_scroll_step(500.0, 100.0, 500.0, 20.0).abs() < f32::EPSILON);
        // Above or left of it scrolls back, below or right of it forward.
        assert!(drag_scroll_step(90.0, 100.0, 500.0, 20.0) < 0.0);
        assert!(drag_scroll_step(510.0, 100.0, 500.0, 20.0) > 0.0);
    }

    #[test]
    fn a_drag_keeps_scrolling_with_the_pointer_outside_the_window() {
        // Far above the window, where positions are negative, it still scrolls up, and faster
        // than just over the edge.
        let near = drag_scroll_step(80.0, 100.0, 500.0, 20.0);
        let far = drag_scroll_step(-300.0, 100.0, 500.0, 20.0);
        assert!(far < near && near < 0.0);
        assert!(drag_scroll_step(5000.0, 100.0, 500.0, 20.0) > 0.0);
    }
}
