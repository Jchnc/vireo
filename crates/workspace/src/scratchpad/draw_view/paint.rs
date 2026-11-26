//! Painting the canvas of a drawing: one frame of it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use vireo_scratchpad::{Element, Pt, View};
use vireo_ui::gpui::{App, Bounds, Hsla, Pixels, Window};

use crate::scratchpad::canvas::{
    Chrome, Frame, Grid, Live, Pictures, Tessellations, paint_chrome, paint_grid, paint_ring,
    paint_scene,
};

/// What the canvas shows besides the elements themselves: what is picked and what is being
/// dragged.
pub(super) struct Shown {
    /// What is drawn over the elements.
    pub chrome: Chrome,
    /// The picked elements that are being moved, by key, by how much, and whether they are
    /// copied.
    pub moving: Option<(HashSet<u64>, Pt, bool)>,
    /// What is painted in the place of elements that are being changed, by their names.
    pub standing_in: HashMap<u64, Option<Element>>,
    /// The grid, and the color of its lines.
    pub grid: Option<(Grid, Hsla)>,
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
    /// Where the eraser is, how far it reaches, and the color of its ring.
    pub ring: Option<(Pt, f32, Hsla)>,
}

impl CanvasPaint {
    /// Paints the canvas in `bounds`: the grid, the elements in the order they are stacked,
    /// then what is picked and the pointer.
    pub(super) fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let frame = Frame {
            origin: bounds.origin,
            zoom: self.view.zoom,
            top_left: self.view.origin,
        };
        let shown = &self.shown;
        if let Some((grid, color)) = shown.grid {
            paint_grid(window, bounds, frame, grid, color);
        }
        let live = Live {
            moving: shown
                .moving
                .as_ref()
                .map(|(keys, delta, copy)| (keys, *delta, *copy)),
            standing_in: &shown.standing_in,
        };
        let settled = paint_scene(
            window,
            cx,
            &mut self.tessellations.borrow_mut(),
            &mut self.pictures.borrow_mut(),
            &self.elements,
            frame,
            bounds,
            &live,
        );
        if let Some(element) = &self.live {
            Tessellations::paint_once(window, cx, element, frame);
        }
        paint_chrome(window, cx, &shown.chrome, frame);
        if let Some((at, radius, color)) = self.ring {
            paint_ring(window, bounds, at, radius, color);
        }
        if !settled {
            window.request_animation_frame();
        }
    }
}
