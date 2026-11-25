//! Zooming the whole interface.
//!
//! The zoom is one factor for the application. It scales the sizes of text and
//! the heights and widths of the controls, panels and bars that are written in
//! pixels, through [`zoomed`], and the font sizes of the theme, which
//! [`crate::apply_theme`] reads from it. Sizes in rems follow the rem size of
//! each window, which [`rem_size`] gives.
//!
//! What is laid out by arithmetic, as a table of columns is, works in the sizes as they are
//! written and scales them where they meet the screen: [`zoomed`] to draw them and [`unscale`]
//! for the pointer and for what was measured on screen. State that the user changes, such as the
//! width of a column, is kept in those sizes, so that it means the same at every zoom.

use std::sync::atomic::{AtomicU32, Ordering};

use gpui_kit::{Pixels, px};

/// The smallest zoom.
pub const MIN: f32 = 0.5;
/// The largest zoom.
pub const MAX: f32 = 2.0;
/// What one step of zooming in or out adds or takes away.
pub const STEP: f32 = 0.1;
/// The size of a rem, in pixels, at a zoom of one.
const REM: f32 = 16.0;

/// The zoom, as the bits of an `f32`, so reading it costs nothing wherever a size is made.
static FACTOR: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// The zoom now; 1 shows everything at its usual size.
pub fn factor() -> f32 {
    f32::from_bits(FACTOR.load(Ordering::Relaxed))
}

/// Zooms to `factor`, kept within [`MIN`] and [`MAX`] and rounded to a hundredth so that steps
/// of a tenth do not drift. Returns the zoom that was set.
pub fn set(factor: f32) -> f32 {
    let factor = if factor.is_finite() { factor } else { 1.0 };
    let factor = (factor.clamp(MIN, MAX) * 100.0).round() / 100.0;
    FACTOR.store(factor.to_bits(), Ordering::Relaxed);
    factor
}

/// One step in or out from `from`: the zoom after zooming in, or out when `inward` is false.
pub fn stepped(from: f32, inward: bool) -> f32 {
    from + if inward { STEP } else { -STEP }
}

/// `size` pixels at the zoom now.
pub fn scale(size: f32) -> f32 {
    size * factor()
}

/// `size` pixels on screen as the sizes of the interface are written, before the zoom: the
/// inverse of [`scale`], for turning what the pointer or a measurement says back into them.
pub fn unscale(size: f32) -> f32 {
    size / factor()
}

/// A size in pixels at the zoom now, for the heights, widths and text of what zooms.
pub fn zoomed(size: f32) -> Pixels {
    px(scale(size))
}

/// The size of a rem at the zoom now, which the windows are set to.
pub fn rem_size() -> Pixels {
    px(scale(REM))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The zoom is global, so one test holds it while it checks everything that moves it.
    #[test]
    fn zooming_stays_within_limits_and_scales_sizes() {
        assert!((set(1.0) - 1.0).abs() < f32::EPSILON);
        assert!((scale(20.0) - 20.0).abs() < f32::EPSILON);
        assert!((set(stepped(1.0, true)) - 1.1).abs() < f32::EPSILON);
        assert!((zoomed(10.0).as_f32() - 11.0).abs() < 0.001);
        assert!((rem_size().as_f32() - 17.6).abs() < 0.001);
        assert!((unscale(scale(40.0)) - 40.0).abs() < 0.001);
        assert!((set(stepped(1.1, false)) - 1.0).abs() < f32::EPSILON);
        assert!((set(9.0) - MAX).abs() < f32::EPSILON);
        assert!((set(0.0) - MIN).abs() < f32::EPSILON);
        assert!((set(f32::NAN) - 1.0).abs() < f32::EPSILON);
        // Steps in a row land on the tenth, not a little beside it.
        let mut zoom = set(1.0);
        for _ in 0..5 {
            zoom = set(stepped(zoom, true));
        }
        assert!((zoom - 1.5).abs() < f32::EPSILON);
        set(1.0);
    }
}
