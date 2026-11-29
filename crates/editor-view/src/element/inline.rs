//! Diagnostics written after the end of their line, and the tint behind it.

use std::rc::Rc;

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::{
    App, Bounds, Context, Hsla, Pixels, Point, ShapedLine, SharedString, TransformationMatrix,
    Window, fill, point, px, size,
};

use super::lightbulb::BulbMark;
use super::{Grid, paint_line, shape_text};
use crate::features::{Severity, severity_color};
use crate::inline::Summary;
use crate::lines::{ShapedRow, TextStyle};
use crate::rows::Visible;
use crate::view::EditorView;

/// Space between the end of the line and the message, in digit widths.
const GAP_COLUMNS: f32 = 3.0;
/// Side of the severity icon, and the space between it and the text.
const ICON: f32 = 12.0;
const ICON_GAP: f32 = 5.0;
/// Space kept free at the view edge.
const EDGE: f32 = 12.0;
/// Narrowest room, in digit widths, in which a message is still written.
const MIN_COLUMNS: f32 = 8.0;
/// How much of the severity color the text and the icon keep.
const TEXT_OPACITY: f32 = 0.72;
const ICON_OPACITY: f32 = 0.9;
/// How much of the severity color tints the line.
const BAND_OPACITY: f32 = 0.07;
const ELLIPSIS: &str = "\u{2026}";

/// One written message.
struct Message {
    icon: (Bounds<Pixels>, SharedString, Hsla),
    origin: Point<Pixels>,
    line: ShapedLine,
}

/// The diagnostics written after lines in a frame.
#[derive(Default)]
pub(super) struct Inline {
    messages: Vec<Message>,
    /// Tints behind the lines that have a message.
    bands: Vec<(Bounds<Pixels>, Hsla)>,
    /// The lines that have one, ascending.
    rows: Vec<usize>,
    /// Where each message can be pointed at, with its diagnostic's range.
    pub hits: Vec<(Bounds<Pixels>, std::ops::Range<usize>)>,
}

impl Inline {
    /// Whether `row` writes a message.
    pub(super) fn has(&self, row: usize) -> bool {
        self.rows.binary_search(&row).is_ok()
    }

    pub(super) fn paint_bands(&self, window: &mut Window) {
        for (bounds, color) in &self.bands {
            window.paint_quad(fill(*bounds, *color));
        }
    }

    pub(super) fn paint(&self, line_height: Pixels, window: &mut Window, cx: &mut App) {
        for message in &self.messages {
            let (bounds, path, color) = &message.icon;
            if let Err(error) = window.paint_svg(
                *bounds,
                path.clone(),
                None,
                TransformationMatrix::unit(),
                *color,
                cx,
            ) {
                tracing::warn!(%error, "failed to paint a diagnostic icon");
            }
            paint_line(&message.line, message.origin, line_height, window, cx);
        }
    }
}

/// The icon that stands for `severity`.
fn icon_of(severity: Severity) -> IconName {
    match severity {
        Severity::Error => IconName::CircleX,
        Severity::Warning => IconName::TriangleAlert,
        Severity::Information | Severity::Hint => IconName::Info,
    }
}

/// `text` shaped to fit `room` by cutting it short with an ellipsis, the
/// count of other diagnostics kept.
fn fitted(
    summary: &Summary,
    room: Pixels,
    color: Hsla,
    style: &TextStyle,
    window: &Window,
) -> ShapedLine {
    let full = shape_text(summary.text(), color, style, window);
    if full.width() <= room {
        return full;
    }
    let tail = match summary.more {
        0 => ELLIPSIS.to_owned(),
        more => format!("{ELLIPSIS} (+{more})"),
    };
    let tail_width = shape_text(tail.clone(), color, style, window).width();
    let whole = shape_text(summary.message.clone(), color, style, window);
    let cut = whole.closest_index_for_x((room - tail_width).max(px(0.0)));
    let head = summary.message.get(..cut).unwrap_or_default().trim_end();
    shape_text(format!("{head}{tail}"), color, style, window)
}

impl EditorView {
    /// Writes the diagnostics of the visible lines after them.
    pub(super) fn inline_messages(
        &mut self,
        rows: &Visible,
        shaped: &[Rc<ShapedRow>],
        grid: &Grid,
        (style, bulb): (&TextStyle, &BulbMark),
        (window, cx): (&Window, &Context<Self>),
    ) -> Inline {
        let mut out = Inline::default();
        let text_left = grid.bounds.left() + px(grid.gutter);
        let text = Bounds::from_corners(
            point(text_left, grid.bounds.top()),
            grid.bounds.bottom_right(),
        );
        let tint = self.appearance.diagnostic_line_highlight;
        for summary in self.line_summaries(rows) {
            let Some(shaped_row) = rows.index_of(summary.row).and_then(|at| shaped.get(at)) else {
                continue;
            };
            let Some(last) = shaped_row.pieces().len().checked_sub(1) else {
                continue;
            };
            let end = shaped_row.end_x(last);
            let x = bulb.past(
                summary.row,
                grid.origin_x + end + px(GAP_COLUMNS * style.digit_width),
                style,
            );
            let top = grid.row_top(summary.row) + px(super::count_f32(last) * grid.line_height);
            let room = text.right() - x - px(ICON + ICON_GAP + EDGE);
            if room < px(MIN_COLUMNS * style.digit_width) {
                continue;
            }
            let base = severity_color(summary.severity, cx);
            let line = fitted(&summary, room, base.opacity(TEXT_OPACITY), style, window);
            let icon = Bounds::new(
                point(x, top + px((grid.line_height - ICON) / 2.0)),
                size(px(ICON), px(ICON)),
            );
            let origin = point(x + px(ICON + ICON_GAP), top);
            let area = Bounds::new(
                point(x, top),
                size(px(ICON + ICON_GAP) + line.width(), px(grid.line_height)),
            );
            let visible = text.intersect(&area);
            if !visible.is_empty() {
                out.hits.push((visible, summary.range.clone()));
            }
            out.rows.push(summary.row);
            if tint {
                let band = grid.band(summary.row);
                out.bands.push((
                    Bounds::from_corners(point(text_left, band.top()), band.bottom_right()),
                    base.opacity(BAND_OPACITY),
                ));
            }
            out.messages.push(Message {
                icon: (
                    icon,
                    icon_of(summary.severity).path(),
                    base.opacity(ICON_OPACITY),
                ),
                origin,
                line,
            });
        }
        self.inline.hits.clone_from(&out.hits);
        out
    }
}
