//! The ring a control shows while the keyboard has the focus on it.
//!
//! Every focusable control draws the same ring, so Tab always leaves a
//! clear trail. A plain control gets a [`RING_WIDTH`] band of the ring
//! color just inside its edge: an inset shadow, which is painted over the
//! background but under the content, takes no room, is not clipped by what
//! holds the control and works on a transparent background too.
//!
//! A control filled with the accent would swallow a ring of that color, so
//! it gets a [`halo`](FocusRing::focus_halo) instead: the ring outside the
//! control, set off from it by a thin gap of the surface color.
//!
//! The ring shows only after a key press, never after a click, as GPUI's
//! `focus_visible` decides, and the element must track a focus handle or
//! have a tab index for it to apply.

use gpui_kit::{BoxShadow, Hsla, InteractiveElement, Styled as _, point, px};

/// How thick the ring is, in pixels.
pub const RING_WIDTH: f32 = 2.0;

/// The width of the gap between a filled control and its halo, in pixels.
pub const HALO_GAP: f32 = 1.0;

/// The ring as a shadow to draw inside a control.
fn ring_shadow(color: Hsla) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color,
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(RING_WIDTH),
        inset: true,
    }]
}

/// The halo as shadows to draw around a control with an opaque fill: the
/// outer band in the ring color, and over it the gap in the surface color.
fn halo_shadow(color: Hsla, gap: Hsla) -> Vec<BoxShadow> {
    let outside = |color, spread| BoxShadow {
        color,
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(spread),
        inset: false,
    };
    vec![
        outside(color, HALO_GAP + RING_WIDTH),
        outside(gap, HALO_GAP),
    ]
}

/// Gives a control the shared keyboard focus ring.
pub trait FocusRing: InteractiveElement + Sized {
    /// Draws the ring in `color` while the control has the focus from the
    /// keyboard. Pick a color that stands out from the control's own
    /// fill: the theme's ring color on a plain control, the text color on
    /// one filled with the accent.
    #[must_use]
    fn focus_ring(self, color: Hsla) -> Self {
        self.focus_visible(move |mut style| {
            style.box_shadow = Some(ring_shadow(color));
            style.border_color(color)
        })
    }

    /// Draws the ring in `color` outside the control while it has the
    /// focus from the keyboard, with a gap of `surface` between them. Only
    /// for a control whose fill is opaque, as the ring is drawn behind it.
    #[must_use]
    fn focus_halo(self, color: Hsla, surface: Hsla) -> Self {
        self.focus_visible(move |mut style| {
            style.box_shadow = Some(halo_shadow(color, surface));
            style
        })
    }
}

impl<E: InteractiveElement> FocusRing for E {}

#[cfg(test)]
mod tests {
    use gpui_kit::hsla;

    use super::*;

    #[test]
    fn the_ring_is_an_inset_band_in_the_given_color() {
        let color = hsla(0.6, 0.8, 0.5, 1.0);
        let shadows = ring_shadow(color);
        assert_eq!(shadows.len(), 1);
        assert!(shadows[0].inset);
        assert_eq!(shadows[0].color, color);
        assert_eq!(shadows[0].spread_radius, px(RING_WIDTH));
        assert_eq!(shadows[0].blur_radius, px(0.0));
    }

    #[test]
    fn the_halo_is_a_band_around_a_gap_painted_over_it() {
        let (ring, surface) = (hsla(0.6, 0.8, 0.5, 1.0), hsla(0.0, 0.0, 0.98, 1.0));
        let shadows = halo_shadow(ring, surface);
        assert_eq!(shadows.len(), 2);
        assert!(shadows.iter().all(|shadow| !shadow.inset));
        assert_eq!(shadows[0].color, ring);
        assert_eq!(shadows[0].spread_radius, px(HALO_GAP + RING_WIDTH));
        // The gap comes later, so it covers the inner part of the band.
        assert_eq!(shadows[1].color, surface);
        assert_eq!(shadows[1].spread_radius, px(HALO_GAP));
    }
}
