//! The grips around the responsive frame, which resize it by hand: the resize handles every
//! border of Vireo has, in the margin at the right edge, the bottom edge and the corner. They
//! resize the frame while held wherever the pointer goes, and fit it to the space on a double
//! click.

use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, Pixels, Point, Styled as _, div, px,
};
use vireo_ui::{Edge, Press, ResizeHandle};
use vireo_webview::device::{self, Drag, Grip, Size};

use super::page::{margin, placement};
use super::{BrowserView, Resizing};

/// The border of the frame a grip is on, which gives it its shape and its pointer.
fn edge_of(grip: Grip) -> Edge {
    match grip {
        Grip::Right => Edge::Right,
        Grip::Bottom => Edge::Bottom,
        Grip::Corner => Edge::Corner,
    }
}

impl BrowserView {
    /// Starts resizing the frame by `grip`, from where the pointer is, `at`; a second press in a
    /// row fits the frame to the space instead.
    fn press_grip(&mut self, grip: Grip, press: Press, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(frame) = self.frame.clone() else {
            return;
        };
        if press == Press::Reset {
            self.fit_side(grip, cx);
            return;
        }
        // Pressing a grip takes the keyboard from the page and leaves it with the tab, whose
        // Escape gives the drag up.
        self.drag = Some(Resizing {
            drag: Drag {
                grip,
                start: frame.size(),
                from: (f64::from(f32::from(at.x)), f64::from(f32::from(at.y))),
                zoom: self.paint.shrunk.get(),
            },
            origin: frame,
        });
        cx.notify();
    }

    /// Makes the sides `grip` moves as large as the space holds at the zoom the frame has.
    fn fit_side(&mut self, grip: Grip, cx: &mut Context<Self>) {
        let Some(frame) = self.frame.clone() else {
            return;
        };
        let (space_width, space_height) = self.paint.space.get();
        let (width, height) = device::fill(
            Size {
                width: f64::from(space_width),
                height: f64::from(space_height),
            },
            f64::from(margin()),
            self.paint.shrunk.get(),
        );
        let (now_width, now_height) = frame.size();
        let (width, height) = match grip {
            Grip::Right => (width, now_height),
            Grip::Bottom => (now_width, height),
            Grip::Corner => (width, height),
        };
        self.apply_frame(Some(frame.resized(width, height)), cx);
    }

    /// Sizes the frame for the pointer being at `at` in the drag that is under way, sticking to
    /// the breakpoints unless `free`.
    fn drag_to(&mut self, at: Point<Pixels>, free: bool, cx: &mut Context<Self>) {
        let (Some(held), Some(frame)) = (self.drag.as_ref(), self.frame.as_ref()) else {
            return;
        };
        let to = (f64::from(f32::from(at.x)), f64::from(f32::from(at.y)));
        let (width, height) = held.drag.size(to, !free);
        if (width, height) != frame.size() {
            let frame = frame.clone();
            self.apply_frame(Some(frame.resized(width, height)), cx);
        }
    }

    /// Lets go of the frame at the size it has.
    pub(super) fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    /// Gives the drag up: the frame goes back to the size it had before. Whether there was a drag.
    pub(super) fn cancel_drag(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(held) = self.drag.take() else {
            return false;
        };
        self.apply_frame(Some(held.origin), cx);
        true
    }

    /// One grip: a handle in the margin beside the frame, that starts a drag when the pointer
    /// goes down on it.
    fn grip_handle(kind: Grip, held: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = match kind {
            Grip::Right => "browser-grip-right",
            Grip::Bottom => "browser-grip-bottom",
            Grip::Corner => "browser-grip-corner",
        };
        ResizeHandle::new(id, edge_of(kind))
            .outside()
            .marked()
            .active(held)
            .on_press(cx.listener(move |this, press: &Press, window, cx| {
                // Pressing a grip takes the keyboard from the page and leaves it with the tab,
                // whose Escape gives the drag up.
                this.press_grip(kind, *press, window.mouse_position(), cx);
            }))
            .into_any_element()
    }

    /// The three grips around the frame, and what follows the pointer while one is held.
    pub(super) fn render_grips(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(frame) = &self.frame else {
            return div().into_any_element();
        };
        let placed = placement(frame, self.paint.space.get());
        // Pixels of the page area.
        #[allow(clippy::cast_possible_truncation)]
        let (x, y, width, height) = (
            placed.x as f32,
            placed.y as f32,
            placed.size.width as f32,
            placed.size.height as f32,
        );
        let held = self.drag.as_ref().map(|held| held.drag.grip);
        let grips = [Grip::Right, Grip::Bottom, Grip::Corner]
            .map(|kind| Self::grip_handle(kind, held == Some(kind), cx));
        // The handles lie along the borders of a box the size of the frame, in the margin
        // around it.
        div()
            .absolute()
            .size_full()
            .top_0()
            .left_0()
            .child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(width))
                    .h(px(height))
                    .children(grips),
            )
            .when_some(held.map(edge_of), |el, edge| {
                // The pointer leaves the grip as it drags, and this keeps its shape and
                // follows it until the button is up, wherever it goes.
                el.child(vireo_ui::follow_pointer_event(
                    cx.entity().downgrade(),
                    |this, event, _, cx| this.drag_to(event.position, event.modifiers.alt, cx),
                    BrowserView::end_drag,
                ))
                .child(ResizeHandle::overlay(edge))
            })
            .into_any_element()
    }
}
