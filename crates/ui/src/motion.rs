//! What the controls that move share: how a spring feels, and how colors blend while
//! they change.
//!
//! GPUI's animations already hold still when [`reduce_motion`](gpui_kit::App::reduce_motion)
//! is on, which the `workbench.reduce_motion` setting turns on for the whole application: a
//! switch then jumps to its new state and a spinner stops turning.

use gpui_kit::{Hsla, Rgba, SpringConfig};

/// The spring that moves a knob, a thumb or a highlight to where it belongs: quick, and
/// settling with the smallest overshoot.
pub const SNAP: SpringConfig = SpringConfig::new(700.0, 42.0, 1.0);

/// The color `t` of the way from `from` to `to`, `t` being clamped to `0..=1`.
///
/// The blend is made in RGB, which keeps the middle of two colors from passing through
/// a hue neither of them has, as it does in HSL.
#[must_use]
pub fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let (a, b) = (Rgba::from(from), Rgba::from(to));
    let step = |from: f32, to: f32| from + (to - from) * t;
    Hsla::from(Rgba {
        r: step(a.r, b.r),
        g: step(a.g, b.g),
        b: step(a.b, b.b),
        a: step(a.a, b.a),
    })
}

#[cfg(test)]
mod tests {
    use gpui_kit::{hsla, rgb};

    use super::*;

    #[test]
    fn the_ends_of_a_mix_are_its_colors() {
        let (red, blue) = (hsla(0.0, 1.0, 0.5, 1.0), hsla(0.66, 1.0, 0.5, 1.0));
        assert_eq!(Rgba::from(mix(red, blue, 0.0)), Rgba::from(red));
        let end = Rgba::from(mix(red, blue, 1.0));
        let blue = Rgba::from(blue);
        assert!((end.r - blue.r).abs() < 1e-4 && (end.b - blue.b).abs() < 1e-4);
    }

    #[test]
    fn the_middle_of_black_and_white_is_gray() {
        let middle = Rgba::from(mix(
            Hsla::from(rgb(0x0000_0000)),
            Hsla::from(rgb(0x00ff_ffff)),
            0.5,
        ));
        assert!((middle.r - 0.5).abs() < 1e-3);
        assert!((middle.g - 0.5).abs() < 1e-3);
    }

    #[test]
    fn a_mix_stays_between_its_ends() {
        let (a, b) = (hsla(0.1, 0.5, 0.2, 0.0), hsla(0.1, 0.5, 0.8, 1.0));
        assert_eq!(mix(a, b, -3.0).a, mix(a, b, 0.0).a);
        assert!((mix(a, b, 7.0).a - 1.0).abs() < 1e-4);
    }
}
