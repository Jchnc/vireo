//! How the canvas is seen: where it is panned to and how far it is zoomed.

use serde::{Deserialize, Serialize};

use super::geometry::Pt;

/// The most the canvas zooms out.
pub const MIN_ZOOM: f32 = 0.05;
/// The most the canvas zooms in.
pub const MAX_ZOOM: f32 = 16.0;

/// The part of the canvas in the window: the canvas point at the top left corner of the window
/// and how many pixels a canvas unit takes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    /// The canvas point at the window's top left corner.
    pub origin: Pt,
    /// Pixels to a canvas unit.
    pub zoom: f32,
}

impl Default for View {
    fn default() -> Self {
        Self {
            origin: [0.0, 0.0],
            zoom: 1.0,
        }
    }
}

impl View {
    /// The view with a zoom that is a number within the limits and an origin that is not past
    /// the limit of the canvas, as a file read from outside can have neither.
    #[must_use]
    pub fn bounded(self) -> Self {
        let zoom = if self.zoom.is_finite() {
            self.zoom.clamp(MIN_ZOOM, MAX_ZOOM)
        } else {
            Self::default().zoom
        };
        let mut origin = self.origin;
        super::shape::bounded_point(&mut origin);
        Self { origin, zoom }
    }

    /// Where a canvas point is in the window.
    pub fn to_screen(&self, p: Pt) -> Pt {
        [
            (p[0] - self.origin[0]) * self.zoom,
            (p[1] - self.origin[1]) * self.zoom,
        ]
    }

    /// The canvas point at a place in the window.
    pub fn to_canvas(&self, screen: Pt) -> Pt {
        [
            screen[0] / self.zoom + self.origin[0],
            screen[1] / self.zoom + self.origin[1],
        ]
    }

    /// Moves the canvas by `delta` pixels, as dragging it does.
    pub fn pan(&mut self, delta: Pt) {
        self.origin[0] -= delta[0] / self.zoom;
        self.origin[1] -= delta[1] / self.zoom;
    }

    /// Multiplies the zoom by `factor`, keeping the canvas point under the window position
    /// `at` where it is.
    pub fn zoom_at(&mut self, at: Pt, factor: f32) {
        let anchor = self.to_canvas(at);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.origin = [anchor[0] - at[0] / self.zoom, anchor[1] - at[1] / self.zoom];
    }

    /// Shows the box `min`–`max` whole in a window of `size` pixels, with `margin` pixels
    /// around it, and never bigger than it is.
    pub fn fit(min: Pt, max: Pt, size: Pt, margin: f32) -> Self {
        let width = (max[0] - min[0]).max(1.0);
        let height = (max[1] - min[1]).max(1.0);
        let zoom = ((size[0] - 2.0 * margin) / width)
            .min((size[1] - 2.0 * margin) / height)
            .clamp(MIN_ZOOM, 1.0);
        Self {
            origin: [
                f32::midpoint(min[0], max[0]) - size[0] / 2.0 / zoom,
                f32::midpoint(min[1], max[1]) - size[1] / 2.0 / zoom,
            ],
            zoom,
        }
    }

    /// Whether any of the box `min`–`max` is in a window of `size` pixels.
    pub fn sees(&self, min: Pt, max: Pt, size: Pt) -> bool {
        let top_left = self.to_screen(min);
        let bottom_right = self.to_screen(max);
        bottom_right[0] >= 0.0
            && bottom_right[1] >= 0.0
            && top_left[0] <= size[0]
            && top_left[1] <= size[1]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Pt, b: Pt) -> bool {
        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
    }

    #[test]
    fn a_point_goes_to_the_window_and_back() {
        let view = View {
            origin: [100.0, -40.0],
            zoom: 2.5,
        };
        let p = [13.0, 7.0];
        assert!(close(view.to_canvas(view.to_screen(p)), p));
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let mut view = View::default();
        let at = [300.0, 200.0];
        let under = view.to_canvas(at);
        view.zoom_at(at, 1.8);
        assert!(close(view.to_canvas(at), under));
        view.zoom_at(at, 0.4);
        assert!(close(view.to_canvas(at), under));
    }

    #[test]
    fn the_zoom_stays_within_its_limits() {
        let mut view = View::default();
        view.zoom_at([0.0, 0.0], 1e6);
        assert!((view.zoom - MAX_ZOOM).abs() < f32::EPSILON);
        view.zoom_at([0.0, 0.0], 1e-9);
        assert!((view.zoom - MIN_ZOOM).abs() < f32::EPSILON);
    }

    #[test]
    fn dragging_moves_the_canvas_with_the_pointer() {
        let mut view = View {
            origin: [0.0, 0.0],
            zoom: 2.0,
        };
        let before = view.to_screen([10.0, 10.0]);
        view.pan([30.0, -10.0]);
        let after = view.to_screen([10.0, 10.0]);
        assert!(close(after, [before[0] + 30.0, before[1] - 10.0]));
    }

    #[test]
    fn fitting_centers_the_box_and_zooms_out_to_hold_it() {
        let view = View::fit([0.0, 0.0], [2000.0, 1000.0], [1000.0, 500.0], 20.0);
        assert!(view.zoom < 0.5);
        let center = view.to_screen([1000.0, 500.0]);
        assert!(close(center, [500.0, 250.0]));
        let small = View::fit([0.0, 0.0], [10.0, 10.0], [1000.0, 500.0], 20.0);
        assert!(
            (small.zoom - 1.0).abs() < f32::EPSILON,
            "a small drawing is not blown up"
        );
    }

    #[test]
    fn what_is_off_the_window_is_not_seen() {
        let view = View::default();
        let size = [800.0, 600.0];
        assert!(view.sees([10.0, 10.0], [20.0, 20.0], size));
        assert!(view.sees([790.0, 590.0], [900.0, 700.0], size));
        assert!(!view.sees([900.0, 10.0], [950.0, 20.0], size));
        assert!(!view.sees([-50.0, 10.0], [-10.0, 20.0], size));
    }
}
