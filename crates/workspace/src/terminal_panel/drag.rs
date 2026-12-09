//! Selecting text with the button held: the selection goes on with the pointer wherever it is,
//! over the header, over another panel, outside the window, and scrolls the view while the pointer
//! is beyond its edge, also when it stops moving.
//!
//! The panel is the one that knows it is selecting. What is under the pointer is of no use to
//! tell, and the capture of the pointer by the window does not last from one frame to the next,
//! for hitboxes get new ids with every frame; so the events of the pointer are read in the capture
//! phase, before whatever is drawn over the panel gets to stop them.

use std::time::Duration;

use vireo_terminal::Terminal;
use vireo_ui::drag;
use vireo_ui::gpui::{
    ClipboardItem, Context, DispatchPhase, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Styled as _, canvas,
};

use super::TerminalPanel;

/// How often the view scrolls while the pointer is held beyond an edge.
const TICK: Duration = Duration::from_millis(16);

/// The lines to scroll the grid by for a `step` of pixels, and what is left over: a step is a
/// fraction of a line most of the time, and is kept until it comes to a whole one. A step towards
/// the end of the history is a negative number of lines.
fn whole_lines(carry: f32, step: f32, line_height: f32) -> (i32, f32) {
    let owed = carry - step / line_height.max(1.0);
    let lines = owed.trunc();
    #[expect(clippy::cast_possible_truncation, reason = "a few lines of a screen")]
    let whole = lines as i32;
    (whole, owed - lines)
}

impl TerminalPanel {
    /// Starts following the pointer for a selection that was begun at `position`.
    pub(super) fn begin_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.drag_position = Some(position);
        self.drag_carry = 0.0;
        self.drag_ticks = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let keep_going = this.update(cx, Self::drag_tick).unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        });
    }

    /// The pointer moved, wherever it is in the window, while the button is held: the selection
    /// reaches it. A pointer that moves with the button up means the release was not seen.
    fn drag_moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        if !event.dragging() {
            self.selecting = false;
            return;
        }
        self.drag_position = Some(event.position);
        self.extend_selection(event.position, cx);
    }

    /// One tick of a drag that is held: the view scrolls when the pointer is beyond its edge, and
    /// the selection goes on to where the pointer is now. Whether the drag goes on.
    fn drag_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let (true, Some(position)) = (self.selecting, self.drag_position) else {
            return false;
        };
        if self.scroll_for_drag(position, cx) {
            self.extend_selection(position, cx);
        }
        true
    }

    /// Scrolls the view, blocks or grid, by what a drag with the pointer at `position` asks.
    /// Whether it moved.
    fn scroll_for_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let line = self.metrics.line_height;
        if self.blocks_shown() {
            return self.blocks_drag_scroll(position, cx);
        }
        let Some(bounds) = self.grid_bounds.get() else {
            return false;
        };
        let step = drag::step(
            position.y.as_f32(),
            bounds.top().as_f32(),
            bounds.bottom().as_f32(),
            line,
        );
        let (lines, carry) = whole_lines(self.drag_carry, step, line);
        self.drag_carry = carry;
        let Some(terminal) = self.active_terminal() else {
            return false;
        };
        if lines == 0 {
            return false;
        }
        terminal.scroll(lines);
        cx.notify();
        true
    }

    /// Takes the selection to the line and column `position` is over, or the nearest the view
    /// shows.
    fn extend_selection(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.blocks_shown() {
            self.blocks_extend_selection(position, cx);
        } else if let (Some(terminal), Some(point)) =
            (self.active_terminal(), self.cell_at(position))
        {
            terminal.update_selection(point);
            cx.notify();
        }
    }

    /// Ends a selection, copying it when the settings ask for that.
    pub(super) fn end_selection(&mut self, cx: &mut Context<Self>) {
        let was_selecting = std::mem::take(&mut self.selecting);
        self.drag_position = None;
        if was_selecting && self.settings.copy_on_select {
            let text = self.active_terminal().and_then(Terminal::selected_text);
            if let Some(text) = text {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
    }

    /// An element that hands the panel the pointer while a selection is made, drawn nowhere.
    pub(super) fn follow_pointer(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let panel = cx.entity().downgrade();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let moved = panel.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = moved.update(cx, |this, cx| this.drag_moved(event, cx));
                    }
                });
                let released = panel.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    // Whatever is under the pointer when the button is let go, the drag is over.
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = released.update(cx, Self::end_selection);
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_comes_to_a_line_when_enough_of_it_has_been_held() {
        // A quarter of a line a tick, from beyond the bottom edge, goes forward in the history.
        let mut carry = 0.0;
        let mut moved = 0;
        for _ in 0..8 {
            let (lines, rest) = whole_lines(carry, 5.0, 20.0);
            carry = rest;
            moved += lines;
        }
        assert_eq!(moved, -2);
        // Beyond the top edge, back.
        let (lines, _) = whole_lines(0.0, -45.0, 20.0);
        assert_eq!(lines, 2);
    }

    #[test]
    fn a_pointer_inside_the_view_scrolls_nothing() {
        assert_eq!(whole_lines(0.0, 0.0, 20.0), (0, 0.0));
    }
}
