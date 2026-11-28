//! Painting a drawing: each element is tessellated once and moved to its place on every frame,
//! the pictures are textures made once, and what is picked, held and snapped to is drawn over it
//! all.
//!
//! Tessellating a line is what costs, not drawing it, so an element keeps the triangles it was
//! tessellated into. They are made at a scale of their own (a power of two near the zoom) and
//! scaled and translated to the window as they are painted, which is a pass over their
//! vertices. Elements that are off the window are not touched, and when the zoom moves far
//! enough to call for finer triangles only so many are made on one frame, the others keep the
//! ones they have until a later frame, so zooming through a drawing with thousands of strokes
//! does not stall.

mod chrome;
mod glyph;
mod pictures;
mod shapes;
mod text;

use vireo_scratchpad::{Ink, Pt};
use vireo_ui::gpui::component::Theme;
use vireo_ui::gpui::{Hsla, Pixels, Point, point, px};

pub(super) use self::chrome::{
    Chrome, Grid, HANDLE, Held, TURN_GAP, paint_chrome, paint_grid, paint_ring,
};
pub(super) use self::glyph::glyph;
pub(super) use self::pictures::{Pictures, Slot, texture_of};
pub(super) use self::shapes::{Live, Tessellations, paint_scene, ui_font};
pub(super) use self::text::{Align, Block, chip_in};

/// A color of the theme for an ink.
pub(super) fn ink_color(ink: Ink, theme: &Theme) -> Hsla {
    match ink {
        Ink::Ink => theme.foreground,
        Ink::Gray => theme.muted_foreground,
        Ink::Red => theme.red,
        Ink::Amber => theme.yellow,
        Ink::Green => theme.green,
        Ink::Cyan => theme.cyan,
        Ink::Blue => theme.blue,
        Ink::Violet => theme.magenta,
    }
}

/// Where the canvas is in the window.
#[derive(Clone, Copy)]
pub(super) struct Frame {
    /// The window's position of the canvas point at the top left of the canvas.
    pub origin: Point<Pixels>,
    /// Pixels to a canvas unit.
    pub zoom: f32,
    /// The canvas point at the top left of the canvas.
    pub top_left: Pt,
}

impl Frame {
    /// The frame with everything in it moved by `delta` canvas units.
    #[must_use]
    pub(super) fn shifted(self, delta: Pt) -> Self {
        Self {
            top_left: [self.top_left[0] - delta[0], self.top_left[1] - delta[1]],
            ..self
        }
    }

    /// Where a canvas point is in the window.
    pub(super) fn to_window(self, p: Pt) -> Point<Pixels> {
        point(
            self.origin.x + px((p[0] - self.top_left[0]) * self.zoom),
            self.origin.y + px((p[1] - self.top_left[1]) * self.zoom),
        )
    }
}
