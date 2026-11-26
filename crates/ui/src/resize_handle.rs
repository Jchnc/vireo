//! The grab area on the border between two panes, which drags to resize
//! one of them and resets it on a double click.

use std::rc::Rc;

use crate::zoom::zoomed;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Bounds, Context, CursorStyle, DispatchPhase, Div, ElementId, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Pixels, Point, RenderOnce, SharedString, Styled, WeakEntity, Window, canvas, div, px,
};

/// Width of the area that takes the pointer, centered on the border.
const HIT: f32 = 4.0;

/// Width of the accent line under the pointer.
const HOVER_LINE: f32 = 1.0;

/// Width of the accent line while the border is dragged.
const DRAG_LINE: f32 = 2.0;

/// The border of a pane a handle sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// The left border, which resizes the width.
    Left,
    /// The right border, which resizes the width.
    Right,
    /// The top border, which resizes the height.
    Top,
}

impl Edge {
    /// Whether the border runs top to bottom, so dragging changes a width.
    #[must_use]
    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// The pointer shown over the handle and while dragging.
    #[must_use]
    pub fn cursor(self) -> CursorStyle {
        if self.is_vertical() {
            CursorStyle::ResizeLeftRight
        } else {
            CursorStyle::ResizeUpDown
        }
    }
}

/// What the pointer did to a [`ResizeHandle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// Pressed once: the caller starts following the pointer.
    Drag,
    /// Pressed twice in a row: the caller restores the default size.
    Reset,
}

impl Press {
    /// What a press with `click_count` clicks in a row means.
    #[must_use]
    pub fn of(click_count: usize) -> Self {
        if click_count >= 2 {
            Self::Reset
        } else {
            Self::Drag
        }
    }
}

type Handler = Box<dyn Fn(&Press, &mut Window, &mut App) + 'static>;

/// An invisible strip along `edge` of its parent, which must be positioned.
/// An accent line shows under the pointer and while `active`, that is while
/// the caller follows a drag.
///
/// The handle only reports presses; the caller keeps the size and follows
/// the pointer, usually from a mouse move listener on the window's root so
/// the drag goes on past the handle. Show [`ResizeHandle::overlay`] meanwhile
/// to keep the resize pointer everywhere.
///
/// ```ignore
/// ResizeHandle::new("sidebar-resize", Edge::Right)
///     .active(self.sidebar.resizing)
///     .on_press(cx.listener(|this, press: &Press, _, cx| this.press_sidebar(*press, cx)))
/// ```
#[derive(IntoElement)]
pub struct ResizeHandle {
    id: ElementId,
    edge: Edge,
    active: bool,
    on_press: Option<Handler>,
}

impl ResizeHandle {
    /// A handle on `edge` of the parent.
    #[must_use]
    pub fn new(id: impl Into<ElementId>, edge: Edge) -> Self {
        Self {
            id: id.into(),
            edge,
            active: false,
            on_press: None,
        }
    }

    /// Whether a drag is under way, which keeps the line showing.
    #[must_use]
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Called when the left button goes down on the handle.
    #[must_use]
    pub fn on_press(mut self, handler: impl Fn(&Press, &mut Window, &mut App) + 'static) -> Self {
        self.on_press = Some(Box::new(handler));
        self
    }

    /// A transparent cover for the whole window that holds the resize
    /// pointer while a drag goes on, whatever the pointer is over. Add it
    /// as the last child of a positioned root.
    #[must_use]
    pub fn overlay(edge: Edge) -> Div {
        div()
            .absolute()
            .size_full()
            .top_0()
            .left_0()
            .cursor(edge.cursor())
    }
}

impl RenderOnce for ResizeHandle {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            edge,
            active,
            on_press,
        } = self;
        let group = SharedString::from(format!("{id}-line"));
        let thickness = if active { DRAG_LINE } else { HOVER_LINE };
        let offset = px((HIT - thickness) / 2.0);
        let line = div()
            .absolute()
            .bg(cx.theme().ring)
            .invisible()
            .group_hover(group.clone(), Styled::visible)
            .when(active, Styled::visible)
            .map(|line| {
                if edge.is_vertical() {
                    line.top_0().bottom_0().left(offset).w(zoomed(thickness))
                } else {
                    line.left_0().right_0().top(offset).h(zoomed(thickness))
                }
            });
        div()
            .id(id)
            .group(group)
            .absolute()
            .cursor(edge.cursor())
            .map(|handle| {
                let outside = px(-HIT / 2.0);
                match edge {
                    Edge::Left => handle.top_0().bottom_0().left(outside).w(zoomed(HIT)),
                    Edge::Right => handle.top_0().bottom_0().right(outside).w(zoomed(HIT)),
                    Edge::Top => handle.left_0().right_0().top(outside).h(zoomed(HIT)),
                }
            })
            .child(line)
            .on_mouse_down(
                MouseButton::Left,
                move |event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if let Some(handler) = &on_press {
                        handler(&Press::of(event.click_count), window, cx);
                    }
                },
            )
    }
}

/// Follows the pointer for as long as a handle is dragged, on and past the handle: `moved` is
/// called with the pointer's place as it moves with the button down, and `ended` when the button
/// comes up, or is found up. Fills its parent, which must be positioned, and whose bounds go to
/// `moved` too; show it, and [`ResizeHandle::overlay`] to keep the pointer, while the drag lasts.
pub fn follow_pointer<T: 'static>(
    view: WeakEntity<T>,
    moved: impl Fn(&mut T, Point<Pixels>, Bounds<Pixels>, &mut Context<T>) + 'static,
    ended: impl Fn(&mut T, &mut Context<T>) + 'static,
) -> impl IntoElement {
    follow_pointer_event(
        view,
        move |this, event, bounds, cx| moved(this, event.position, bounds, cx),
        ended,
    )
}

/// [`follow_pointer`] for a drag that cares about more than where the pointer is, such as the
/// keys held while it moves: `moved` is given the whole event.
pub fn follow_pointer_event<T: 'static>(
    view: WeakEntity<T>,
    moved: impl Fn(&mut T, &MouseMoveEvent, Bounds<Pixels>, &mut Context<T>) + 'static,
    ended: impl Fn(&mut T, &mut Context<T>) + 'static,
) -> impl IntoElement {
    let (moved, ended) = (Rc::new(moved), Rc::new(ended));
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let (watcher, finisher) = (view.clone(), Rc::clone(&ended));
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let _ = watcher.update(cx, |this, cx| {
                    if event.dragging() {
                        moved(this, event, bounds, cx);
                    } else {
                        finisher(this, cx);
                    }
                });
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = view.update(cx, |this, cx| ended(this, cx));
                }
            });
        },
    )
    .absolute()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_borders_resize_widths() {
        assert!(Edge::Left.is_vertical());
        assert!(Edge::Right.is_vertical());
        assert!(!Edge::Top.is_vertical());
        assert_eq!(Edge::Right.cursor(), CursorStyle::ResizeLeftRight);
        assert_eq!(Edge::Top.cursor(), CursorStyle::ResizeUpDown);
    }

    #[test]
    fn a_second_press_in_a_row_resets() {
        assert_eq!(Press::of(1), Press::Drag);
        assert_eq!(Press::of(2), Press::Reset);
        assert_eq!(Press::of(3), Press::Reset);
    }
}
