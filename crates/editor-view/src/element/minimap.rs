//! Painting of the minimap.

use vireo_ui::gpui::{Bounds, ContentMask, Hsla, Pixels, Window, fill, point, px, size};

use crate::minimap::{Block, LineBlocks, PADDING, PLAIN};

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

/// A line of text as the minimap draws it.
pub(crate) struct Row {
    /// Pixels from the top of the minimap.
    pub y: f32,
    /// Which row of a wrapped line this is.
    pub piece: u16,
    pub blocks: LineBlocks,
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
    pub rows: Vec<Row>,
    /// The color of each highlight class, then of plain text.
    pub palette: [Hsla; PLAIN as usize + 1],
    /// Pixels for each column of text, and how many columns fit.
    pub cell: f32,
    pub columns: usize,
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
            self.paint_text(window);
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

    /// The blocks of text, snapped to device pixels so they stay crisp.
    fn paint_text(&self, window: &mut Window) {
        let scale = window.scale_factor();
        let snap = |value: f32| (value * scale).round() / scale;
        let left = self.bounds.left().as_f32() + PADDING;
        let top = self.bounds.top().as_f32();
        let height = snap(2.0 * self.cell);
        for line in &self.rows {
            let y = px(snap(top + line.y));
            for block in line.blocks.iter().filter(|block| block.row == line.piece) {
                let Some(len) = self.visible_len(block) else {
                    continue;
                };
                let x = snap(left + count(block.start) * self.cell);
                let width = snap(count(len) * self.cell).max(1.0 / scale);
                let area = Bounds::new(point(px(x), y), size(px(width), px(height)));
                window.paint_quad(fill(area, self.palette[usize::from(block.color)]));
            }
        }
    }

    /// Columns of `block` that fit in the minimap; none when it starts past them.
    fn visible_len(&self, block: &Block) -> Option<u32> {
        let room = u32::try_from(self.columns)
            .unwrap_or(u32::MAX)
            .checked_sub(block.start)?;
        (room > 0).then_some(block.len.min(room))
    }
}

/// A column count as pixels.
#[expect(
    clippy::cast_precision_loss,
    reason = "columns are far below f32's exact integer range"
)]
fn count(columns: u32) -> f32 {
    columns as f32
}
