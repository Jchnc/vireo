//! What a table of resizable columns is made of: the sums that decide which columns fit and how
//! far one may be dragged, and the divider between two header cells that is dragged.
//!
//! The table is a row with a fixed lead (the graph of the commits, say), one flexible column
//! that takes what is left, and columns of their own width pinned to its right edge. A column
//! is resized by dragging its left divider, so a drag to the left makes it wider.

use std::ops::RangeInclusive;

use gpui_kit::{App, Div, ParentElement as _, Styled as _, Window, div};

use crate::zoom::zoomed;
use crate::{Edge, Press, ResizeHandle};

/// The widths a row is laid out in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    /// Width of what stands before the flexible column, which is never hidden.
    pub lead: f32,
    /// The least the flexible column keeps.
    pub flexible_min: f32,
    /// Space between two columns.
    pub gap: f32,
    /// Width of the row's content, or zero while it is not known yet.
    pub available: f32,
}

impl Strip {
    /// How many of the columns `widths` fit beside the lead and the flexible column's least,
    /// counted from the first: the rest are left out, last first, rather than squeezed. Every
    /// column fits while the width of the row is not known.
    #[must_use]
    pub fn fitting(&self, widths: &[f32]) -> usize {
        if self.available <= 0.0 {
            return widths.len();
        }
        let base = self.lead + self.flexible_min + self.gap;
        let mut taken = base;
        let mut count = 0;
        for width in widths {
            taken += width + self.gap;
            if taken > self.available {
                break;
            }
            count += 1;
        }
        count
    }

    /// The most one more column can take next to the columns `others`, which are shown: what is
    /// left of the row when the lead, the flexible column's least and the gaps are paid for.
    /// Never below `least`, which a column keeps however narrow the row is.
    #[must_use]
    pub fn room(&self, others: &[f32], least: f32) -> f32 {
        if self.available <= 0.0 {
            return f32::INFINITY;
        }
        let gaps = self.gap * f32::from(u16::try_from(others.len() + 2).unwrap_or(u16::MAX));
        let spent = self.lead + self.flexible_min + others.iter().sum::<f32>() + gaps;
        (self.available - spent).max(least)
    }
}

/// Where a drag of a column's left divider started.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grab {
    pointer: f32,
    width: f32,
}

impl Grab {
    /// A drag that starts with the pointer at `pointer`, on a column `width` wide.
    #[must_use]
    pub fn new(pointer: f32, width: f32) -> Self {
        Self { pointer, width }
    }

    /// The width of the column with the pointer at `pointer`, kept within `limits`.
    #[must_use]
    pub fn width_at(self, pointer: f32, limits: &RangeInclusive<f32>) -> f32 {
        let wanted = self.width - (pointer - self.pointer);
        wanted.clamp(*limits.start(), limits.end().max(*limits.start()))
    }
}

/// The grab area on the left edge of a column, in the middle of the `gap` before it. Lay it in
/// the header over the column's cell, which must not clip it: a press starts a drag, and a
/// double click is for fitting the column to its content.
#[must_use]
pub fn divider(
    id: impl Into<gpui_kit::ElementId>,
    gap: f32,
    active: bool,
    on_press: impl Fn(&Press, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(zoomed(-gap / 2.0))
        .w(zoomed(0.0))
        .child(
            ResizeHandle::new(id, Edge::Left)
                .active(active)
                .on_press(on_press),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const STRIP: Strip = Strip {
        lead: 40.0,
        flexible_min: 100.0,
        gap: 10.0,
        available: 500.0,
    };

    #[test]
    fn every_column_that_fits_is_kept() {
        // 40 + 100 + 10 + (60 + 10) + (80 + 10) = 310
        assert_eq!(STRIP.fitting(&[60.0, 80.0]), 2);
    }

    #[test]
    fn columns_are_left_out_from_the_last_when_the_row_is_narrow() {
        let strip = Strip {
            available: 300.0,
            ..STRIP
        };
        assert_eq!(strip.fitting(&[60.0, 80.0]), 1);
        let strip = Strip {
            available: 200.0,
            ..STRIP
        };
        assert_eq!(strip.fitting(&[60.0, 80.0]), 0);
    }

    #[test]
    fn a_column_that_does_not_fit_keeps_the_ones_after_it_out() {
        let strip = Strip {
            available: 300.0,
            ..STRIP
        };
        // The wide column in the middle does not fit, so the narrow one after it goes too.
        assert_eq!(strip.fitting(&[60.0, 200.0, 10.0]), 1);
    }

    #[test]
    fn a_row_of_unknown_width_shows_everything() {
        let strip = Strip {
            available: 0.0,
            ..STRIP
        };
        assert_eq!(strip.fitting(&[60.0, 80.0, 90.0]), 3);
        assert!(strip.room(&[60.0], 50.0).is_infinite());
    }

    #[test]
    fn a_column_may_grow_until_the_flexible_one_is_at_its_least() {
        // 500 - (40 + 100 + 60 + 3 gaps of 10) = 270
        assert!((STRIP.room(&[60.0], 50.0) - 270.0).abs() < 0.01);
        // Alone: 500 - (40 + 100 + 2 gaps) = 340
        assert!((STRIP.room(&[], 50.0) - 340.0).abs() < 0.01);
    }

    #[test]
    fn a_column_keeps_its_least_in_a_row_with_no_room() {
        let strip = Strip {
            available: 120.0,
            ..STRIP
        };
        assert!((strip.room(&[], 50.0) - 50.0).abs() < 0.01);
    }

    #[test]
    fn dragging_left_widens_a_column() {
        let grab = Grab::new(300.0, 100.0);
        let limits = 40.0..=400.0;
        assert!((grab.width_at(250.0, &limits) - 150.0).abs() < 0.01);
        assert!((grab.width_at(330.0, &limits) - 70.0).abs() < 0.01);
        assert!((grab.width_at(300.0, &limits) - 100.0).abs() < 0.01);
    }

    #[test]
    fn a_drag_stops_at_the_limits() {
        let grab = Grab::new(300.0, 100.0);
        let limits = 40.0..=160.0;
        assert!((grab.width_at(0.0, &limits) - 160.0).abs() < 0.01);
        assert!((grab.width_at(900.0, &limits) - 40.0).abs() < 0.01);
    }

    #[test]
    fn limits_that_cross_leave_the_least() {
        let grab = Grab::new(0.0, 100.0);
        assert!((grab.width_at(-500.0, &(60.0..=20.0)) - 60.0).abs() < 0.01);
    }
}
