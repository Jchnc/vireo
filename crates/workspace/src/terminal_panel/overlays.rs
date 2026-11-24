//! What is drawn over the text: find matches, selection, cursor and the
//! underline of a link.

use vireo_terminal::{CursorShape, Snapshot, SnapshotCursor};
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{AnyElement, App, Hsla, IntoElement, Styled as _, div, px};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::TerminalPanel;
use super::metrics::Metrics;
use vireo_ui::zoom::zoomed;

/// Thickness of a bar or underline cursor.
const CURSOR_THICKNESS: f32 = 2.0;

impl TerminalPanel {
    pub(super) fn overlays(&self, snapshot: &Snapshot, focused: bool, cx: &App) -> Vec<AnyElement> {
        let Metrics {
            cell_width: cell,
            line_height,
            ..
        } = self.metrics;
        let selection = cx.theme().selection;
        let mut overlays = self.find_highlights(snapshot, cx);
        for span in &snapshot.selection {
            overlays.push(
                div()
                    .absolute()
                    .left(px(f32::from(span.start_column) * cell))
                    .top(px(f32::from(span.line) * line_height))
                    .w(zoomed(
                        f32::from(span.end_column + 1 - span.start_column) * cell,
                    ))
                    .h(zoomed(line_height))
                    .bg(selection)
                    .into_any_element(),
            );
        }
        if let Some(cursor) = &snapshot.cursor {
            let caret = color(cx.vireo_theme().colors.cursor).into();
            overlays.push(cursor_overlay(*cursor, focused, caret, &self.metrics));
        }
        if let Some((left, top, width)) = self.hover_underline() {
            overlays.push(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(zoomed(width))
                    .h(zoomed(1.0))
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
    let width = if cursor.wide {
        metrics.cell_width * 2.0
    } else {
        metrics.cell_width
    };
    let (x, y) = (
        f32::from(cursor.column) * metrics.cell_width,
        f32::from(cursor.line) * metrics.line_height,
    );
    let cell = div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(zoomed(width))
        .h(zoomed(metrics.line_height));
    let drawn = if !focused || cursor.shape == CursorShape::HollowBlock {
        cell.border_1().border_color(caret)
    } else {
        match cursor.shape {
            CursorShape::Beam => cell.w(zoomed(CURSOR_THICKNESS)).bg(caret),
            CursorShape::Underline => cell
                .top(px(y + metrics.line_height - CURSOR_THICKNESS))
                .h(zoomed(CURSOR_THICKNESS))
                .bg(caret),
            CursorShape::Block | CursorShape::HollowBlock => cell.bg(caret.opacity(0.7)),
        }
    };
    drawn.into_any_element()
}
