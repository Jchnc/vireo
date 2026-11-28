//! Dropping text on a place of the document: files dragged out of the file
//! tree over the text show a caret where they would land, with a hint that
//! says what the drop does, and write their paths there when dropped.

use vireo_editor_core::Point as BufferPoint;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Hsla, IntoElement, ParentElement as _, Pixels, Point, SharedString,
    Styled as _, Window, anchored, div, point, px,
};
use vireo_ui::overlay::overlay;
use vireo_ui::surface::{Surface, popover};
use vireo_ui::zoom::zoomed;
use vireo_ui::{ActiveVireoTheme as _, color};

use crate::view::EditorView;

/// How wide the caret is.
const WIDTH: f32 = 2.0;
/// The space between the caret and its hint.
const GAP: f32 = 4.0;
/// A hint is no wider than this, for placing it clear of the right edge.
const HINT_WIDTH: f32 = 96.0;

/// Where a drop would land, as shown while it is over the text.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct DropCaret {
    offset: usize,
    hint: SharedString,
}

/// How many lines above the line of a drop and below it are read, to tell whether it lands in a
/// list that goes over several lines.
pub const DROP_REACH: usize = 60;

/// A place of the text that something is dropped on, and what is around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropPoint {
    /// Where in the text, in bytes.
    pub offset: usize,
    /// The text of the line before the place.
    pub before: String,
    /// The text of the line after the place.
    pub after: String,
    /// The lines above the line of the place, up to [`DROP_REACH`] of them, each with its line
    /// break.
    pub above: String,
    /// The lines below the line of the place, up to [`DROP_REACH`] of them, each with its line
    /// break but the last of the text.
    pub below: String,
}

impl EditorView {
    /// The offset of the text under `position`, a point in the window; `None`
    /// when the point is not over the text, but over the gutter, the
    /// minimap or the scrollbars, or when nothing has been laid out yet.
    fn text_offset_at(&mut self, position: Point<Pixels>, window: &Window) -> Option<usize> {
        let layout = self.layout?;
        let in_minimap = layout
            .minimap
            .is_some_and(|minimap| minimap.contains(&position));
        let over_text = layout.bounds.contains(&position)
            && !in_minimap
            && self.text_x(position, layout) >= 0.0;
        if !over_text || self.bar_at(position).is_some() {
            return None;
        }
        self.offset_for_position(position, window)
    }

    /// The place under `position`, with the line around it, or `None` when
    /// the point is not over the text.
    pub fn drop_point(&mut self, position: Point<Pixels>, window: &Window) -> Option<DropPoint> {
        let offset = self.text_offset_at(position, window)?;
        let buffer = self.editor.buffer();
        let row = buffer.offset_to_point(offset).row;
        let start = buffer.point_to_offset(BufferPoint { row, column: 0 });
        let end = start + buffer.line_len(row);
        let first = row.saturating_sub(DROP_REACH);
        let above = buffer.point_to_offset(BufferPoint {
            row: first,
            column: 0,
        });
        let last = (row + DROP_REACH + 1).min(buffer.line_count());
        // The text after the line break that ends the line, up to the end of the last line read.
        let below_start = (end + 1).min(buffer.len());
        let below_end = if last >= buffer.line_count() {
            buffer.len()
        } else {
            buffer.point_to_offset(BufferPoint {
                row: last,
                column: 0,
            })
        };
        Some(DropPoint {
            offset,
            before: buffer.slice(start..offset).to_string(),
            after: buffer.slice(offset..end).to_string(),
            above: buffer.slice(above..start).to_string(),
            below: buffer
                .slice(below_start..below_end.max(below_start))
                .to_string(),
        })
    }

    /// Shows a caret in the text where `position` is, with `hint` beside it,
    /// for as long as a drag is over. Returns whether the point is over the
    /// text; when it is not, no caret shows.
    pub fn show_drop_caret(
        &mut self,
        position: Point<Pixels>,
        hint: SharedString,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(offset) = self.text_offset_at(position, window) else {
            self.hide_drop_caret(cx);
            return false;
        };
        let caret = DropCaret { offset, hint };
        if self.drop_caret.as_ref() != Some(&caret) {
            self.drop_caret = Some(caret);
            cx.notify();
        }
        true
    }

    /// Takes the drop caret away.
    pub fn hide_drop_caret(&mut self, cx: &mut Context<Self>) {
        if self.drop_caret.take().is_some() {
            cx.notify();
        }
    }

    /// Writes `text` at `offset`, as an undo step of its own, and leaves the
    /// cursor after it. `comma_back` is how many bytes before `offset` a comma
    /// goes as well, for the entry of a list that lacks it. Returns whether it
    /// was written.
    pub fn insert_dropped(
        &mut self,
        offset: usize,
        text: &str,
        comma_back: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.hide_drop_caret(cx);
        window.focus(&self.focus_handle, cx);
        let comma = comma_back.and_then(|back| Some((offset.checked_sub(back)?, ",")));
        self.apply(window, cx, |editor| {
            editor.insert_at_mending(offset, text, comma)
        })
    }

    /// The caret and its hint, over the text.
    pub(crate) fn render_drop_caret(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let caret = self.drop_caret.clone()?;
        if !cx.has_active_drag() {
            self.drop_caret = None;
            return None;
        }
        let layout = self.layout?;
        let top_left = self.position_of(caret.offset, window)?;
        let line_height = layout.line_height;
        let bounds = layout.bounds;
        // The hint goes below the caret, above it at the bottom of the
        // editor, and ends at the edge instead of crossing it.
        let below = top_left.y + px(line_height * 2.5) < bounds.bottom();
        let inside = top_left.x + zoomed(HINT_WIDTH) < bounds.right();
        let away = px(line_height + GAP);
        let theme = cx.theme().clone();
        let ink: Hsla = color(cx.vireo_theme().colors.cursor).into();
        let hint = popover(div().absolute(), &theme, Surface::Small)
            .map(|hint| {
                if below {
                    hint.top(away)
                } else {
                    hint.bottom(away)
                }
            })
            .map(|hint| {
                if inside {
                    hint.left(px(-6.0))
                } else {
                    hint.right(px(0.0))
                }
            })
            .px(zoomed(8.0))
            .py(zoomed(2.0))
            .text_size(zoomed(11.5))
            .whitespace_nowrap()
            .child(caret.hint);
        let bar = div()
            .relative()
            .w(zoomed(WIDTH))
            .h(px(line_height))
            .rounded(px(1.0))
            .bg(ink)
            .child(hint);
        Some(
            overlay(
                anchored()
                    .position(point(top_left.x - zoomed(WIDTH) / 2.0, top_left.y))
                    .snap_to_window(),
                bar,
            )
            .into_any_element(),
        )
    }
}
