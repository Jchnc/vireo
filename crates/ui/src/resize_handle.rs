//! The grab area on the border between two panes, which drags to resize
//! one of them and resets it on a double click.

use std::rc::Rc;
use std::time::Duration;

use crate::zoom::{self, zoomed};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Bounds, Context, CursorStyle, DispatchPhase, Div, ElementId, Entity,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, Pixels, Point, RenderOnce, StatefulInteractiveElement as _,
    Styled, WeakEntity, Window, canvas, deferred, div, px,
};

/// Width of the area that takes the pointer, centered on the border, at a
/// zoom of one: wide enough to be caught without aiming, narrow enough to
/// leave the scrollbar beside it reachable.
const HIT: f32 = 8.0;

/// Width of the line that shows on the border, at a zoom of one.
const LINE: f32 = 2.0;

/// Thickness of the grip that sits on the line, at a zoom of one.
const GRIP: f32 = 4.0;

/// Length of the grip along the border, at a zoom of one.
const GRIP_LENGTH: f32 = 28.0;

/// Width of the dot that stands for the grip of a corner, at a zoom of one.
const DOT: f32 = 8.0;

/// How strongly the mark of a [marked](ResizeHandle::marked) handle shows at rest.
const MARK_OPACITY: f32 = 0.5;

/// How strongly the line shows under the pointer, before a drag takes hold
/// of it.
const HOVER_OPACITY: f32 = 0.55;

/// How long the pointer rests on the handle before the line and the grip
/// show, so that crossing a border on the way elsewhere does not flash it.
const HOVER_DELAY: Duration = Duration::from_millis(140);

/// The border of a pane a handle sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// The left border, which resizes the width.
    Left,
    /// The right border, which resizes the width.
    Right,
    /// The top border, which resizes the height.
    Top,
    /// The bottom border, which resizes the height.
    Bottom,
    /// The bottom right corner, which resizes the width and the height.
    Corner,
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
        match self {
            Self::Left | Self::Right => CursorStyle::ResizeLeftRight,
            Self::Top | Self::Bottom => CursorStyle::ResizeUpDown,
            Self::Corner => CursorStyle::ResizeUpLeftDownRight,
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

/// Whether the pointer has rested on a handle long enough for it to show.
#[derive(Default)]
struct Rest {
    hovered: bool,
    shown: bool,
    /// Counts the visits of the pointer, so that a timer set by an earlier
    /// one does not show the handle of a later one early.
    visit: u64,
}

impl Rest {
    /// The pointer came onto the handle; returns the visit to pass to
    /// [`Rest::settle`] once the delay is over.
    fn enter(&mut self) -> u64 {
        self.hovered = true;
        self.visit += 1;
        self.visit
    }

    /// The pointer left the handle.
    fn leave(&mut self) {
        self.hovered = false;
        self.shown = false;
        self.visit += 1;
    }

    /// The delay of `visit` is over. Returns whether the handle now shows,
    /// which is not so if the pointer left or came back meanwhile.
    fn settle(&mut self, visit: u64) -> bool {
        let settled = self.hovered && self.visit == visit && !self.shown;
        self.shown |= settled;
        settled
    }
}

/// `size`, given in pixels on screen, in whole pixels, which stay crisp at any
/// zoom, and grown by one if need be so that it centers in `within` on a
/// pixel.
fn crisp(size: f32, within: f32) -> f32 {
    let size = size.round().max(1.0);
    if (within - size) % 2.0 == 0.0 {
        size
    } else {
        size + 1.0
    }
}

/// How far the strip of a handle `reach` wide reaches out of its parent: `reach` if it lies
/// `outside` the border, which is the size of the strip, half of it if it straddles the border.
fn overhang(reach: f32, outside: bool) -> f32 {
    if outside {
        reach
    } else {
        (reach / 2.0).floor()
    }
}

/// The pointer came onto the handle held by `rest`, or left it: the line and the grip show once
/// it has rested for [`HOVER_DELAY`], and are put away when it leaves.
fn rest_on(rest: &Entity<Rest>, hovered: bool, window: &mut Window, cx: &mut App) {
    if hovered {
        let visit = rest.update(cx, |rest, _| rest.enter());
        let rest = rest.clone();
        window
            .spawn(cx, async move |cx| {
                cx.background_executor().timer(HOVER_DELAY).await;
                cx.update(|_, cx| {
                    rest.update(cx, |rest, cx| {
                        if rest.settle(visit) {
                            cx.notify();
                        }
                    });
                })
                .ok();
            })
            .detach();
    } else {
        rest.update(cx, |rest, cx| {
            rest.leave();
            cx.notify();
        });
    }
}

type Handler = Box<dyn Fn(&Press, &mut Window, &mut App) + 'static>;

/// An invisible strip along `edge` of its parent, which must be positioned.
/// While the pointer rests on it, and while `active`, that is while the
/// caller follows a drag, an accent line shows on the border with a small
/// grip at its middle.
///
/// The handle only reports presses; the caller keeps the size and follows
/// the pointer, usually from a mouse move listener on the window's root so
/// the drag goes on past the handle, and restores the default size on
/// [`Press::Reset`]. Show [`ResizeHandle::overlay`] meanwhile to keep the
/// resize pointer everywhere.
///
/// A handle straddles the border by default; one [outside](Self::outside) lies beside it, for a
/// border that something covers, such as a native window. A [marked](Self::marked) one also
/// shows its grip faintly at rest, for a border nobody would think to look at.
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
    outside: bool,
    marked: bool,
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
            outside: false,
            marked: false,
            on_press: None,
        }
    }

    /// Lays the handle beside the border, in the space outside the parent, rather than
    /// across it, so that what covers the parent's edge does not take half of it.
    #[must_use]
    pub fn outside(mut self) -> Self {
        self.outside = true;
        self
    }

    /// Shows a faint grip at rest, which grows into the line and the grip under the pointer.
    #[must_use]
    pub fn marked(mut self) -> Self {
        self.marked = true;
        self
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            edge,
            active,
            outside,
            marked,
            on_press,
        } = self;
        let rest = window.use_keyed_state((id.clone(), "rest"), cx, |_, _| Rest::default());
        let showing = active || rest.read(cx).shown;
        let ring = cx.theme().ring;
        let muted = cx.theme().muted_foreground.opacity(MARK_OPACITY);
        let hit = zoom::scale(HIT).round().max(2.0);
        // A corner is caught by a square, which is wider than a strip is thick.
        let reach = if edge == Edge::Corner {
            (hit * 1.5).round()
        } else {
            hit
        };
        let (line, grip) = (crisp(zoom::scale(LINE), hit), crisp(zoom::scale(GRIP), hit));
        let dot = crisp(zoom::scale(DOT), reach);
        let across = px(((hit - line) / 2.0).floor());
        let line_color = if active {
            ring
        } else {
            ring.opacity(HOVER_OPACITY)
        };
        let line = div().absolute().bg(line_color).map(|stroke| {
            if edge.is_vertical() {
                stroke.top_0().bottom_0().left(across).w(px(line))
            } else {
                stroke.left_0().right_0().top(across).h(px(line))
            }
        });
        let mark = |color| {
            div()
                .flex_none()
                .bg(color)
                .rounded_full()
                .map(|pill| match edge {
                    Edge::Corner => pill.size(px(dot)),
                    _ if edge.is_vertical() => pill.w(px(grip)).h(zoomed(GRIP_LENGTH)),
                    _ => pill.h(px(grip)).w(zoomed(GRIP_LENGTH)),
                })
        };
        let reaching = px(-overhang(reach, outside));
        // Deferred, so that the neighbouring pane, which paints after the handle, neither
        // covers its outer half nor takes the pointer from it.
        deferred(
            div()
                .id(id)
                .absolute()
                .flex()
                .items_center()
                .justify_center()
                .cursor(edge.cursor())
                .map(|handle| match edge {
                    Edge::Left => handle.top_0().bottom_0().left(reaching).w(px(reach)),
                    Edge::Right => handle.top_0().bottom_0().right(reaching).w(px(reach)),
                    Edge::Top => handle.left_0().right_0().top(reaching).h(px(reach)),
                    Edge::Bottom => handle.left_0().right_0().bottom(reaching).h(px(reach)),
                    Edge::Corner => handle.right(reaching).bottom(reaching).size(px(reach)),
                })
                .map(|handle| {
                    if showing {
                        handle
                            .when(edge != Edge::Corner, |handle| handle.child(line))
                            .child(mark(ring))
                    } else {
                        handle.when(marked, |handle| handle.child(mark(muted)))
                    }
                })
                .on_hover(move |hovered, window, cx| rest_on(&rest, *hovered, window, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    move |event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        if let Some(handler) = &on_press {
                            handler(&Press::of(event.click_count), window, cx);
                        }
                    },
                ),
        )
        .with_priority(1)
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
        assert!(!Edge::Bottom.is_vertical());
        assert_eq!(Edge::Right.cursor(), CursorStyle::ResizeLeftRight);
        assert_eq!(Edge::Top.cursor(), CursorStyle::ResizeUpDown);
        assert_eq!(Edge::Bottom.cursor(), CursorStyle::ResizeUpDown);
        assert_eq!(Edge::Corner.cursor(), CursorStyle::ResizeUpLeftDownRight);
    }

    #[test]
    fn a_strip_beside_the_border_reaches_out_by_all_of_its_width() {
        assert!((overhang(8.0, true) - 8.0).abs() < f32::EPSILON);
        assert!((overhang(8.0, false) - 4.0).abs() < f32::EPSILON);
        assert!((overhang(9.0, false) - 4.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_line_shows_once_the_pointer_has_rested() {
        let mut rest = Rest::default();
        let visit = rest.enter();
        assert!(!rest.shown);
        assert!(rest.settle(visit));
        assert!(rest.shown);
        // The delay of a visit is only heeded once.
        assert!(!rest.settle(visit));
        rest.leave();
        assert!(!rest.shown);
    }

    #[test]
    fn a_pointer_that_left_or_came_back_does_not_show_it_early() {
        let mut rest = Rest::default();
        let first = rest.enter();
        rest.leave();
        assert!(!rest.settle(first));
        let first = rest.enter();
        rest.leave();
        let second = rest.enter();
        assert!(!rest.settle(first));
        assert!(rest.settle(second));
    }

    #[test]
    fn lines_and_grips_center_on_whole_pixels() {
        for zoom in [1.0_f32, 1.25, 1.5, 2.0] {
            let hit = (HIT * zoom).round();
            for size in [LINE, GRIP] {
                let size = crisp(size * zoom, hit);
                assert!(size >= 1.0 && size <= hit, "{size} in {hit}");
                assert!((hit - size) % 2.0 == 0.0, "{size} in {hit}");
            }
        }
    }

    #[test]
    fn a_second_press_in_a_row_resets() {
        assert_eq!(Press::of(1), Press::Drag);
        assert_eq!(Press::of(2), Press::Reset);
        assert_eq!(Press::of(3), Press::Reset);
    }
}
