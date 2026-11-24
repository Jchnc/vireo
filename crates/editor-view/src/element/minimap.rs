//! Painting of the minimap.

use vireo_ui::gpui::{Bounds, ContentMask, Hsla, Pixels, Window, fill, point, px, size};

/// Corners of the slider.
const SLIDER_RADIUS: f32 = 3.0;
/// How far the slider keeps from the edges of the minimap.
const SLIDER_INSET: f32 = 2.0;

/// How the slider shows: faint at rest, stronger under the pointer, strongest while held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grip {
    Idle,
    Hovered,
    Held,
}

impl Grip {
    /// Opacity of the slider's fill and of its edge.
    fn opacities(self) -> (f32, f32) {
        match self {
            Self::Idle => (0.07, 0.10),
            Self::Hovered => (0.13, 0.22),
            Self::Held => (0.20, 0.32),
        }
    }
}

/// What a frame draws of the minimap.
pub(crate) struct Minimap {
    pub bounds: Bounds<Pixels>,
    /// A faint tint over the background of the editor.
    pub tint: Hsla,
    /// The line between the minimap and the text.
    pub edge: Hsla,
    /// The viewport, from its top in pixels and its height.
    pub slider: (f32, f32),
    /// The color of the text, which the slider is tinted with.
    pub ink: Hsla,
    pub grip: Grip,
}

impl Minimap {
    pub(crate) fn paint(&self, window: &mut Window) {
        let bounds = self.bounds;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window.paint_quad(fill(bounds, self.tint));
            window.paint_quad(fill(
                Bounds::new(bounds.origin, size(px(1.0), bounds.size.height)),
                self.edge,
            ));
            let (fill_opacity, edge_opacity) = self.grip.opacities();
            let slider = Bounds::new(
                point(
                    bounds.left() + px(SLIDER_INSET),
                    bounds.top() + px(self.slider.0.round()),
                ),
                size(
                    bounds.size.width - px(2.0 * SLIDER_INSET),
                    px(self.slider.1.round()),
                ),
            );
            window.paint_quad(
                fill(slider, self.ink.opacity(fill_opacity))
                    .corner_radii(px(SLIDER_RADIUS))
                    .border_widths(px(1.0))
                    .border_color(self.ink.opacity(edge_opacity)),
            );
        });
    }
}
