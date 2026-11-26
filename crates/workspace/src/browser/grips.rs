//! The grips around the responsive frame, which resize it by hand: a small mark in the margin
//! at the right edge, the bottom edge and the corner, that grows under the pointer, resizes while
//! it is held wherever the pointer goes, and fits the frame to the space on a double click.

use vireo_ui::gpui::component::{ActiveTheme as _, Theme};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, CursorStyle, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, Pixels, Point, Styled as _, div, px,
};
use vireo_ui::zoom::zoomed;
use vireo_webview::device::{self, Drag, Grip, Size};

use super::page::{MARGIN, placement};
use super::{BrowserView, Resizing};

/// The mark of a grip at rest and under the pointer or held, as (across, along) in pixels.
const RESTING: [(f32, f32); 3] = [(3.0, 24.0), (24.0, 3.0), (6.0, 6.0)];
const GROWN: [(f32, f32); 3] = [(4.0, 40.0), (40.0, 4.0), (9.0, 9.0)];

/// The pointer shown over a grip and while it is held.
fn cursor_of(grip: Grip) -> CursorStyle {
    match grip {
        Grip::Right => CursorStyle::ResizeLeftRight,
        Grip::Bottom => CursorStyle::ResizeUpDown,
        Grip::Corner => CursorStyle::ResizeUpLeftDownRight,
    }
}

/// The place of a grip among the arrays above.
fn index_of(grip: Grip) -> usize {
    match grip {
        Grip::Right => 0,
        Grip::Bottom => 1,
        Grip::Corner => 2,
    }
}

impl BrowserView {
    /// Starts resizing the frame by `grip`, from where the pointer is; a second press in a row
    /// fits the frame to the space instead.
    fn press_grip(&mut self, grip: Grip, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(frame) = self.frame.clone() else {
            return;
        };
        if event.click_count >= 2 {
            self.fit_side(grip, cx);
            return;
        }
        // Pressing a grip takes the keyboard from the page and leaves it with the tab, whose
        // Escape gives the drag up.
        self.drag = Some(Resizing {
            drag: Drag {
                grip,
                start: frame.size(),
                from: (
                    f64::from(f32::from(event.position.x)),
                    f64::from(f32::from(event.position.y)),
                ),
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
            f64::from(MARGIN),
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

    /// One grip: a mark in the margin, in `rect` (left, top, width, height) of the page area,
    /// that starts a drag when the pointer goes down on it.
    fn grip_handle(
        kind: Grip,
        (left, top, width, height): (f32, f32, f32, f32),
        held: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = match kind {
            Grip::Right => "browser-grip-right",
            Grip::Bottom => "browser-grip-bottom",
            Grip::Corner => "browser-grip-corner",
        };
        let (accent, rest) = (theme.ring, theme.muted_foreground.opacity(0.5));
        let (rest_size, grown_size) = (RESTING[index_of(kind)], GROWN[index_of(kind)]);
        let size = if held { grown_size } else { rest_size };
        div()
            .id(id)
            .group(id)
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .flex()
            .items_center()
            .justify_center()
            .cursor(cursor_of(kind))
            .child(
                div()
                    .w(zoomed(size.0))
                    .h(zoomed(size.1))
                    .rounded_full()
                    .bg(if held { accent } else { rest })
                    .when(!held, |mark| {
                        mark.group_hover(id, move |style| {
                            style
                                .w(zoomed(grown_size.0))
                                .h(zoomed(grown_size.1))
                                .bg(accent)
                        })
                    }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.press_grip(kind, event, cx);
                }),
            )
            .into_any_element()
    }

    /// The three grips around the frame, and what follows the pointer while one is held.
    pub(super) fn render_grips(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(frame) = &self.frame else {
            return div().into_any_element();
        };
        let placed = placement(frame, self.paint.space.get());
        let theme = cx.theme().clone();
        // Pixels of the page area.
        #[allow(clippy::cast_possible_truncation)]
        let (x, y, width, height) = (
            placed.x as f32,
            placed.y as f32,
            placed.size.width as f32,
            placed.size.height as f32,
        );
        let held = self.drag.as_ref().map(|held| held.drag.grip);
        let edge = MARGIN - 2.0;
        let grips = [
            (Grip::Right, (x + width + 1.0, y, edge, height)),
            (Grip::Bottom, (x, y + height + 1.0, width, edge)),
            (
                Grip::Corner,
                (x + width + 1.0, y + height + 1.0, edge, edge),
            ),
        ]
        .map(|(kind, rect)| Self::grip_handle(kind, rect, held == Some(kind), &theme, cx));
        div()
            .absolute()
            .size_full()
            .top_0()
            .left_0()
            .children(grips)
            .when_some(held.map(cursor_of), |el, cursor| {
                // The pointer leaves the grip as it drags, and this keeps its shape and
                // follows it until the button is up, wherever it goes.
                el.child(vireo_ui::follow_pointer_event(
                    cx.entity().downgrade(),
                    |this, event, _, cx| this.drag_to(event.position, event.modifiers.alt, cx),
                    BrowserView::end_drag,
                ))
                .child(div().absolute().size_full().top_0().left_0().cursor(cursor))
            })
            .into_any_element()
    }
}
