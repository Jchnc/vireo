//! The height of the pane of a commit's details, and dragging its top edge to change it.

use std::ops::RangeInclusive;

use vireo_ui::gpui::{
    Context, DispatchPhase, IntoElement, MouseMoveEvent, MouseUpEvent, Styled as _, canvas,
};
use vireo_ui::{Edge, Press, ResizeHandle};

use super::{CommitGraph, CommitGraphEvent};
use crate::view_state::{COMMIT_DETAILS_HEIGHT, COMMIT_DETAILS_HEIGHT_DEFAULT};

/// The most of the tab the pane takes, so that the list keeps some rows however it is dragged.
pub(super) const MAX_SHARE: f32 = 0.75;

impl CommitGraph {
    /// The grab area on the top edge of the pane, which must be positioned.
    pub(super) fn details_edge(&self, cx: &mut Context<Self>) -> ResizeHandle {
        ResizeHandle::new("commit-details-resize", Edge::Top)
            .active(self.resizing)
            .on_press(cx.listener(|this, press: &Press, _, cx| this.press_details_edge(*press, cx)))
    }

    /// A press on the edge: a drag starts, a double click restores the default height.
    fn press_details_edge(&mut self, press: Press, cx: &mut Context<Self>) {
        match press {
            Press::Drag => self.resizing = true,
            Press::Reset => self.set_details_height(COMMIT_DETAILS_HEIGHT_DEFAULT, cx),
        }
        cx.notify();
    }

    fn set_details_height(&mut self, height: f32, cx: &mut Context<Self>) {
        if (height - self.details_height).abs() > f32::EPSILON {
            self.details_height = height;
            cx.emit(CommitGraphEvent::Resized(height));
            cx.notify();
        }
    }

    /// Follows the pointer for as long as the edge is dragged, on and past the pane; fills the
    /// tab, whose bottom is where the pane ends.
    pub(super) fn follow_details_edge(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity().downgrade();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let moves = this.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let _ = moves.update(cx, |this, cx| {
                        if event.dragging() {
                            let height = height_at(
                                event.position.y.as_f32(),
                                bounds.bottom().as_f32(),
                                bounds.size.height.as_f32(),
                                &COMMIT_DETAILS_HEIGHT,
                            );
                            this.set_details_height(height, cx);
                        } else {
                            this.resizing = false;
                            cx.notify();
                        }
                    });
                });
                let ups = this.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = ups.update(cx, |this, cx| {
                            this.resizing = false;
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }
}

/// The height of a pane that ends at `bottom` and has its top edge at `pointer`, in a tab
/// `tab` tall: never below the least the pane can be, nor above its share of the tab.
fn height_at(pointer: f32, bottom: f32, tab: f32, limits: &RangeInclusive<f32>) -> f32 {
    let most = (tab * MAX_SHARE).max(*limits.start());
    (bottom - pointer).clamp(*limits.start(), most)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pane_is_as_tall_as_the_pointer_is_far_from_the_bottom() {
        assert!((height_at(500.0, 800.0, 700.0, &COMMIT_DETAILS_HEIGHT) - 300.0).abs() < 0.01);
    }

    #[test]
    fn the_pane_keeps_to_its_limits() {
        let tab = 600.0;
        // Dragged down past the bottom, or almost to it.
        assert!((height_at(900.0, 800.0, tab, &COMMIT_DETAILS_HEIGHT) - 140.0).abs() < 0.01);
        assert!((height_at(790.0, 800.0, tab, &COMMIT_DETAILS_HEIGHT) - 140.0).abs() < 0.01);
        // Dragged up past the top of the tab.
        assert!((height_at(-50.0, 800.0, tab, &COMMIT_DETAILS_HEIGHT) - 450.0).abs() < 0.01);
    }

    #[test]
    fn a_tiny_tab_still_fits_the_least_pane() {
        assert!((height_at(0.0, 300.0, 100.0, &COMMIT_DETAILS_HEIGHT) - 140.0).abs() < 0.01);
    }
}
