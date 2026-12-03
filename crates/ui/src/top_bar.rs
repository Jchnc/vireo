//! The one height of the bars that run level along the top of the window's body.
//!
//! The header of the sidebar, the strip of tabs of an editor group, the header over a list of tabs
//! and any bar that stands beside them are drawn with [`bar`], so that their lines below meet in
//! one unbroken line across the window and their text sits on one baseline, at every zoom and
//! screen scale. The height is made from the pill that the tabs are drawn with and the room
//! around it, so that a pill in a bar is as far from the line below as from the edge above, and
//! each of those distances is a whole number of device pixels.

use gpui_kit::component::h_flex;
use gpui_kit::{Div, Pixels, Styled as _};

use crate::list::PILL_HEIGHT;
use crate::zoom::{crisp, hairline};

/// The space between a pill and the edge of the bar above it and the line below it, at a zoom of
/// one. The space beside a pill, between it and the next one or the edge, is the same.
pub const PILL_INSET: f32 = 4.0;

/// The thickness of the line along the foot of the bar, at a zoom of one.
pub const RULE: f32 = 1.0;

/// The height of the bar, at a zoom of one, the line below it included. Sums of lengths are
/// worked out from this; what is drawn takes [`height`], which is whole device pixels at any zoom.
pub const HEIGHT: f32 = PILL_HEIGHT + 2.0 * PILL_INSET + RULE;

/// The height of the bar, line below included, at the zoom and on the screen now. It is the pill,
/// the space above it and the space below it, each a whole number of device pixels, and the line,
/// so that the space is the same on both sides whatever the zoom.
pub fn height() -> Pixels {
    crisp(PILL_HEIGHT) + inset() * 2.0 + hairline()
}

/// The space between a pill and the edge of the bar, at the zoom and on the screen now.
pub fn inset() -> Pixels {
    crisp(PILL_INSET)
}

/// A row of that height, the line below it included but not drawn, for a strip whose tabs draw
/// the line themselves, the selected one leaving a gap in it. What the row holds is the caller's
/// to place.
pub fn row() -> Div {
    h_flex().flex_none().w_full().h(height())
}

/// A row at least as tall as the bar that grows with what it holds, for a strip of tabs that
/// wraps onto more rows; its first row is the bar.
pub fn growing_row() -> Div {
    h_flex().flex_none().w_full().min_h(height())
}

/// A [`row`] with a line along its foot, centering what it holds. The color of the line, and
/// everything else, is the caller's.
pub fn bar() -> Div {
    row().items_center().border_b(hairline())
}

/// The height a bar leaves for what it holds: [`height`] without the line below.
pub fn content_height() -> Pixels {
    height() - hairline()
}

/// Whether `value` is a whole number of device pixels on a screen of `scale`.
#[cfg(test)]
fn on_pixels(value: Pixels, scale: f32) -> bool {
    let device = value.as_f32() * scale;
    (device - device.round()).abs() < 0.001
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::*;
    use crate::zoom::{set, set_screen_scale};

    /// The zoom and the screen scale are global, so each test that moves them holds this.
    static GLOBALS: Mutex<()> = Mutex::new(());

    fn hold() -> MutexGuard<'static, ()> {
        GLOBALS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[test]
    fn the_height_is_the_pill_and_its_room_and_the_line() {
        assert!((HEIGHT - 31.0).abs() < f32::EPSILON);
        let _globals = hold();
        set(1.0);
        set_screen_scale(1.0);
        assert!((height().as_f32() - HEIGHT).abs() < 0.001);
        assert!((content_height().as_f32() - 30.0).abs() < 0.001);
    }

    #[test]
    fn a_pill_has_the_same_room_above_and_below_it_at_every_zoom_and_scale() {
        let _globals = hold();
        for screen in [1.0, 1.25, 1.5, 2.0] {
            for zoom in [0.8, 1.0, 1.1, 1.25, 1.5, 2.0] {
                set_screen_scale(screen);
                set(zoom);
                let room = content_height() - crisp(PILL_HEIGHT);
                assert!(
                    (room.as_f32() - inset().as_f32() * 2.0).abs() < 0.001,
                    "zoom {zoom} on {screen}: {room:?} around the pill, {:?} each side",
                    inset()
                );
                for size in [height(), content_height(), inset(), crisp(PILL_HEIGHT)] {
                    assert!(on_pixels(size, screen), "zoom {zoom} on {screen}: {size:?}");
                }
            }
        }
        set(1.0);
        set_screen_scale(1.0);
    }

    #[test]
    fn the_bar_is_drawn_with_that_height() {
        let _globals = hold();
        set(1.25);
        set_screen_scale(1.0);
        let mut bar = bar();
        let style = bar.style();
        assert_eq!(
            style.size.height,
            Some(crate::gpui::DefiniteLength::from(height()).into())
        );
        set(1.0);
    }

    #[test]
    fn the_height_grows_with_the_zoom() {
        let _globals = hold();
        set_screen_scale(1.0);
        let heights: Vec<f32> = [1.0, 1.25, 1.5]
            .into_iter()
            .map(|zoom| {
                set(zoom);
                height().as_f32()
            })
            .collect();
        assert!(heights.windows(2).all(|pair| pair[0] < pair[1]));
        set(1.0);
    }
}
