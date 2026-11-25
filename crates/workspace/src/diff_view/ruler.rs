//! The overview ruler of a comparison: a slim strip beside the scrollbar with a mark for each
//! change at the height it has in the whole list, so that changes far off screen can be seen
//! and clicked on.

use std::rc::Rc;

use vireo_git::{DiffRow, RowKind};
use vireo_ui::gpui::{
    App, Bounds, CursorStyle, DispatchPhase, HitboxBehavior, Hsla, IntoElement, MouseButton,
    MouseDownEvent, Pixels, Styled as _, canvas, fill, point, px, size,
};
use vireo_ui::zoom::zoomed;

use super::Display;

/// How far the strip is from the right edge, which the scrollbar takes.
const INSET: f32 = 12.0;
/// How wide the marks are.
const WIDTH: f32 = 6.0;
/// The least a mark is tall, so that a change of one line among thousands shows.
const MIN_HEIGHT: f32 = 3.0;

/// What a stretch of changed rows is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Added,
    Removed,
    /// Lines of both kinds, or lines that were replaced.
    Changed,
}

/// A run of changed rows of the list: where it starts, how many rows it has, and what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span {
    pub start: usize,
    pub len: usize,
    pub mark: Mark,
}

/// The runs of changed rows among the rows of the list.
pub(super) fn spans(rows: &[DiffRow], display: &[Display]) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    let mut open = false;
    for (at, shown) in display.iter().enumerate() {
        let kind = match shown {
            Display::Row(row) => rows[*row].kind,
            Display::Fold(_) => RowKind::Same,
        };
        let mark = match kind {
            RowKind::Same => {
                open = false;
                continue;
            }
            RowKind::Added => Mark::Added,
            RowKind::Removed => Mark::Removed,
            RowKind::Changed => Mark::Changed,
        };
        match spans.last_mut() {
            Some(span) if open => {
                span.len += 1;
                if span.mark != mark {
                    span.mark = Mark::Changed;
                }
            }
            _ => {
                spans.push(Span {
                    start: at,
                    len: 1,
                    mark,
                });
                open = true;
            }
        }
    }
    spans
}

/// The row of a list of `total` rows that a click `fraction` of the way down the ruler is on.
pub(super) fn row_at(fraction: f32, total: usize) -> usize {
    let last = total.saturating_sub(1);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a row of a list of lines"
    )]
    let row = (fraction.clamp(0.0, 1.0) * total as f32) as usize;
    row.min(last)
}

/// The colors of the marks.
#[derive(Clone, Copy)]
pub(super) struct Colors {
    pub added: Hsla,
    pub removed: Hsla,
    pub changed: Hsla,
}

/// How tall the part of a ruler `height` high is that the `total` rows of `row_height` fill: all
/// of it for a list that scrolls, and less for one that is shorter than the view, so that a mark
/// lies beside the rows it stands for.
fn extent(total: usize, row_height: f32, height: f32) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "a count of rows")]
    let rows = total as f32;
    (rows * row_height).clamp(0.0, height)
}

/// The ruler over the list of `total` rows of `row_height` pixels, which runs `jump` with the row
/// clicked on.
pub(super) fn overlay(
    spans: Vec<Span>,
    total: usize,
    row_height: f32,
    colors: Colors,
    jump: impl Fn(usize, &mut App) + 'static,
) -> impl IntoElement {
    let jump = Rc::new(jump);
    canvas(
        |bounds, window, _| {
            let strip = strip(bounds);
            (strip, window.insert_hitbox(strip, HitboxBehavior::Normal))
        },
        move |_, (strip, hitbox), window, _| {
            #[expect(clippy::cast_precision_loss, reason = "a count of rows")]
            let rows = total.max(1) as f32;
            let reach = px(extent(total, row_height, strip.size.height.as_f32()));
            for span in &spans {
                let color = match span.mark {
                    Mark::Added => colors.added,
                    Mark::Removed => colors.removed,
                    Mark::Changed => colors.changed,
                };
                #[expect(clippy::cast_precision_loss, reason = "a count of rows")]
                let (top, height) = (span.start as f32 / rows, span.len as f32 / rows);
                let at = strip.origin.y + reach * top;
                let tall = (reach * height).max(px(MIN_HEIGHT));
                let bounds = Bounds::new(point(strip.origin.x, at), size(strip.size.width, tall));
                window.paint_quad(fill(bounds, color).corner_radii(zoomed(1.5)));
            }
            window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
            let jump = Rc::clone(&jump);
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble
                    || event.button != MouseButton::Left
                    || !hitbox.is_hovered(window)
                {
                    return;
                }
                let fraction =
                    ((event.position.y - strip.origin.y) / reach.max(px(1.0))).clamp(0.0, 1.0);
                jump(row_at(fraction, total), cx);
                cx.stop_propagation();
            });
        },
    )
    .absolute()
    .inset_0()
}

/// The part of `bounds` the ruler takes: a column near the right edge.
fn strip(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(bounds.right() - px(INSET + WIDTH), bounds.top()),
        size(px(WIDTH), bounds.size.height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(kinds: &str) -> Vec<DiffRow> {
        kinds
            .chars()
            .map(|kind| DiffRow {
                kind: match kind {
                    '+' => RowKind::Added,
                    '-' => RowKind::Removed,
                    '~' => RowKind::Changed,
                    _ => RowKind::Same,
                },
                base: Some(0),
                current: Some(0),
            })
            .collect()
    }

    fn all(count: usize) -> Vec<Display> {
        (0..count).map(Display::Row).collect()
    }

    #[test]
    fn changes_next_to_each_other_are_one_mark() {
        let spans = spans(&rows("==++==-=~~"), &all(10));
        assert_eq!(
            spans,
            [
                Span {
                    start: 2,
                    len: 2,
                    mark: Mark::Added
                },
                Span {
                    start: 6,
                    len: 1,
                    mark: Mark::Removed
                },
                Span {
                    start: 8,
                    len: 2,
                    mark: Mark::Changed
                },
            ]
        );
    }

    #[test]
    fn lines_of_both_kinds_make_a_changed_mark() {
        let spans = spans(&rows("+-+"), &all(3));
        assert_eq!(
            spans,
            [Span {
                start: 0,
                len: 3,
                mark: Mark::Changed
            }]
        );
    }

    #[test]
    fn a_fold_ends_a_run() {
        let display = [Display::Row(0), Display::Fold(1..5), Display::Row(5)];
        let spans = spans(&rows("+====+"), &display);
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[1].start, 2);
    }

    #[test]
    fn a_short_list_fills_only_the_top_of_the_ruler() {
        assert!((extent(10, 20.0, 700.0) - 200.0).abs() < f32::EPSILON);
        assert!((extent(100, 20.0, 700.0) - 700.0).abs() < f32::EPSILON);
        assert!(extent(0, 20.0, 700.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_click_lands_on_a_row_within_the_list() {
        assert_eq!(row_at(0.0, 100), 0);
        assert_eq!(row_at(0.5, 100), 50);
        assert_eq!(row_at(1.0, 100), 99);
        assert_eq!(row_at(2.0, 100), 99);
        assert_eq!(row_at(0.5, 0), 0);
    }
}
