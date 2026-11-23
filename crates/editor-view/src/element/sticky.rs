//! Sticky scroll in the frame: the headers of the scopes around the top
//! line, pinned over the text.

use std::rc::Rc;

use vireo_editor_core::Point as BufferPoint;
use vireo_ui::gpui::{
    App, Bounds, ContentMask, Context, CursorStyle, DispatchPhase, Focusable as _, Hitbox,
    HitboxBehavior, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ShapedLine,
    Window, fill, linear_color_stop, linear_gradient, point, px, size,
};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::marks::{PILL_TEXT, paint_pill, pill_after, pill_background};
use super::{
    EditorElement, Grid, HINT_INSET, HINT_OPACITY, HINT_PAD, HINT_RADIUS, Numbers, number_line,
    paint_line, shape_text,
};
use crate::geometry::{GUTTER_PADDING_RIGHT, count_f32, floor_index};
use crate::lines::{ShapedRow, TextStyle};
use crate::sticky::{Stack, pins_by_kind};
use crate::view::{BAR_THICKNESS, EditorView};

/// Height of the shade that the band casts on the text.
const SHADE_HEIGHT: f32 = 4.0;
const SHADE_OPACITY: f32 = 0.2;
const BORDER_HEIGHT: f32 = 1.0;

/// What the view keeps of sticky scroll between frames.
#[derive(Default)]
pub(crate) struct StickyUi {
    /// The headers pinned in the last frame, outermost first.
    pub lines: Vec<usize>,
    /// The slot under the pointer.
    pub hovered: Option<usize>,
}

/// What the headers of a frame share with the rest of it.
#[derive(Clone, Copy)]
struct Around<'a> {
    grid: &'a Grid,
    style: &'a TextStyle,
    numbers: &'a Numbers,
    /// The pill text of folded headers, if any is folded.
    glyph: Option<&'a ShapedLine>,
}

/// One header pinned over the text.
struct Pinned {
    /// Top of its slot, moved up while the end of its scope pushes it.
    top: Pixels,
    row: Rc<ShapedRow>,
    number: Option<ShapedLine>,
    /// Box and text origin of the pill of a header that is folded.
    pill: Option<(Bounds<Pixels>, Point<Pixels>)>,
    /// Backgrounds of the inlay hints on its first row.
    hints: Vec<Bounds<Pixels>>,
}

struct Palette {
    background: Hsla,
    border: Hsla,
    hover: Hsla,
    shade: Hsla,
    hint: Hsla,
    pill: Hsla,
}

/// The pinned headers of a frame, before they get a hitbox.
pub(super) struct Headers {
    /// Where the band shows, its height less the push.
    bounds: Bounds<Pixels>,
    /// The frame, which the shade is kept in.
    area: Bounds<Pixels>,
    line_height: Pixels,
    text_left: Pixels,
    origin_x: Pixels,
    /// Right edge of the line numbers.
    number_right: Pixels,
    lines: Vec<Pinned>,
    hovered: Option<usize>,
    pill_glyph: Option<ShapedLine>,
    palette: Palette,
}

/// The pinned headers with the hitbox that keeps the mouse off the text
/// under them.
pub(super) struct Sticky {
    headers: Headers,
    pub hitbox: Hitbox,
}

impl Headers {
    /// Inserts the hitbox. It must come after those of the text, which it
    /// covers, and it lets the wheel through to them.
    pub(super) fn into_sticky(self, window: &mut Window) -> Sticky {
        // The scrollbar track beside the band stays reachable.
        let mut area = self.bounds;
        area.size.width = (area.size.width - px(BAR_THICKNESS)).max(px(0.0));
        let hitbox = window.insert_hitbox(area, HitboxBehavior::BlockMouseExceptScroll);
        Sticky {
            headers: self,
            hitbox,
        }
    }
}

/// Where the slots of the pinned headers are, for hit testing.
#[derive(Clone, Copy)]
struct Slots {
    top: Pixels,
    line_height: Pixels,
    count: usize,
}

impl Slots {
    /// The slot at vertical position `y`, counted from 0.
    fn at(self, y: Pixels) -> usize {
        floor_index((y - self.top) / self.line_height).min(self.count.saturating_sub(1))
    }
}

impl EditorElement {
    /// Makes clicks on the pinned headers go to their lines and tracks which
    /// one the pointer is over.
    pub(super) fn register_sticky_handlers(&self, sticky: &Sticky, window: &mut Window) {
        let headers = &sticky.headers;
        let slots = Slots {
            top: headers.bounds.top(),
            line_height: headers.line_height,
            count: headers.lines.len(),
        };
        let (view, hitbox) = (self.view.clone(), sticky.hitbox.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Left
                && hitbox.is_hovered(window)
            {
                let slot = slots.at(event.position.y);
                view.update(cx, |view, cx| view.go_to_pinned(slot, window, cx));
            }
        });
        let (view, hitbox) = (self.view.clone(), sticky.hitbox.clone());
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let slot = hitbox
                    .is_hovered(window)
                    .then(|| slots.at(event.position.y));
                view.update(cx, |view, cx| view.hover_pinned(slot, cx));
            }
        });
    }
}

impl Sticky {
    pub(super) fn paint(&self, window: &mut Window, cx: &mut App) {
        let headers = &self.headers;
        window.set_cursor_style(CursorStyle::PointingHand, &self.hitbox);
        window.with_content_mask(
            Some(ContentMask {
                bounds: headers.bounds,
            }),
            |window| {
                // Later headers go first: one pushed up slides under the
                // header before it.
                for (slot, pinned) in headers.lines.iter().enumerate().rev() {
                    headers.paint_header(slot, pinned, window, cx);
                }
            },
        );
        let bounds = headers.bounds;
        window.paint_quad(fill(
            Bounds::new(
                point(bounds.left(), bounds.bottom() - px(BORDER_HEIGHT)),
                size(bounds.size.width, px(BORDER_HEIGHT)),
            ),
            headers.palette.border,
        ));
        window.with_content_mask(
            Some(ContentMask {
                bounds: headers.area,
            }),
            |window| {
                let shade = Bounds::new(
                    bounds.bottom_left(),
                    size(bounds.size.width, px(SHADE_HEIGHT)),
                );
                let from = headers.palette.shade;
                window.paint_quad(fill(
                    shade,
                    linear_gradient(
                        180.0,
                        linear_color_stop(from, 0.0),
                        linear_color_stop(from.opacity(0.0), 1.0),
                    ),
                ));
            },
        );
    }
}

impl Headers {
    fn paint_header(&self, slot: usize, pinned: &Pinned, window: &mut Window, cx: &mut App) {
        let palette = &self.palette;
        let band = Bounds::new(
            point(self.bounds.left(), pinned.top),
            size(self.bounds.size.width, self.line_height),
        );
        window.paint_quad(fill(band, palette.background));
        if self.hovered == Some(slot) {
            window.paint_quad(fill(band, palette.hover));
        }
        if let Some(number) = &pinned.number {
            let origin = point(self.number_right - number.width(), pinned.top);
            paint_line(number, origin, self.line_height, window, cx);
        }
        let text = Bounds::from_corners(
            point(self.text_left, self.bounds.top()),
            self.bounds.bottom_right(),
        );
        window.with_content_mask(Some(ContentMask { bounds: text }), |window| {
            for hint in &pinned.hints {
                window.paint_quad(fill(*hint, palette.hint).corner_radii(px(HINT_RADIUS)));
            }
            if let Some(piece) = pinned.row.pieces().first() {
                let origin = point(self.origin_x, pinned.top);
                paint_line(&piece.line, origin, self.line_height, window, cx);
            }
            if let (Some(pill), Some(glyph)) = (pinned.pill, &self.pill_glyph) {
                paint_pill(pill, glyph, palette.pill, self.line_height, window, cx);
            }
        });
    }
}

impl EditorView {
    /// The headers to pin over the text in the frame `grid` lays out.
    pub(super) fn pin_headers(
        &mut self,
        grid: &Grid,
        style: &TextStyle,
        numbers: &Numbers,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Headers> {
        // Never more than half the view, so that text stays to be seen.
        let room = floor_index(grid.bounds.size.height.as_f32() / grid.line_height) / 2;
        let limit = self.appearance.sticky_max_lines.min(room);
        let enabled = self.appearance.sticky_scroll && limit > 0 && !grid.lines.is_empty();
        let stack = if enabled {
            self.pinned_stack(grid.scroll_top / grid.line_height, limit)
        } else {
            Stack::default()
        };
        self.sticky.lines.clone_from(&stack.lines);
        if stack.lines.is_empty() {
            self.sticky.hovered = None;
            return None;
        }
        self.sticky.hovered = self.sticky.hovered.filter(|slot| *slot < stack.lines.len());

        let colors = &cx.vireo_theme().colors;
        let muted = Hsla::from(color(colors.text_muted));
        let palette = Palette {
            background: Hsla::from(color(colors.editor_background)),
            border: Hsla::from(color(colors.border)),
            hover: Hsla::from(color(colors.hover)),
            shade: Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.0,
                a: SHADE_OPACITY,
            },
            hint: muted.opacity(HINT_OPACITY),
            pill: pill_background(muted),
        };
        let pill_glyph = stack
            .lines
            .iter()
            .any(|line| self.folds.folded_at(*line).is_some())
            .then(|| shape_text(PILL_TEXT.to_owned(), muted, style, window));

        let around = Around {
            grid,
            style,
            numbers,
            glyph: pill_glyph.as_ref(),
        };
        let last = stack.lines.len() - 1;
        let mut lines = Vec::with_capacity(stack.lines.len());
        for (slot, &line) in stack.lines.iter().enumerate() {
            let lift = if slot == last { stack.lift } else { 0.0 };
            let top = grid.bounds.top() + px((count_f32(slot) - lift) * grid.line_height);
            let row = self.shaped_row(line, window)?;
            self.max_line_width = self.max_line_width.max(row.width().as_f32());
            lines.push(self.pinned_line(line, top, row, &around, window));
        }
        let height = px(stack.height() * grid.line_height);
        Some(Headers {
            bounds: Bounds::new(grid.bounds.origin, size(grid.bounds.size.width, height)),
            area: grid.bounds,
            line_height: px(grid.line_height),
            text_left: grid.bounds.left() + px(grid.gutter),
            origin_x: grid.origin_x,
            number_right: grid.bounds.left() + px(numbers.gutter - GUTTER_PADDING_RIGHT),
            lines,
            hovered: self.sticky.hovered,
            pill_glyph,
            palette,
        })
    }

    /// The headers of the scopes around the row `scroll` rows down, which
    /// can pin: at most `limit`. Markdown pins its headings only.
    fn pinned_stack(&self, scroll: f32, limit: usize) -> Stack {
        let buffer = self.editor().buffer();
        let markdown = self
            .syntax
            .language()
            .is_some_and(|language| language.name() == "Markdown");
        let first_char = |line: usize| buffer.line(line).chars().find(|ch| !ch.is_whitespace());
        let scopes = self.folds.scopes();
        let mut stack = scopes.stack(&self.rows, scroll, limit, |range| {
            pins_by_kind(range) && (!markdown || first_char(range.start) == Some('#'))
        });
        // A body opened by `) {` after a signature on several lines is shown
        // by the line that names it, as the line itself says nothing.
        for line in &mut stack.lines {
            if matches!(first_char(*line), Some(')' | ']'))
                && let Some(start) = scopes.opened_before(*line)
            {
                *line = start;
            }
        }
        stack
    }

    /// Everything one pinned header draws, with its slot at `top`.
    fn pinned_line(
        &self,
        line: usize,
        top: Pixels,
        row: Rc<ShapedRow>,
        around: &Around,
        window: &Window,
    ) -> Pinned {
        let Around {
            grid,
            style,
            numbers,
            glyph,
        } = *around;
        let number = numbers.mode.shown().then(|| {
            let active = self.has_cursor_on(line);
            number_line(numbers, line, active, style, window)
        });
        let hints = row
            .pills()
            .iter()
            .filter(|pill| pill.row == 0)
            .map(|pill| {
                let (from, to) = (pill.from, pill.to);
                Bounds::new(
                    point(grid.origin_x + from - px(HINT_PAD), top + px(HINT_INSET)),
                    size(
                        to - from + px(2.0 * HINT_PAD),
                        px(grid.line_height - 2.0 * HINT_INSET),
                    ),
                )
            })
            .collect();
        let pill = glyph
            .filter(|_| self.folds.folded_at(line).is_some())
            .map(|glyph| pill_after(&row, 0, point(grid.origin_x, top), grid.line_height, glyph));
        Pinned {
            top,
            row,
            number,
            pill,
            hints,
        }
    }

    /// Whether a cursor is on `line`.
    fn has_cursor_on(&self, line: usize) -> bool {
        let buffer = self.editor().buffer();
        let first = buffer.rope().line_to_byte(line);
        let last = buffer.point_to_offset(BufferPoint {
            row: line,
            column: usize::MAX,
        });
        let all = self.editor().selections().iter().as_slice();
        let from = all.partition_point(|selection| selection.range().end < first);
        all[from..]
            .iter()
            .take_while(|selection| selection.range().start <= last)
            .any(|selection| (first..=last).contains(&selection.head))
    }

    /// Scrolls so that the header in `slot` shows right under the headers
    /// before it, where it would stay if scrolled that way, and moves the
    /// cursor to its line.
    pub(crate) fn go_to_pinned(
        &mut self,
        slot: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(&line), Some(layout)) = (self.sticky.lines.get(slot), self.layout) else {
            return;
        };
        window.focus(&self.focus_handle(cx), cx);
        self.dismiss_popups(cx);
        let offset = self.editor().buffer().rope().line_to_byte(line);
        self.apply(window, cx, |editor| editor.set_cursor(offset, false));
        // The scroll below places the line; the margin around cursors would
        // move it again.
        self.reveal_pending = false;
        let row = count_f32(self.rows.start_of(line)) - count_f32(slot);
        if self.set_scroll(row.max(0.0) * layout.line_height, self.scroll_left) {
            cx.notify();
        }
    }

    /// Remembers which pinned header the pointer is over, if any.
    pub(crate) fn hover_pinned(&mut self, slot: Option<usize>, cx: &mut Context<Self>) {
        if slot != self.sticky.hovered {
            self.sticky.hovered = slot;
            if slot.is_some() {
                self.clear_hover();
            }
            cx.notify();
        }
    }
}
