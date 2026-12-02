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

/// The scale of the screen the windows are on, as the bits of an `f32`: how many device pixels
/// a pixel of the interface is. A window reports it with [`set_screen_scale`].
static SCREEN: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// Tells what the screen scale is, which [`crisp`] rounds to. A window calls it as it is drawn.
pub fn set_screen_scale(scale: f32) {
    if scale.is_finite() && scale > 0.0 {
        SCREEN.store(scale.to_bits(), Ordering::Relaxed);
    }
}

/// The scale of the screen: 1 at 96 dpi, 1.25 at a Windows scaling of 125 percent.
pub fn screen_scale() -> f32 {
    f32::from_bits(SCREEN.load(Ordering::Relaxed))
}

/// A height or width in pixels at the zoom now, rounded to a whole number of device pixels so
/// that the borders and the edges of what it sizes fall on pixels and stay one sharp line. At a
/// zoom of 1.1 or a screen scale of 1.25 [`zoomed`] gives sizes in fractions of a pixel, which a
/// bar of that height would draw its border across.
pub fn crisp(size: f32) -> Pixels {
    snap(px(scale(size)))
}

/// `value`, a position or a length in pixels, moved to the nearest whole device pixel: what is
/// painted at its own place, such as the lines and handles of a canvas, is put there so that its
/// edges fall on pixels at a screen scale of 1.25 or 1.5 as they do at 1.
pub fn snap(value: Pixels) -> Pixels {
    snap_at(value, screen_scale())
}

/// [`snap`] on a screen of scale `screen`, for what is worked out for a screen other than the
/// one the windows are on.
pub fn snap_at(value: Pixels, screen: f32) -> Pixels {
    px((value.as_f32() * screen).round() / screen)
}

/// The width of a line one pixel wide, which is a whole number of device pixels, and not fewer
/// than one.
pub fn hairline() -> Pixels {
    snap(px(1.0)).max(px(1.0 / screen_scale()))
}

/// The size of a rem at the zoom now, which the windows are set to.
pub fn rem_size() -> Pixels {
    px(scale(REM))
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::*;

    /// The zoom and the screen scale are global, and tests run at the same time, so each test that
    /// moves them holds this for as long as it runs.
    static GLOBALS: Mutex<()> = Mutex::new(());

    fn hold() -> MutexGuard<'static, ()> {
        GLOBALS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[test]
    fn zooming_stays_within_limits_and_scales_sizes() {
        let _globals = hold();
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

    #[test]
    fn sizes_and_positions_fill_whole_device_pixels() {
        let _globals = hold();
        set(1.1);
        set_screen_scale(1.0);
        assert!((crisp(34.0).as_f32() - 37.0).abs() < 0.001);
        assert!((crisp(26.0).as_f32() - 29.0).abs() < 0.001);
        set(1.25);
        set_screen_scale(1.25);
        for size in [22.0, 24.0, 26.0, 30.0, 34.0, 36.0, 38.0] {
            let device = crisp(size).as_f32() * 1.25;
            assert!(
                (device - device.round()).abs() < 0.001,
                "{size} gives {device}"
            );
        }
        set_screen_scale(f32::NAN);
        set_screen_scale(0.0);
        assert!((screen_scale() - 1.25).abs() < f32::EPSILON);
        // Positions snap the same way, and a line is never thinner than a device pixel.
        let snapped = snap(px(10.3)).as_f32() * 1.25;
        assert!((snapped - snapped.round()).abs() < 0.001, "{snapped}");
        assert!((hairline().as_f32() * 1.25 - 1.0).abs() < 0.001);
        set_screen_scale(1.5);
        assert!((hairline().as_f32() * 1.5 - 2.0).abs() < 0.001);
        set_screen_scale(1.0);
        assert!((snap(px(10.4)).as_f32() - 10.0).abs() < 0.001);
        assert!((hairline().as_f32() - 1.0).abs() < 0.001);
        set(1.0);
    }
}
