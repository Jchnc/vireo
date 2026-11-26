//! Painting the canvas of a drawing: one frame of it.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use vireo_scratchpad::{Element, Pt, View};
use vireo_ui::gpui::{
    App, BorderStyle, Bounds, Corners, Edges, Hsla, Pixels, Window, point, px, quad, size,
};

use super::ERASER_RADIUS;
use crate::scratchpad::canvas::{
    Frame, Live, Pictures, Tessellations, paint_marquee, paint_picked, paint_pictures,
};

/// What the canvas shows besides the elements themselves: what is picked and what is being
/// dragged.
pub(super) struct Shown {
    /// The elements that are picked.
    pub picked: Vec<u64>,
    /// The picked elements that are being moved, and by how much.
    pub moving: Option<(HashSet<u64>, Pt)>,
    /// The picture that is being resized, and the box it has now.
    pub resizing: Option<(u64, Pt, Pt)>,
    /// The box being dragged around elements.
    pub marquee: Option<(Pt, Pt)>,
}

/// Everything one frame of the canvas is painted from, taken from the view so that painting
/// does not hold it.
pub(super) struct CanvasPaint {
    pub elements: Vec<Arc<Element>>,
    pub view: View,
    /// What the pointer is drawing, which is not in the drawing yet.
    pub live: Option<Element>,
    pub tessellations: Rc<RefCell<Tessellations>>,
    pub pictures: Rc<RefCell<Pictures>>,
    pub shown: Shown,
    /// Where the eraser is, and the color of its ring.
    pub ring: Option<(Pt, Hsla)>,
}

impl CanvasPaint {
    /// Paints the canvas in `bounds`: the pictures first, then everything drawn, then what is
    /// picked and the pointer.
    pub(super) fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let frame = Frame {
            origin: bounds.origin,
            zoom: self.view.zoom,
            top_left: self.view.origin,
        };
        let shown = &self.shown;
        let live = Live {
            moving: shown.moving.as_ref().map(|(ids, delta)| (ids, *delta)),
            resizing: shown.resizing,
        };
        paint_pictures(
            window,
            cx,
            &self.elements,
            frame,
            bounds,
            &mut self.pictures.borrow_mut(),
            &live,
        );
        let mut tessellations = self.tessellations.borrow_mut();
        tessellations.sweep(&self.elements);
        let settled = tessellations.paint(window, cx, &self.elements, frame, bounds, &live);
        if let Some(element) = &self.live {
            Tessellations::paint_once(window, cx, element, frame);
        }
        paint_picked(window, cx, &self.elements, &shown.picked, frame, &live);
        if let Some((from, to)) = shown.marquee {
            paint_marquee(window, cx, frame, from, to);
        }
        if let Some((at, color)) = self.ring {
            paint_ring(window, bounds, at, color);
        }
        if !settled {
            window.request_animation_frame();
        }
    }
}

/// The ring that shows what the eraser reaches, at `at` pixels from the corner of `bounds`.
fn paint_ring(window: &mut Window, bounds: Bounds<Pixels>, at: Pt, color: Hsla) {
    let radius = px(ERASER_RADIUS);
    let center = point(bounds.origin.x + px(at[0]), bounds.origin.y + px(at[1]));
    window.paint_quad(quad(
        Bounds::centered_at(center, size(radius * 2.0, radius * 2.0)),
        Corners::all(radius),
        Hsla::transparent_black(),
        Edges::all(px(1.0)),
        color,
        BorderStyle::Solid,
    ));
}
