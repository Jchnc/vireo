//! Code lenses in a frame: muted text after the end of a line that lights up under the pointer,
//! written the way the links of a merge conflict are.

use std::rc::Rc;

use vireo_ui::gpui::{
    App, Bounds, Context, Hsla, Pixels, Point, ShapedLine, Window, fill, point, px, size,
};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::ghost::Ghost;
use super::inline::Inline;
use super::lightbulb::BulbMark;
use super::{Grid, paint_line, shape_text};
use crate::geometry::count_f32;
use crate::lines::{ShapedRow, TextStyle};
use crate::rows::Visible;
use crate::view::EditorView;

/// Space between the end of the line and the first lens, in digit widths.
const GAP_COLUMNS: f32 = 4.0;
/// Space kept free at the view edge.
const EDGE: f32 = 12.0;
/// How much of the muted text color a lens keeps.
const OPACITY: f32 = 0.85;
/// How much of the muted text color the dots between lenses keep.
const DOT_OPACITY: f32 = 0.45;
/// What stands between two lenses.
const DOT: &str = "  \u{b7}  ";
/// The thickness of the underline of a lens under the pointer, and how far under the text it sits.
const UNDERLINE: f32 = 1.0;
const UNDERLINE_INSET: f32 = 4.0;

/// A piece of text written after a line, with the underline of a lens under the pointer.
struct Piece {
    origin: Point<Pixels>,
    line: ShapedLine,
    underline: Option<(Bounds<Pixels>, Hsla)>,
}

/// The lenses of a frame.
#[derive(Default)]
pub(super) struct LensMarks {
    pieces: Vec<Piece>,
    /// Where each lens can be clicked: its entry and its title.
    pub hits: Vec<(Bounds<Pixels>, (usize, usize))>,
}

impl LensMarks {
    pub(super) fn paint(&self, line_height: Pixels, window: &mut Window, cx: &mut App) {
        for piece in &self.pieces {
            paint_line(&piece.line, piece.origin, line_height, window, cx);
            if let Some((bounds, color)) = piece.underline {
                window.paint_quad(fill(bounds, color));
            }
        }
    }
}

impl EditorView {
    /// What is written after lines: the code lenses of the lines in view, and the blame of the
    /// line of the cursor, which a line with a lens leaves to it.
    pub(super) fn after_line_text(
        &mut self,
        text: (&Visible, &[Rc<ShapedRow>]),
        (grid, style): (&Grid, &TextStyle),
        (inline, bulb): (&Inline, &BulbMark),
        window_cx: (&Window, &Context<Self>),
    ) -> (LensMarks, Option<Ghost>) {
        let lens = self.lens_marks(text, (grid, style), inline, window_cx);
        let ghost = self.blame_ghost(text, grid, style, (inline, bulb), window_cx);
        (lens, ghost)
    }

    /// The lenses on the lines in view. Remembers where they are, for the pointer, and which
    /// lines have them, for the text that would be written after the same lines.
    pub(super) fn lens_marks(
        &mut self,
        (rows, shaped): (&Visible, &[Rc<ShapedRow>]),
        (grid, style): (&Grid, &TextStyle),
        inline: &Inline,
        (window, cx): (&Window, &Context<Self>),
    ) -> LensMarks {
        let mut out = LensMarks::default();
        self.lens.hits.clear();
        self.lens.lines.clear();
        let colors = &cx.vireo_theme().colors;
        let muted = Hsla::from(color(colors.text_muted));
        let accent = Hsla::from(color(colors.accent));
        let text_left = grid.bounds.left() + px(grid.gutter);
        let text = Bounds::from_corners(
            point(text_left, grid.bounds.top()),
            grid.bounds.bottom_right(),
        );
        let right = text.right() - px(EDGE);
        for (entry, line) in self.placed_lenses() {
            let Some(at) = rows.index_of(line) else {
                continue;
            };
            let Some(shaped_row) = shaped.get(at) else {
                continue;
            };
            let Some(last) = shaped_row.pieces().len().checked_sub(1) else {
                continue;
            };
            if self.folds.folded_at(line).is_some() || inline.has(line) {
                continue;
            }
            let top = grid.row_top(line) + px(count_f32(last) * grid.line_height);
            let mut x =
                grid.origin_x + shaped_row.end_x(last) + px(GAP_COLUMNS * style.digit_width);
            let mut drawn = false;
            for (item, title) in self.lens.titles(entry).iter().enumerate() {
                let lit = self.lens.hovered == Some((entry, item));
                let link = shape_text(
                    title.clone(),
                    if lit { accent } else { muted.opacity(OPACITY) },
                    style,
                    window,
                );
                let dot = (item > 0)
                    .then(|| shape_text(DOT.to_owned(), muted.opacity(DOT_OPACITY), style, window));
                let dot_width = dot.as_ref().map_or(px(0.0), ShapedLine::width);
                if x + dot_width + link.width() > right {
                    break;
                }
                if let Some(dot) = dot {
                    out.pieces.push(Piece {
                        origin: point(x, top),
                        line: dot,
                        underline: None,
                    });
                    x += dot_width;
                }
                let area = Bounds::new(point(x, top), size(link.width(), px(grid.line_height)));
                let visible = text.intersect(&area);
                if !visible.is_empty() {
                    out.hits.push((visible, (entry, item)));
                }
                let underline = lit.then(|| {
                    (
                        Bounds::new(
                            point(x, top + px(grid.line_height - UNDERLINE_INSET)),
                            size(link.width(), px(UNDERLINE)),
                        ),
                        accent,
                    )
                });
                x += link.width();
                out.pieces.push(Piece {
                    origin: area.origin,
                    line: link,
                    underline,
                });
                drawn = true;
            }
            if drawn {
                self.lens.lines.insert(line);
            }
        }
        self.lens.hits.clone_from(&out.hits);
        out
    }
}
