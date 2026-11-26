//! Picking elements of a drawing with the select tool: by a click, by a box dragged around them,
//! and what is done with what is picked: moving it, resizing a picture by its corners, deleting.

use vireo_scratchpad::{Pt, Shape, grip_at, in_box, pick, resized_box};
use vireo_ui::gpui::{Context, CursorStyle, Window};

use super::{ClearSelection, DeleteSelected, DrawView, Gesture, SelectAll, UseSelect};
use crate::scratchpad::canvas::HANDLE;
use vireo_scratchpad::Tool;

/// How far from a line a click still picks it, in pixels.
const PICK_SLACK: f32 = 6.0;
/// How far from a corner of a picture it is still held, in pixels.
const GRIP_REACH: f32 = HANDLE;
/// How far a picked element has to be dragged to count as moved rather than clicked, in pixels.
const MOVE_THRESHOLD: f32 = 2.0;
/// How big a box has to be dragged to count as one rather than a click on empty canvas, in
/// pixels.
const BOX_THRESHOLD: f32 = 3.0;

impl DrawView {
    /// The picture that is picked alone, with its box: the one that has corners to hold.
    pub(super) fn lone_picture(&self) -> Option<(u64, Pt, Pt)> {
        let [only] = self.selected.as_slice() else {
            return None;
        };
        match &self.board.element(*only)?.shape {
            Shape::Image { min, max, .. } => Some((*only, *min, *max)),
            _ => None,
        }
    }

    /// What the cursor should look like at the canvas point `at` with the select tool: a pair of
    /// arrows over a corner of a picture that is picked alone.
    pub(super) fn grip_cursor(&self, at: Pt) -> Option<CursorStyle> {
        let (_, min, max) = self.lone_picture()?;
        let grip = grip_at(min, max, at, GRIP_REACH / self.view().zoom)?;
        let left = (grip[0] - min[0]).abs() < f32::EPSILON;
        let top = (grip[1] - min[1]).abs() < f32::EPSILON;
        let on_main_diagonal = left == top;
        Some(if on_main_diagonal {
            CursorStyle::ResizeUpLeftDownRight
        } else {
            CursorStyle::ResizeUpRightDownLeft
        })
    }

    /// What pressing at the canvas point `at` with the select tool starts. With `shift` the
    /// element clicked joins the ones picked, or leaves them, and a box adds to them.
    pub(super) fn press_select(&mut self, at: Pt, shift: bool) -> Gesture {
        let zoom = self.view().zoom;
        if let Some((id, min, max)) = self.lone_picture()
            && let Some(grip) = grip_at(min, max, at, GRIP_REACH / zoom)
        {
            return Gesture::Resizing {
                id,
                min,
                max,
                grip,
                to: at,
                keep_ratio: shift,
            };
        }
        if let Some(id) = pick(self.board.elements(), at, PICK_SLACK / zoom) {
            if shift && self.selected.contains(&id) {
                self.selected.retain(|picked| *picked != id);
                return Gesture::Idle;
            }
            if shift {
                self.selected.push(id);
            } else if !self.selected.contains(&id) {
                self.selected = vec![id];
            }
            return Gesture::Moving {
                from: at,
                delta: [0.0, 0.0],
            };
        }
        let base = if shift {
            self.selected.clone()
        } else {
            Vec::new()
        };
        self.selected.clone_from(&base);
        Gesture::Marquee {
            from: at,
            to: at,
            base,
        }
    }

    /// Follows the pointer to the canvas point `at` while something picked is being dragged.
    pub(super) fn drag_select(&mut self, at: Pt, shift: bool) {
        match &mut self.gesture {
            Gesture::Marquee { to, .. } => *to = at,
            Gesture::Moving { from, delta } => *delta = [at[0] - from[0], at[1] - from[1]],
            Gesture::Resizing { to, keep_ratio, .. } => {
                *to = at;
                *keep_ratio = shift;
            }
            _ => {}
        }
    }

    /// Ends a drag of the select tool: what was dragged is moved or resized for good, or the
    /// elements in the box are picked.
    pub(super) fn finish_select(&mut self, gesture: Gesture, cx: &mut Context<Self>) {
        let zoom = self.view().zoom;
        match gesture {
            Gesture::Moving { delta, .. } => {
                if delta[0].hypot(delta[1]) * zoom >= MOVE_THRESHOLD {
                    let picked = std::mem::take(&mut self.selected);
                    self.selected = self.board.translate(&picked, delta);
                    self.changed(cx);
                }
            }
            Gesture::Marquee { from, to, base } => {
                let size = [
                    (to[0] - from[0]).abs() * zoom,
                    (to[1] - from[1]).abs() * zoom,
                ];
                if size[0].max(size[1]) >= BOX_THRESHOLD {
                    let mut picked = base;
                    for id in in_box(self.board.elements(), from, to) {
                        if !picked.contains(&id) {
                            picked.push(id);
                        }
                    }
                    self.selected = picked;
                } else {
                    self.selected = base;
                }
            }
            Gesture::Resizing {
                id,
                min,
                max,
                grip,
                to,
                keep_ratio,
            } => {
                let (low, high) = resized_box(min, max, grip, to, keep_ratio);
                if (low, high) != (min, max)
                    && let Some(now) = self.board.resize_image(id, low, high)
                {
                    self.selected = vec![now];
                    self.changed(cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Forgets the picked elements that an undo or a redo took off the canvas.
    pub(super) fn keep_picked_that_remain(&mut self) {
        let board = &self.board;
        self.selected.retain(|id| board.element(*id).is_some());
    }

    pub(super) fn use_select(
        &mut self,
        _: &UseSelect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.use_tool(Tool::Select, window, cx);
    }

    /// Deletes the picked elements, as one step that can be undone.
    pub(super) fn delete_selected(
        &mut self,
        _: &DeleteSelected,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected.is_empty() {
            return;
        }
        let picked = std::mem::take(&mut self.selected);
        self.board.remove(&picked);
        self.changed(cx);
    }

    /// Lets go of what is picked, or of the gesture that is under way.
    pub(super) fn clear_selection(
        &mut self,
        _: &ClearSelection,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.gesture = Gesture::Idle;
        self.selected.clear();
        cx.notify();
    }

    /// Picks everything on the canvas.
    pub(super) fn select_all(
        &mut self,
        _: &SelectAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.use_tool(Tool::Select, window, cx);
        self.selected = self
            .board
            .elements()
            .iter()
            .map(|element| element.id)
            .collect();
        cx.notify();
    }
}
