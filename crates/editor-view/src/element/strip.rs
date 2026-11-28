//! The strip of the gutter between the numbers and the text, where the marks of a line that are
//! its own live: a bookmark, or the lightbulb where no bookmark is, next to the bars of changed
//! lines at its left edge.

use vireo_ui::gpui::{Bounds, Pixels, point, px, size};
use vireo_ui::zoom::zoomed;

use super::Grid;
use crate::geometry::gutter_padding_right;

/// Side of the icons of the strip. A bookmark fills about half of its width, so the box is
/// wider than what is seen.
pub(super) const ICON: f32 = 12.0;
/// Where the box of an icon starts in the strip, past the bar of a changed line, which is
/// drawn at its left edge.
const LEFT: f32 = 5.0;
/// Where a click lands: the box of the icon, less what the bar takes.
const HIT_LEFT: f32 = 6.0;

/// The box of an icon in the strip of the row at `top`, and the box a click on it lands in.
pub(super) fn cell(grid: &Grid, top: Pixels) -> (Bounds<Pixels>, Bounds<Pixels>) {
    let strip = grid.bounds.left() + px(grid.gutter - gutter_padding_right());
    let line_height = px(grid.line_height);
    let hit = Bounds::new(
        point(strip + zoomed(HIT_LEFT), top),
        size(px(gutter_padding_right()) - zoomed(HIT_LEFT), line_height),
    );
    let slot = Bounds::new(
        point(strip + zoomed(LEFT), top),
        size(zoomed(ICON), line_height),
    );
    (slot, hit)
}
