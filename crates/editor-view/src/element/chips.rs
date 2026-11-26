//! Chips in the text: the small labels with an icon that stand in place of words such as a
//! reference to a file. The shaped text holds the label; what is drawn here is the rounded
//! background behind it and the icon in front of it, and where a click lands.

use std::ops::Range;
use std::rc::Rc;

use vireo_ui::gpui::{
    AnyElement, App, Bounds, Context, Hsla, Pixels, Point, TransformationMatrix, Window, fill,
    point, px, size,
};
use vireo_ui::{ActiveVireoTheme as _, color};

use vireo_ui::tip::Tip;

use super::{Grid, HINT_INSET, HINT_PAD, tip_over};
use crate::inlays::{CHIP_ICON_COLUMNS, ChipLook, ChipTone};
use crate::lines::ShapedRow;
use crate::rows::Visible;
use crate::view::EditorView;

/// How round the corners of a chip are.
const RADIUS: f32 = 4.0;
/// How much of the muted text color a chip's background has.
const BACKGROUND: f32 = 0.14;
/// The same under the pointer.
const HOVERED: f32 = 0.26;
/// How much room the icon is given inside the columns left for it, at its sides.
const ICON_MARGIN: f32 = 1.5;

/// One chip in view.
pub(crate) struct ChipBox {
    /// Where it is drawn, in the window.
    pub bounds: Bounds<Pixels>,
    /// How it is drawn.
    pub look: ChipLook,
    /// The words it stands for, as byte offsets in the text.
    pub words: Range<usize>,
}

/// The chips of a frame.
#[derive(Default)]
pub(super) struct ChipMarks {
    pub boxes: Vec<ChipBox>,
    /// Over each chip, what it points at.
    tips: Vec<AnyElement>,
    /// The chip under the pointer, which is lit.
    hovered: Option<usize>,
    color: Hsla,
    error: Hsla,
    digit_width: f32,
}

impl ChipMarks {
    /// Lays out the tips of the chips.
    pub(super) fn prepaint_tips(&mut self, window: &mut Window, cx: &mut App) {
        self.tips = self
            .boxes
            .iter()
            .enumerate()
            .map(|(index, chip)| {
                let tip = Tip::new(chip.look.tip.clone());
                tip_over("chip", index, (chip.bounds, tip), window, cx)
            })
            .collect();
    }

    pub(super) fn paint_tips(&mut self, window: &mut Window, cx: &mut App) {
        for tip in &mut self.tips {
            tip.paint(window, cx);
        }
    }

    /// Where each chip is and the words it stands for, for the pointer.
    pub(super) fn hits(&self) -> Vec<(Bounds<Pixels>, Range<usize>)> {
        self.boxes
            .iter()
            .map(|chip| (chip.bounds, chip.words.clone()))
            .collect()
    }

    /// The backgrounds, which go under the text.
    pub(super) fn paint_backgrounds(&self, window: &mut Window) {
        for (index, chip) in self.boxes.iter().enumerate() {
            let tint = match chip.look.tone {
                ChipTone::Missing => self.error,
                ChipTone::Normal | ChipTone::Dimmed => self.color,
            };
            let level = if self.hovered == Some(index) {
                HOVERED
            } else {
                BACKGROUND
            };
            window.paint_quad(fill(chip.bounds, tint.opacity(level)).corner_radii(px(RADIUS)));
        }
    }

    /// The icons, which go over the text, in the room its first columns leave.
    pub(super) fn paint_icons(&self, window: &mut Window, cx: &App) {
        for chip in &self.boxes {
            let slot = px(self.digit_width * count(CHIP_ICON_COLUMNS));
            let side = (chip.bounds.size.height - px(2.0 * HINT_INSET)).min(slot) - px(ICON_MARGIN);
            let origin = point(
                chip.bounds.left() + px(HINT_PAD) + (slot - side) / 2.0,
                chip.bounds.top() + (chip.bounds.size.height - side) / 2.0,
            );
            let tint = match chip.look.tone {
                ChipTone::Dimmed => chip.look.tint.opacity(0.6),
                _ => chip.look.tint,
            };
            if let Err(error) = window.paint_svg(
                Bounds::new(origin, size(side, side)),
                chip.look.icon.clone(),
                None,
                TransformationMatrix::unit(),
                tint,
                cx,
            ) {
                tracing::warn!(%error, "failed to paint the icon of a chip");
            }
        }
    }
}

/// `columns` as a float.
fn count(columns: usize) -> f32 {
    crate::geometry::count_f32(columns)
}

impl EditorView {
    /// The chips of the lines in view.
    pub(super) fn chip_marks(
        &self,
        rows: &Visible,
        shaped: &[Rc<ShapedRow>],
        grid: &Grid,
        digit_width: f32,
        cx: &Context<Self>,
    ) -> ChipMarks {
        let colors = &cx.vireo_theme().colors;
        let mut marks = ChipMarks {
            color: Hsla::from(color(colors.text_muted)),
            error: Hsla::from(color(colors.error)),
            hovered: self.chip_hover,
            digit_width,
            ..ChipMarks::default()
        };
        let buffer = self.editor.buffer();
        for (line, row) in rows.iter().zip(shaped) {
            for pill in row.pills() {
                let Some((look, columns)) = &pill.chip else {
                    continue;
                };
                let band = grid.line_box(
                    line,
                    pill.row,
                    pill.from - px(HINT_PAD),
                    pill.to + px(HINT_PAD),
                );
                let bounds = Bounds::new(
                    point(band.left(), band.top() + px(HINT_INSET)),
                    size(band.size.width, band.size.height - px(2.0 * HINT_INSET)),
                );
                let start = buffer.point_to_offset(vireo_editor_core::Point {
                    row: line,
                    column: columns.start,
                });
                marks.boxes.push(ChipBox {
                    bounds,
                    look: look.clone(),
                    words: start..start + columns.len(),
                });
            }
        }
        marks
    }

    /// The chip under `position`, by its place in the frame.
    pub(crate) fn chip_hit(&self, position: Point<Pixels>) -> Option<usize> {
        self.chip_hits
            .iter()
            .position(|(bounds, _)| bounds.contains(&position))
    }

    /// The words of the chip `index` of the frame.
    pub(crate) fn chip_words(&self, index: usize) -> Option<Range<usize>> {
        self.chip_hits.get(index).map(|(_, words)| words.clone())
    }
}
