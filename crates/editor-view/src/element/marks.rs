//! Fold chevrons in the gutter and the pills that stand for folded lines.

use std::rc::Rc;

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::{
    App, Bounds, Context, Hsla, Pixels, Point, ShapedLine, SharedString, TransformationMatrix,
    Window, fill, point, px, size,
};
use vireo_ui::zoom::zoomed;
use vireo_ui::{ActiveVireoTheme as _, color};

use super::{Grid, paint_line, shape_text};
use crate::geometry::{count_f32, gutter_padding_right};
use crate::lines::{ShapedRow, TextStyle};
use crate::rows::Visible;
use crate::view::EditorView;

/// Side of the chevron icon.
const ICON: f32 = 14.0;
/// Space between a folded line's text and its pill.
const PILL_GAP: f32 = 8.0;
/// Space between the edge of a pill and its text.
const PILL_PAD: f32 = 6.0;
/// How far a pill keeps from the top and bottom of its row.
const PILL_INSET: f32 = 3.0;
const PILL_RADIUS: f32 = 4.0;
const PILL_OPACITY: f32 = 0.2;
/// What a pill shows in place of the folded lines.
pub(super) const PILL_TEXT: &str = "\u{22EF}";

/// What the folds add to a frame.
pub(super) struct FoldMarks {
    /// Chevron icons by box, icon path and color.
    pub chevrons: Vec<(Bounds<Pixels>, SharedString, Hsla)>,
    /// Pills by box and where their text starts.
    pub pills: Vec<(Bounds<Pixels>, Point<Pixels>)>,
    /// The text of the pills, shaped once.
    pub glyph: Option<ShapedLine>,
    pub background: Hsla,
    /// Where a click folds or unfolds, with the line it does that to.
    pub hits: Vec<(Bounds<Pixels>, usize)>,
}

impl FoldMarks {
    pub(super) fn paint_chevrons(&self, window: &mut Window, cx: &App) {
        for (bounds, path, color) in &self.chevrons {
            if let Err(error) = window.paint_svg(
                *bounds,
                path.clone(),
                None,
                TransformationMatrix::unit(),
                *color,
                cx,
            ) {
                tracing::warn!(%error, "failed to paint a fold chevron");
            }
        }
    }

    pub(super) fn paint_pills(&self, line_height: Pixels, window: &mut Window, cx: &mut App) {
        for pill in &self.pills {
            if let Some(glyph) = &self.glyph {
                paint_pill(*pill, glyph, self.background, line_height, window, cx);
            }
        }
    }
}

/// The background of the pills for text `muted`.
pub(super) fn pill_background(muted: Hsla) -> Hsla {
    muted.opacity(PILL_OPACITY)
}

/// Draws a pill from its box and the origin of its `glyph`.
pub(super) fn paint_pill(
    (bounds, origin): (Bounds<Pixels>, Point<Pixels>),
    glyph: &ShapedLine,
    background: Hsla,
    line_height: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    window.paint_quad(fill(bounds, background).corner_radii(px(PILL_RADIUS)));
    paint_line(glyph, origin, line_height, window, cx);
}

impl EditorView {
    /// The chevrons of the visible lines that can fold, and the pills of
    /// those that are folded. Chevrons of lines that are not folded show
    /// while the pointer is over the gutter.
    pub(super) fn fold_marks(
        &self,
        rows: &Visible,
        shaped: &[Rc<ShapedRow>],
        grid: &Grid,
        style: &TextStyle,
        window: &Window,
        cx: &Context<Self>,
    ) -> FoldMarks {
        let colors = &cx.vireo_theme().colors;
        let muted = Hsla::from(color(colors.text_muted));
        let mut marks = FoldMarks {
            chevrons: Vec::new(),
            pills: Vec::new(),
            glyph: None,
            background: pill_background(muted),
            hits: Vec::new(),
        };
        if !self.appearance.folding {
            return marks;
        }
        let number = Hsla::from(color(colors.editor_line_number));
        let right = grid.bounds.left() + px(grid.gutter - gutter_padding_right());
        let left = right - px(grid.folds);
        for (line, shaped_row) in rows.iter().zip(shaped) {
            let folded = self.folds.folded_at(line).is_some();
            if !folded && self.folds.range_at(line).is_none() {
                continue;
            }
            let top = grid.row_top(line);
            let slot = Bounds::new(point(left, top), size(px(grid.folds), px(grid.line_height)));
            marks.hits.push((slot, line));
            if folded || self.fold_ui.hovered {
                let (icon, color) = if folded {
                    (IconName::ChevronRight, muted)
                } else {
                    (IconName::ChevronDown, number)
                };
                marks.chevrons.push((
                    Bounds::centered_at(slot.center(), size(zoomed(ICON), zoomed(ICON))),
                    icon.path(),
                    color,
                ));
            }
            if folded {
                add_pill(&mut marks, line, shaped_row, grid, (muted, style, window));
            }
        }
        marks
    }
}

/// Adds the pill after the last row of folded line `line`.
fn add_pill(
    marks: &mut FoldMarks,
    line: usize,
    shaped: &ShapedRow,
    grid: &Grid,
    (color, style, window): (Hsla, &TextStyle, &Window),
) {
    let Some(last) = shaped.pieces().len().checked_sub(1) else {
        return;
    };
    let glyph = marks
        .glyph
        .get_or_insert_with(|| shape_text(PILL_TEXT.to_owned(), color, style, window));
    let origin = point(grid.origin_x, grid.row_top(line));
    let pill = pill_after(shaped, last, origin, grid.line_height, glyph);
    marks.pills.push(pill);
    marks.hits.push((pill.0, line));
}

/// The box of a pill drawn after row `row` of a line whose first row is at
/// `origin`, and where the text `glyph` of the pill starts.
pub(super) fn pill_after(
    shaped: &ShapedRow,
    row: usize,
    origin: Point<Pixels>,
    line_height: f32,
    glyph: &ShapedLine,
) -> (Bounds<Pixels>, Point<Pixels>) {
    let text_end = origin.x + shaped.end_x(row);
    let row_top = origin.y + px(count_f32(row) * line_height);
    let x = text_end + px(PILL_GAP);
    let width = glyph.width() + px(2.0 * PILL_PAD);
    let bounds = Bounds::new(
        point(x, row_top + px(PILL_INSET)),
        size(width, px(line_height - 2.0 * PILL_INSET)),
    );
    (bounds, point(x + px(PILL_PAD), row_top))
}
