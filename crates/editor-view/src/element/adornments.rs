//! The marks from outside the editor in a frame: tints behind lines, text
//! after them, icons in the gutter and lines under words.

use std::rc::Rc;

use vireo_ui::gpui::{
    App, Bounds, Context, Hsla, Pixels, Point, ShapedLine, SharedString, TransformationMatrix,
    Window, fill, point, px, size,
};
use vireo_ui::zoom::zoomed;
use vireo_ui::{ActiveVireoTheme as _, color};

use super::strip::{self, ICON};
use super::{Grid, UNDERLINE_INSET, count_f32, paint_line, shape_text};
use crate::adornments::{Adornment, AdornmentKind, AdornmentTone};
use crate::lines::{ShapedRow, TextStyle};
use crate::rows::Visible;
use crate::view::EditorView;

/// Space between the end of a line and the text after it, in digit widths.
const GAP_COLUMNS: f32 = 2.0;
/// Space kept free at the view edge.
const EDGE: f32 = 12.0;
/// Narrowest room, in digit widths, in which text after a line is still written.
const MIN_COLUMNS: f32 = 6.0;
/// How much of its color a tint behind a line keeps.
const BAND_OPACITY: f32 = 0.09;
/// How much of its color the text after a line keeps.
const TEXT_OPACITY: f32 = 0.8;
const ELLIPSIS: &str = "\u{2026}";

/// What the adornments add to a frame.
#[derive(Default)]
pub(super) struct AdornmentMarks {
    bands: Vec<(Bounds<Pixels>, Hsla)>,
    icons: Vec<(Bounds<Pixels>, SharedString, Hsla)>,
    texts: Vec<(Point<Pixels>, ShapedLine)>,
    /// Origin, width and color of each underline, drawn with the diagnostics'.
    pub underlines: Vec<(Point<Pixels>, Pixels, Hsla)>,
}

impl AdornmentMarks {
    pub(super) fn paint_bands(&self, window: &mut Window) {
        for (bounds, color) in &self.bands {
            window.paint_quad(fill(*bounds, *color));
        }
    }

    pub(super) fn paint_icons(&self, window: &mut Window, cx: &App) {
        for (bounds, path, color) in &self.icons {
            if let Err(error) = window.paint_svg(
                *bounds,
                path.clone(),
                None,
                TransformationMatrix::unit(),
                *color,
                cx,
            ) {
                tracing::warn!(%error, "failed to paint an adornment icon");
            }
        }
    }

    pub(super) fn paint_texts(&self, line_height: Pixels, window: &mut Window, cx: &mut App) {
        for (origin, line) in &self.texts {
            paint_line(line, *origin, line_height, window, cx);
        }
    }
}

fn tone_color(tone: AdornmentTone, cx: &Context<EditorView>) -> Hsla {
    let colors = &cx.vireo_theme().colors;
    color(match tone {
        AdornmentTone::Accent => colors.accent,
        AdornmentTone::Info => colors.info,
        AdornmentTone::Success => colors.success,
        AdornmentTone::Warning => colors.warning,
        AdornmentTone::Error => colors.error,
        AdornmentTone::Muted => colors.text_muted,
    })
    .into()
}

impl EditorView {
    /// Lays out the marks of the lines in view. `taken` tells which lines
    /// already write something after their text, which keeps theirs to itself.
    pub(super) fn adornment_marks(
        &self,
        rows: &Visible,
        shaped: &[Rc<ShapedRow>],
        grid: &Grid,
        style: &TextStyle,
        (window, cx): (&Window, &Context<Self>),
        taken: impl Fn(usize) -> bool,
    ) -> AdornmentMarks {
        let mut out = AdornmentMarks::default();
        if !self.has_adornments() {
            return out;
        }
        let text_left = grid.bounds.left() + px(grid.gutter);
        let right = grid.bounds.right();
        let bookmarked: Vec<usize> = self
            .current_bookmarks()
            .iter()
            .map(|mark| mark.line)
            .collect();
        for mark in self.visible_adornments(rows) {
            let color = tone_color(mark.tone, cx);
            let Some(shaped_row) = rows.index_of(mark.line).and_then(|at| shaped.get(at)) else {
                continue;
            };
            match &mark.kind {
                AdornmentKind::Band => {
                    let band = grid.band(mark.line);
                    out.bands.push((
                        Bounds::from_corners(point(text_left, band.top()), band.bottom_right()),
                        color.opacity(BAND_OPACITY),
                    ));
                }
                AdornmentKind::Icon(path) => {
                    if bookmarked.contains(&mark.line) {
                        continue;
                    }
                    let (slot, _) = strip::cell(grid, grid.row_top(mark.line));
                    out.icons.push((
                        Bounds::centered_at(slot.center(), size(zoomed(ICON), zoomed(ICON))),
                        path.clone(),
                        color,
                    ));
                }
                AdornmentKind::After(text) => {
                    if taken(mark.line) {
                        continue;
                    }
                    let Some(last) = shaped_row.pieces().len().checked_sub(1) else {
                        continue;
                    };
                    let x = grid.origin_x
                        + shaped_row.end_x(last)
                        + px(GAP_COLUMNS * style.digit_width);
                    let top = grid.row_top(mark.line) + px(count_f32(last) * grid.line_height);
                    let room = right - x - px(EDGE);
                    if room < px(MIN_COLUMNS * style.digit_width) {
                        continue;
                    }
                    let line = fitted(text, room, color.opacity(TEXT_OPACITY), style, window);
                    out.texts.push((point(x, top), line));
                }
                AdornmentKind::Underline { end_column } => {
                    self.underline_boxes(&mark, *end_column, shaped_row, grid, style)
                        .for_each(|(origin, width)| out.underlines.push((origin, width, color)));
                }
            }
        }
        out
    }

    /// Where the underline of `mark` goes, as origin and width.
    fn underline_boxes<'a>(
        &self,
        mark: &Adornment,
        end_column: usize,
        shaped_row: &'a ShapedRow,
        grid: &'a Grid,
        style: &TextStyle,
    ) -> impl Iterator<Item = (Point<Pixels>, Pixels)> + 'a {
        let buffer = self.editor.buffer();
        let rope = buffer.rope();
        let length = buffer.line_len(mark.line);
        let line = rope.line(mark.line);
        let byte = |column: usize| line.char_to_byte(column.min(line.len_chars())).min(length);
        let (start, end) = (byte(mark.column), byte(end_column));
        let end = if end > start {
            end
        } else {
            (start + 1).min(length)
        };
        let min_width = style.digit_width;
        grid.span_boxes(mark.line, shaped_row, start..end)
            .map(move |bounds| {
                let width = bounds.size.width.max(px(min_width));
                (
                    point(bounds.left(), bounds.bottom() - px(UNDERLINE_INSET)),
                    width,
                )
            })
    }
}

/// `text` shaped to fit `room`, cut short with an ellipsis when it does not.
fn fitted(text: &str, room: Pixels, color: Hsla, style: &TextStyle, window: &Window) -> ShapedLine {
    let full = shape_text(text.to_owned(), color, style, window);
    if full.width() <= room {
        return full;
    }
    let tail = shape_text(ELLIPSIS.to_owned(), color, style, window).width();
    let cut = full.closest_index_for_x((room - tail).max(px(0.0)));
    let head = text.get(..cut).unwrap_or_default().trim_end();
    shape_text(format!("{head}{ELLIPSIS}"), color, style, window)
}
