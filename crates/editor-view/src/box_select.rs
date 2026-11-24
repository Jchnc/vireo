//! Selecting a box of text with the pointer: Alt+Shift+drag or the middle button.

use vireo_editor_core::BoxCorner;
use vireo_ui::gpui::{Context, HitboxId, MouseDownEvent, Pixels, Point, Window};

use crate::geometry::nearest_column;
use crate::view::{DragShape, EditorView};

impl EditorView {
    /// The cell under `position`. Columns are display cells of the character
    /// grid, so tabs and wide characters line up the way they are drawn, and
    /// they continue past the end of a line.
    pub(crate) fn box_corner_at(&self, position: Point<Pixels>) -> Option<BoxCorner> {
        let layout = self.layout?;
        let cell = self.style.as_ref()?.digit_width;
        let (row, _) = self.line_at(position, layout);
        Some(BoxCorner {
            row,
            column: nearest_column(self.text_x(position, layout), cell),
        })
    }

    /// Starts a box at the pointer and follows it while the button is held.
    pub(crate) fn start_box_drag(
        &mut self,
        event: &MouseDownEvent,
        hitbox: HitboxId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(anchor) = self.box_corner_at(event.position) else {
            return;
        };
        self.dismiss_popups(cx);
        self.apply(window, cx, |editor| editor.select_box(anchor, anchor));
        self.start_selection_drag(DragShape::Box { anchor }, event, hitbox, window, cx);
    }

    /// Stretches the box from `anchor` to `position`.
    pub(crate) fn drag_box(
        &mut self,
        anchor: BoxCorner,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(head) = self.box_corner_at(position) {
            self.run(false, window, cx, |editor| editor.select_box(anchor, head));
        }
    }
}
