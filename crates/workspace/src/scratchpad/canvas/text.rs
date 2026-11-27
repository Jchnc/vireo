//! Painting the text of a drawing: the lines of a text element and the label of a shape. Text
//! is shaped as it is painted, so a line is the unit everything about it is built on. A line
//! that has references in it is laid out in pieces, the words and a chip for each reference.

use std::ops::Range;

use vireo_scratchpad::{FileRef, LINE_HEIGHT, SCHEME};
use vireo_ui::gpui::{App, Hsla, Pixels, Point, Window, point, px};

use crate::scratchpad::ref_text::{self, Laid};

/// The smallest letters that are painted, in pixels.
const LEAST_FONT: f32 = 3.0;

/// How the lines of a text sit.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::scratchpad) enum Align {
    /// Each line starts at the left of the box.
    Left,
    /// Each line is centered on a point.
    Center,
}

/// What `paint_lines` paints and where.
#[derive(Clone, Copy)]
pub(in crate::scratchpad) struct Block<'a> {
    /// The text, in lines.
    pub text: &'a str,
    /// Where the top left corner of the box of the text is; for text that is centered, where the
    /// middle of its lines is across, and the top of the first.
    pub at: Point<Pixels>,
    /// How high the letters are.
    pub size: Pixels,
    /// How the lines sit in the box.
    pub align: Align,
    /// What color the letters are.
    pub color: Hsla,
}

/// The lines of `block`, each laid out with the references in it as chips, and how far its
/// left edge is from the left of the box.
fn lay_lines<'a>(window: &Window, cx: &App, block: &Block<'a>) -> Vec<(Laid<'a>, Pixels)> {
    block
        .text
        .lines()
        .map(|line| {
            let laid = ref_text::lay_out(window, cx, line, block.size, block.color);
            let left = match block.align {
                Align::Left => px(0.0),
                // Each line is centered by what it takes, which a chip makes more than its
                // label does.
                Align::Center => -px(laid.width()) / 2.0,
            };
            (laid, left)
        })
        .collect()
}

/// Paints the lines of `text` in letters `size` high, the first line with its box's top left
/// at `at`, or, when they are centered, with its top at `at` and its middle across at `at`. A
/// reference in a line is painted as a chip.
pub(in crate::scratchpad) fn paint_lines(window: &mut Window, cx: &mut App, block: &Block<'_>) {
    if block.size < px(LEAST_FONT) {
        return;
    }
    let line_height = block.size * LINE_HEIGHT;
    for (row, (laid, left)) in lay_lines(window, cx, block).iter().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let top = line_height * row as f32;
        ref_text::paint(
            window,
            cx,
            laid,
            point(block.at.x + *left, block.at.y + top),
            (block.size, line_height),
        );
    }
}

/// The reference whose chip is under the window point `at` in `block`, when one is, and where
/// its link is in the text of the block, in bytes.
pub(in crate::scratchpad) fn chip_in(
    window: &Window,
    cx: &App,
    block: &Block<'_>,
    at: Point<Pixels>,
) -> Option<(FileRef, Range<usize>)> {
    if !block.text.contains(SCHEME) {
        return None;
    }
    let line_height = block.size * LINE_HEIGHT;
    let row = row_at((at.y - block.at.y).as_f32(), line_height.as_f32())?;
    let (laid, left) = lay_lines(window, cx, block).into_iter().nth(row)?;
    let (reference, words) = ref_text::chip_at(&laid, (at.x - block.at.x - left).as_f32())?;
    let start = line_start(block.text, row)?;
    Some((reference, start + words.start..start + words.end))
}

/// Where the line `row` of `text` starts, in bytes, as `str::lines` cuts it.
fn line_start(text: &str, row: usize) -> Option<usize> {
    let mut start = 0;
    for (at, line) in text.split_inclusive('\n').enumerate() {
        if at == row {
            return Some(start);
        }
        start += line.len();
    }
    None
}

/// The row of lines `line_height` tall that a distance `down` from the top of the first is in,
/// when it is in one.
fn row_at(down: f32, line_height: f32) -> Option<usize> {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (down >= 0.0).then(|| (down / line_height) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_distance_down_is_in_the_row_it_reaches() {
        assert_eq!(row_at(0.0, 20.0), Some(0));
        assert_eq!(row_at(19.9, 20.0), Some(0));
        assert_eq!(row_at(20.0, 20.0), Some(1));
        assert_eq!(row_at(65.0, 20.0), Some(3));
    }

    #[test]
    fn a_line_starts_after_the_ones_above_it() {
        assert_eq!(line_start("ab\ncd\r\nef", 0), Some(0));
        assert_eq!(line_start("ab\ncd\r\nef", 1), Some(3));
        assert_eq!(line_start("ab\ncd\r\nef", 2), Some(7));
        assert_eq!(line_start("ab\ncd\r\nef", 3), None);
    }

    #[test]
    fn above_the_first_row_is_in_none() {
        assert_eq!(row_at(-0.1, 20.0), None);
    }
}
