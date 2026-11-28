//! The ring a control shows while the keyboard has the focus on it.
//!
//! Every focusable control draws the same ring, so Tab always leaves a
//! clear trail. A plain control gets a calm ring: its one pixel edge turns
//! the ring color and a [`RING_WIDTH`] band, softer, follows just inside it.
//! The band is an inset shadow, which is painted over the background but
//! under the content, takes no room, is not clipped by what holds the
//! control and works on a transparent background too.
//!
//! A control filled with the accent would swallow a ring of that color, so
//! it gets a [`halo`](FocusRing::focus_halo) instead: the ring outside the
//! control, set off from it by a thin gap of the surface color.
//!
//! The ring shows only after a key press, never after a click, as GPUI's
//! `focus_visible` decides, and the element must track a focus handle or
//! have a tab index for it to apply. The default button of a dialog is the exception: it has
//! the focus from the moment the dialog opens, and shows it, whatever the pointer did last.

use gpui_kit::{BoxShadow, Hsla, InteractiveElement, StyleRefinement, Styled as _, point, px};

use crate::zoom;

/// How thick the soft band inside the edge of a ring is, in pixels, at a zoom of one.
pub const RING_WIDTH: f32 = 1.0;

/// How much of the ring color the soft band has; the edge itself has all of it.
const RING_SOFTNESS: f32 = 0.3;

/// How thick the band of a halo is, in pixels, at a zoom of one.
const HALO_WIDTH: f32 = 2.0;

/// The width of the gap between a filled control and its halo, in pixels, at a zoom of one.
pub const HALO_GAP: f32 = 1.0;

/// A width of the ring at `zoom`: it grows with the controls it is drawn on, and never gets
/// thinner than a pixel.
fn ring_size(size: f32, zoom: f32) -> f32 {
    (size * zoom).max(1.0)
}

/// The soft band of the ring as a shadow to draw inside a control, at `zoom`.
pub(crate) fn ring_shadow(color: Hsla, zoom: f32) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: color.opacity(RING_SOFTNESS),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(ring_size(RING_WIDTH, zoom)),
        inset: true,
    }]
}

/// The halo as shadows to draw around a control with an opaque fill: the
/// outer band in the ring color, and over it the gap in the surface color, at `zoom`.
fn halo_shadow(color: Hsla, gap: Hsla, zoom: f32) -> Vec<BoxShadow> {
    let outside = |color, spread| BoxShadow {
        color,
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(spread),
        inset: false,
    };
    let (gap_width, ring_width) = (ring_size(HALO_GAP, zoom), ring_size(HALO_WIDTH, zoom));
    vec![
        outside(color, gap_width + ring_width),
        outside(gap, gap_width),
    ]
}

/// `style` with the ring in `color`.
fn ringed(mut style: StyleRefinement, color: Hsla) -> StyleRefinement {
    style.box_shadow = Some(ring_shadow(color, zoom::factor()));
    style.border_color(color)
}

/// `style` with the halo in `color` and `gap` between it and the control.
fn haloed(mut style: StyleRefinement, color: Hsla, gap: Hsla) -> StyleRefinement {
    style.box_shadow = Some(halo_shadow(color, gap, zoom::factor()));
    style
}

/// Gives a control the shared keyboard focus ring.
pub trait FocusRing: InteractiveElement + Sized {
    /// Draws the ring in `color` while the control has the focus from the
    /// keyboard. Pick a color that stands out from the control's own
    /// fill: the theme's ring color on a plain control, the text color on
    /// one filled with the accent.
    #[must_use]
    fn focus_ring(self, color: Hsla) -> Self {
        self.focus_visible(move |style| ringed(style, color))
    }

    /// [`focus_ring`](Self::focus_ring) for a control that has the focus before any key was
    /// pressed, which the ring is drawn on whenever it has it, from a key or not.
    #[must_use]
    fn focused_ring(self, color: Hsla) -> Self {
        self.focus(move |style| ringed(style, color))
    }

    /// Draws the ring in `color` outside the control while it has the
    /// focus from the keyboard, with a gap of `surface` between them. Only
    /// for a control whose fill is opaque, as the ring is drawn behind it.
    #[must_use]
    fn focus_halo(self, color: Hsla, surface: Hsla) -> Self {
        self.focus_visible(move |style| haloed(style, color, surface))
    }

    /// [`focus_halo`](Self::focus_halo) for a control that has the focus before any key was
    /// pressed, as [`focused_ring`](Self::focused_ring) is for the ring.
    #[must_use]
    fn focused_halo(self, color: Hsla, surface: Hsla) -> Self {
        self.focus(move |style| haloed(style, color, surface))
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
        let shadows = ring_shadow(color, 1.0);
        assert_eq!(shadows.len(), 1);
        assert!(shadows[0].inset);
        assert_eq!(shadows[0].color, color.opacity(RING_SOFTNESS));
        assert_eq!(shadows[0].spread_radius, px(RING_WIDTH));
        assert_eq!(shadows[0].blur_radius, px(0.0));
    }

    #[test]
    fn the_halo_is_a_band_around_a_gap_painted_over_it() {
        let (ring, surface) = (hsla(0.6, 0.8, 0.5, 1.0), hsla(0.0, 0.0, 0.98, 1.0));
        let shadows = halo_shadow(ring, surface, 1.0);
        assert_eq!(shadows.len(), 2);
        assert!(shadows.iter().all(|shadow| !shadow.inset));
        assert_eq!(shadows[0].color, ring);
        assert_eq!(shadows[0].spread_radius, px(HALO_GAP + HALO_WIDTH));
        // The gap comes later, so it covers the inner part of the band.
        assert_eq!(shadows[1].color, surface);
        assert_eq!(shadows[1].spread_radius, px(HALO_GAP));
    }

    #[test]
    fn the_ring_grows_with_the_zoom_and_stays_visible_when_small() {
        let color = hsla(0.6, 0.8, 0.5, 1.0);
        assert_eq!(ring_shadow(color, 1.5)[0].spread_radius, px(1.5));
        assert_eq!(ring_shadow(color, 0.5)[0].spread_radius, px(1.0));
        assert_eq!(ring_shadow(color, 0.25)[0].spread_radius, px(1.0));
        let halo = halo_shadow(color, color, 2.0);
        assert_eq!(halo[0].spread_radius, px(6.0));
        assert_eq!(halo[1].spread_radius, px(2.0));
    }
}
