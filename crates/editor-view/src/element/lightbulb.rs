//! The lightbulb of a frame: a small bulb in the strip of the gutter between the numbers and the
//! text, on the line of the cursor, where bookmarks and the bars of changed lines are too. The strip
//! has room for one mark, so on a bookmarked line the bulb goes to the left edge of the gutter, to
//! the slot of the breakpoints, which is free unless the line has a breakpoint or a run button;
//! the bookmark keeps the strip, and both are seen. Where the edge is not free either, the bulb
//! sits after the text of the line, and what is written there, the diagnostic or the blame, steps
//! past it, so that the bookmark, the mark of the edge and the bulb are all in view. A line too
//! long for that, as every line is in a narrow window, has the bulb at the end of the view, on a
//! patch of the color of the editor that covers the text under it: the line the cursor is on is
//! the one whose fix is offered, and the bulb is the one thing that is not left out.

use std::rc::Rc;

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::{
    AnyElement, App, Bounds, Context, Hsla, Pixels, TransformationMatrix, Window, fill, point, px,
    size,
};
use vireo_ui::tip::Tip;
use vireo_ui::zoom::zoomed;
use vireo_ui::{ActiveVireoTheme as _, color};

use super::strip::{self, ICON};
use super::{Grid, tip_over};
use crate::geometry::{count_f32, gutter_padding_left};
use crate::lightbulb::LightbulbKind;
use crate::lines::{ShapedRow, TextStyle};
use crate::rows::Visible;
use crate::view::EditorView;

/// How much of its color a bulb that only offers refactorings keeps.
const IDLE_OPACITY: f32 = 0.5;
/// How much of the accent color the bulb under the pointer gets behind it.
const HOVER_OPACITY: f32 = 0.16;
const HOVER_RADIUS: f32 = 4.0;
/// Space between the end of the text and a bulb written after it, in digit widths.
const INLINE_GAP_COLUMNS: f32 = 1.5;
/// Space a bulb written after the text leaves before what follows it, in digit widths.
const CLEARANCE_COLUMNS: f32 = 1.5;
/// Space kept free at the view edge by a bulb written after the text, or at the end of the view.
const EDGE: f32 = 8.0;
/// How far the patch behind a bulb at the end of the view reaches past the bulb, on every side.
const PATCH: f32 = 2.0;

/// Where the bulb of a line is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BulbPlace {
    /// In the strip, which the bookmark of the line, if it has one, leaves to it.
    Strip,
    /// At the left edge, in the slot of the breakpoints, which leaves the strip to the bookmark.
    Edge,
    /// After the text of the line, which leaves the strip to the bookmark and the edge to what
    /// has it.
    Inline,
    /// At the end of the view, over the text, for a line the text of which leaves no room after
    /// it: the strip and the edge are taken, and so is every place the bulb could go beside the
    /// text.
    Tail,
}

/// Where the bulb of a line goes, knowing whether the line is `bookmarked`, whether the slot at
/// the left edge is `edge_free`, and whether there is `room` after the text: it keeps to the strip
/// unless a bookmark is there, and then it moves to the edge when it can, after the text when it
/// cannot, and at the end of the view when there is no room there either, so that both are seen.
pub(super) fn bulb_place(bookmarked: bool, edge_free: bool, room: bool) -> BulbPlace {
    match (bookmarked, edge_free, room) {
        (false, _, _) => BulbPlace::Strip,
        (true, true, _) => BulbPlace::Edge,
        (true, false, true) => BulbPlace::Inline,
        (true, false, false) => BulbPlace::Tail,
    }
}

/// The bulb of a frame, when there is one.
#[derive(Default)]
pub(super) struct BulbMark {
    /// The line whose strip the bulb has, which the bookmark of that line leaves to it.
    pub strip_line: Option<usize>,
    /// The line whose slot at the left edge the bulb has, which a breakpoint preview leaves to it.
    pub edge_line: Option<usize>,
    /// The line that has the bulb after its text, and where the bulb ends.
    inline: Option<(usize, Pixels)>,
    icon: Option<(Bounds<Pixels>, Hsla)>,
    /// The patch of the color of the editor under a bulb at the end of the view, which the text
    /// it lies over does not show through.
    patch: Option<(Bounds<Pixels>, Hsla)>,
    /// What lights the bulb while the pointer is on it.
    lit: Option<(Bounds<Pixels>, Hsla)>,
    /// Where a click opens the list of code actions.
    pub hits: Vec<(Bounds<Pixels>, ())>,
    tip: Option<(Bounds<Pixels>, Tip)>,
    tip_element: Option<AnyElement>,
}

impl BulbMark {
    /// `x`, where something is written after the text of `row`, moved right past the bulb that
    /// row has after its text, if any.
    pub(super) fn past(&self, row: usize, x: Pixels, style: &TextStyle) -> Pixels {
        match self.inline {
            Some((line, end)) if line == row => {
                x.max(end + px(CLEARANCE_COLUMNS * style.digit_width))
            }
            _ => x,
        }
    }

    /// Lays out the tip of the bulb.
    pub(super) fn prepaint_tips(&mut self, window: &mut Window, cx: &mut App) {
        self.tip_element = self
            .tip
            .as_ref()
            .map(|(area, tip)| tip_over("lightbulb", 0, (*area, tip.clone()), window, cx));
    }

    pub(super) fn paint_tips(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(tip) = &mut self.tip_element {
            tip.paint(window, cx);
        }
    }

    pub(super) fn paint(&self, window: &mut Window, cx: &App) {
        if let Some((bounds, color)) = self.patch {
            window.paint_quad(fill(bounds, color).corner_radii(zoomed(HOVER_RADIUS)));
        }
        if let Some((bounds, tint)) = self.lit {
            window.paint_quad(fill(bounds, tint).corner_radii(zoomed(HOVER_RADIUS)));
        }
        if let Some((bounds, tint)) = self.icon
            && let Err(error) = window.paint_svg(
                bounds,
                IconName::Lightbulb.path(),
                None,
                TransformationMatrix::unit(),
                tint,
                cx,
            )
        {
            tracing::warn!(%error, "failed to paint the lightbulb");
        }
    }
}

/// Where the last row of `line` is: its top, and where its text ends.
fn last_row(
    line: usize,
    (rows, shaped): (&Visible, &[Rc<ShapedRow>]),
    grid: &Grid,
) -> Option<(Pixels, Pixels)> {
    let row = shaped.get(rows.index_of(line)?)?;
    let last = row.pieces().len().checked_sub(1)?;
    let top = grid.row_top(line) + px(count_f32(last) * grid.line_height);
    Some((top, grid.origin_x + row.end_x(last)))
}

/// The box for a bulb after the last row of `line`, when the view has room for it there.
fn after_text(
    line: usize,
    rows: (&Visible, &[Rc<ShapedRow>]),
    grid: &Grid,
    style: &TextStyle,
) -> Option<Bounds<Pixels>> {
    let (top, end) = last_row(line, rows, grid)?;
    let x = end + px(INLINE_GAP_COLUMNS * style.digit_width);
    let text_left = grid.bounds.left() + px(grid.gutter);
    let width = zoomed(ICON);
    if x < text_left || x + width > grid.bounds.right() - px(EDGE) {
        return None;
    }
    Some(Bounds::new(
        point(x, top),
        size(width, px(grid.line_height)),
    ))
}

/// The box for a bulb at the end of the last row of `line`, as far right as the view goes, when
/// that is clear of the gutter.
fn at_end(line: usize, rows: (&Visible, &[Rc<ShapedRow>]), grid: &Grid) -> Option<Bounds<Pixels>> {
    let (top, _) = last_row(line, rows, grid)?;
    let width = zoomed(ICON);
    let x = grid.bounds.right() - px(EDGE) - width;
    (x >= grid.bounds.left() + px(grid.gutter))
        .then(|| Bounds::new(point(x, top), size(width, px(grid.line_height))))
}

impl EditorView {
    /// The lightbulb, when the cursor is on a line in view that it was given for. The run
    /// buttons of the frame have been laid out, which decide whether the left edge is free.
    pub(super) fn bulb_mark(
        &mut self,
        (rows, shaped): (&Visible, &[Rc<ShapedRow>]),
        grid: &Grid,
        style: &TextStyle,
        cx: &Context<Self>,
    ) -> BulbMark {
        let mut out = BulbMark::default();
        let previous = self.lightbulb.hit.take();
        let Some((line, kind)) = self.current_lightbulb() else {
            return out;
        };
        if !rows.contains(line) || self.path().is_none() {
            return out;
        }
        let bookmarked = self.has_bookmarks()
            && self
                .current_bookmarks()
                .iter()
                .any(|mark| mark.line == line);
        let top = grid.row_top(line);
        let line_height = px(grid.line_height);
        let edge = Bounds::new(
            point(grid.bounds.left(), top),
            size(px(gutter_padding_left()), line_height),
        );
        let edge_free = self.edge_is_free(line, edge);
        let after = after_text(line, (rows, shaped), grid, style);
        let tail = at_end(line, (rows, shaped), grid);
        let place = bulb_place(bookmarked, edge_free, after.is_some());
        let colors = &cx.vireo_theme().colors;
        let hsla = |value| Hsla::from(color(value));
        let (slot, hit) = match (place, after, tail) {
            (BulbPlace::Edge, ..) => {
                out.edge_line = Some(line);
                (edge, edge)
            }
            (BulbPlace::Inline, Some(slot), _) => {
                out.inline = Some((line, slot.right()));
                (slot, slot)
            }
            (BulbPlace::Tail, _, Some(slot)) => {
                let patch = slot.dilate(zoomed(PATCH));
                out.patch = Some((patch, hsla(colors.editor_background)));
                (slot, patch)
            }
            _ => {
                out.strip_line = Some(line);
                strip::cell(grid, top)
            }
        };
        // The pointer is not known to be over a bulb that moved, as when the editor shifted.
        if previous != Some(hit) {
            self.lightbulb.hovered = false;
        }
        let lit = self.lightbulb.hovered;
        let tint = match kind {
            _ if lit => hsla(colors.accent),
            LightbulbKind::Fix => hsla(colors.warning),
            LightbulbKind::Refactor => hsla(colors.text_muted).opacity(IDLE_OPACITY),
        };
        if lit {
            out.lit = Some((hit, hsla(colors.accent).opacity(HOVER_OPACITY)));
        }
        out.icon = Some((
            Bounds::centered_at(slot.center(), size(zoomed(ICON), zoomed(ICON))),
            tint,
        ));
        out.hits.push((hit, ()));
        let tip = Tip::new("Show Quick Fixes").keys(vireo_ui::primary("Ctrl+."));
        out.tip = Some((
            hit,
            if bookmarked && place == BulbPlace::Strip {
                tip.detail("This line is bookmarked")
            } else {
                tip
            },
        ));
        self.lightbulb.hit = Some(hit);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_without_a_bookmark_keeps_the_bulb_in_the_strip() {
        for edge_free in [true, false] {
            for room in [true, false] {
                assert_eq!(bulb_place(false, edge_free, room), BulbPlace::Strip);
            }
        }
    }

    #[test]
    fn a_bookmarked_line_moves_the_bulb_to_the_edge_when_it_is_free() {
        assert_eq!(bulb_place(true, true, true), BulbPlace::Edge);
        assert_eq!(bulb_place(true, true, false), BulbPlace::Edge);
    }

    #[test]
    fn a_bookmarked_line_whose_edge_is_taken_puts_the_bulb_after_the_text() {
        assert_eq!(bulb_place(true, false, true), BulbPlace::Inline);
    }

    #[test]
    fn a_bookmarked_line_with_neither_edge_nor_room_puts_the_bulb_at_the_end_of_the_view() {
        assert_eq!(bulb_place(true, false, false), BulbPlace::Tail);
    }
}
