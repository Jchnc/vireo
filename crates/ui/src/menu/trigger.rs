//! Opening a menu with the right mouse button, and the machinery any trigger shares.

use std::cell::Cell;
use std::panic::Location;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Bounds, DismissEvent, ElementId, Entity,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Point, RenderOnce, Styled,
    Window, anchored, deferred, div, point, px,
};

use super::Menu;
use super::view::MenuView;

pub(super) type Build = Rc<dyn Fn(&mut Window, &mut App) -> Menu>;

/// Gives an element a menu that opens at the pointer on a right click.
pub trait ContextMenuExt:
    InteractiveElement + ParentElement + IntoElement + Sized + 'static
{
    /// The menu `build` returns, built anew each time the menu opens.
    ///
    /// The element keeps its id (rows without one share the call site), and
    /// when menus are nested the innermost opens.
    #[track_caller]
    fn context_menu(
        mut self,
        build: impl Fn(&mut Window, &mut App) -> Menu + 'static,
    ) -> ContextMenu<Self> {
        let id = match self.interactivity().element_id.clone() {
            Some(id) => ElementId::Name(format!("context-menu-{id:?}").into()),
            None => ElementId::CodeLocation(*Location::caller()),
        };
        ContextMenu {
            id,
            element: self,
            build: Rc::new(build),
        }
    }
}

impl<E: InteractiveElement + ParentElement + IntoElement + 'static> ContextMenuExt for E {}

/// An element with a menu, as made by [`ContextMenuExt::context_menu`].
#[derive(IntoElement)]
pub struct ContextMenu<E: InteractiveElement + ParentElement + IntoElement + 'static> {
    id: ElementId,
    element: E,
    build: Build,
}

/// Where the menu of one trigger stands: closed, or open at a point.
#[derive(Default)]
pub(super) struct Slot {
    pub(super) open: Option<Open>,
    /// Where the trigger was last drawn, for menus that open beside it.
    pub(super) bounds: Cell<Bounds<Pixels>>,
}

pub(super) struct Open {
    at: Point<Pixels>,
    view: Entity<MenuView>,
}

impl<E: InteractiveElement + ParentElement + IntoElement + 'static> RenderOnce for ContextMenu<E> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let slot = window.use_keyed_state(self.id, cx, |_, _| Slot::default());
        let overlay = slot
            .read(cx)
            .open
            .as_ref()
            .map(|open| overlay(open, window));
        let build = self.build;
        self.element
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                // The innermost trigger takes the click; the ones around it
                // see it was handled. Other listeners still run.
                if window.default_prevented() {
                    return;
                }
                window.prevent_default();
                open_at(&slot, &build, event.position, window, cx);
            })
            .when_some(overlay, ParentElement::child)
    }
}

/// Builds the menu and shows it at `at` once the click has been handled
/// everywhere, so the focus it returns to is the one the click settled on.
pub(super) fn open_at(
    slot: &Entity<Slot>,
    build: &Build,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let menu = build(window, cx);
    if menu.is_empty() {
        return;
    }
    let slot = slot.clone();
    window.defer(cx, move |window, cx| {
        let restore = window.focused(cx);
        let view = cx.new(|cx| MenuView::new(menu, restore, cx));
        window
            .subscribe(&view, cx, {
                let slot = slot.clone();
                move |_, _: &DismissEvent, _, cx| {
                    slot.update(cx, |slot, cx| {
                        slot.open = None;
                        cx.notify();
                    });
                }
            })
            .detach();
        let focus = view.read(cx).initial_focus();
        focus.focus(window, cx);
        slot.update(cx, |slot, cx| {
            slot.open = Some(Open { at, view });
            cx.notify();
        });
    });
}

/// The menu over a backdrop that takes every click and scroll aimed at
/// what is below, and closes the menu.
pub(super) fn overlay(open: &Open, window: &Window) -> AnyElement {
    let view = open.view.clone();
    let backdrop = {
        let view = view.clone();
        let mut backdrop = div()
            .w(window.viewport_size().width)
            .h(window.viewport_size().height)
            .occlude();
        for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            let view = view.clone();
            backdrop = backdrop.on_mouse_down(button, move |_, window, cx| {
                cx.stop_propagation();
                view.update(cx, |view, cx| view.close(window, cx));
            });
        }
        backdrop.on_scroll(|_, _, cx| cx.stop_propagation())
    };
    deferred(
        anchored()
            .position(point(px(0.0), px(0.0)))
            .anchor(Anchor::TopLeft)
            .child(backdrop.child(anchored().position(open.at).child(view))),
    )
    .with_priority(gpui_kit::base::POPUP_PRIORITY)
    .into_any_element()
}
