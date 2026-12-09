//! What is drawn over the text: find matches, selection, cursor and the
//! underline of a link.

use vireo_terminal::{CursorShape, Snapshot, SnapshotCursor};
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{AnyElement, App, Div, Hsla, IntoElement, Styled as _, div, px};
use vireo_ui::zoom::{hairline, snap, zoomed};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::TerminalPanel;
use super::metrics::{Metrics, Span};

/// Thickness of a bar or underline cursor, in pixels before the zoom.
const CURSOR_THICKNESS: f32 = 2.0;

/// An empty box placed at `span` over the grid.
pub(super) fn laid_at(span: Span) -> Div {
    div()
        .absolute()
        .left(px(span.left))
        .top(px(span.top))
        .w(px(span.width))
        .h(px(span.height))
}

impl TerminalPanel {
    /// What is drawn over the lines of `snapshot`, the first of which is line `first` of the
    /// terminal, counted from the oldest.
    pub(super) fn overlays(
        &self,
        snapshot: &Snapshot,
        first: usize,
        focused: bool,
        cx: &App,
    ) -> Vec<AnyElement> {
        let selection = cx.theme().selection;
        let rows = snapshot.cells.len();
        let mut overlays = self.find_highlights(first, rows, cx);
        for span in &snapshot.selection {
            let cells = self.metrics.cells(
                f32::from(span.line),
                f32::from(span.start_column),
                f32::from(span.end_column + 1 - span.start_column),
            );
            overlays.push(laid_at(cells).bg(selection).into_any_element());
        }
        if let Some(cursor) = &snapshot.cursor {
            let caret = color(cx.vireo_theme().colors.cursor).into();
            overlays.push(cursor_overlay(*cursor, focused, caret, &self.metrics));
        }
        if let Some(underline) = self.hover_underline(first, rows) {
            overlays.push(
                laid_at(underline)
                    .bg(color(cx.vireo_theme().colors.editor_foreground))
                    .into_any_element(),
            );
        }
        overlays
    }
}

/// The cursor as its shape asks; an outline of its cell while the terminal
/// does not have the focus.
fn cursor_overlay(
    cursor: SnapshotCursor,
    focused: bool,
    caret: Hsla,
    metrics: &Metrics,
) -> AnyElement {
    let cell = metrics.cells(
        f32::from(cursor.line),
        f32::from(cursor.column),
        if cursor.wide { 2.0 } else { 1.0 },
    );
    let thickness = snap(zoomed(CURSOR_THICKNESS)).max(hairline()).as_f32();
    let drawn = if !focused || cursor.shape == CursorShape::HollowBlock {
        laid_at(cell).border(hairline()).border_color(caret)
    } else {
        match cursor.shape {
            CursorShape::Beam => laid_at(Span {
                width: thickness,
                ..cell
            })
            .bg(caret),
            CursorShape::Underline => laid_at(Span {
                top: cell.top + cell.height - thickness,
                height: thickness,
                ..cell
            })
            .bg(caret),
            CursorShape::Block | CursorShape::HollowBlock => laid_at(cell).bg(caret.opacity(0.7)),
        }
    };
    drawn.into_any_element()
}
