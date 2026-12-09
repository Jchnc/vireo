//! Opening a menu with the right mouse button, and the machinery any trigger shares.

use std::cell::{Cell, RefCell};
use std::panic::Location;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Bounds, DismissEvent, Div, ElementId, Entity,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Point, RenderOnce, Styled,
    Window, anchored, deferred, div, point, px,
};

use super::view::MenuView;
use super::{Menu, ShowContextMenu};
use crate::placement::{Place, placed};
use crate::tip;

pub(super) type Build = Rc<dyn Fn(&mut Window, &mut App) -> Menu>;

/// Lets something other than a right click open the menu of a [`ContextMenu`], such as a button
/// inside a row that opens the row's menu.
///
/// Make one, hand a clone to the button and the other to
/// [`ContextMenu::handle`]; the menu fills it in when it is drawn, so a button that is pressed
/// before its menu has been drawn opens nothing.
///
/// ```ignore
/// let more = MenuHandle::default();
/// let button = IconButton::new("more", IconName::Ellipsis)
///     .on_click({ let more = more.clone(); move |event, window, cx| more.open_at(event.position(), window, cx) });
/// row.actions([button]).context_menu(build).handle(&more)
/// ```
#[derive(Clone, Default)]
pub struct MenuHandle(Rc<RefCell<Option<Opener>>>);

/// What opens a menu: where its state is kept, and how it is built.
type Opener = (Entity<Slot>, Build);

impl MenuHandle {
    /// Opens the menu with its top left corner at `at`, as the pointer would.
    pub fn open_at(&self, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let Some((slot, build)) = self.0.borrow().clone() else {
            return;
        };
        open_at(&slot, &build, Origin::Point(at), false, window, cx);
    }

    /// Opens the menu below `trigger`, the bounds of the button that asks, as a dropdown does:
    /// the left edges together, a small gap between them, above it where the window ends first,
    /// and never out of the window.
    pub fn open_below(&self, trigger: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let Some((slot, build)) = self.0.borrow().clone() else {
            return;
        };
        slot.read(cx).bounds.set(trigger);
        open_at(&slot, &build, Origin::Trigger, false, window, cx);
    }
}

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
            anchor: None,
            handle: None,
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
    anchor: Option<KeyAnchor>,
    handle: Option<MenuHandle>,
}

/// Says where the menu opens when the keyboard asks for it, if it can.
type KeyAnchor = Rc<dyn Fn(&mut Window, &mut App) -> Option<Point<Pixels>>>;

impl<E: InteractiveElement + ParentElement + IntoElement + 'static> ContextMenu<E> {
    /// Lets Shift+F10 and the Menu key open the menu while the element or
    /// something inside it has the focus. `anchor` gives the window position the
    /// menu opens at, such as below the cursor, or `None` to leave the key alone;
    /// it runs just before the menu is built. A menu opened this way has its
    /// first row selected, so the arrow keys, Enter and Escape work at once.
    #[must_use]
    pub fn keyboard_anchor(
        mut self,
        anchor: impl Fn(&mut Window, &mut App) -> Option<Point<Pixels>> + 'static,
    ) -> Self {
        self.anchor = Some(Rc::new(anchor));
        self
    }

    /// Fills `handle`, so that a button can open the menu too.
    #[must_use]
    pub fn handle(mut self, handle: &MenuHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }
}

/// Where the menu of one trigger stands: closed, or open.
#[derive(Default)]
pub(super) struct Slot {
    pub(super) open: Option<Open>,
    /// Where the trigger was last drawn, for menus that open under it.
    pub(super) bounds: Cell<Bounds<Pixels>>,
}

/// What an open menu hangs from.
#[derive(Clone, Copy)]
pub(super) enum Origin {
    /// The pointer, or the point the keyboard names, as a context menu does.
    Point(Point<Pixels>),
    /// The trigger, where it is drawn now, as a dropdown does.
    Trigger,
}

pub(super) struct Open {
    origin: Origin,
    view: Entity<MenuView>,
}

impl Open {
    /// Where the menu goes, with the trigger at `trigger`.
    fn place(&self, trigger: Bounds<Pixels>) -> Place {
        match self.origin {
            Origin::Point(at) => Place::pointer(at),
            Origin::Trigger => Place::dropdown(trigger),
        }
    }
}

impl<E: InteractiveElement + ParentElement + IntoElement + 'static> RenderOnce for ContextMenu<E> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let slot = window.use_keyed_state(self.id, cx, |_, _| Slot::default());
        let overlay = overlay(&slot, window, cx);
        let build = self.build;
        if let Some(handle) = &self.handle {
            *handle.0.borrow_mut() = Some((slot.clone(), build.clone()));
        }
        let key = (self.anchor, slot.clone(), build.clone());
        self.element
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                // The innermost trigger takes the click; the ones around it
                // see it was handled. Other listeners still run.
                if window.default_prevented() {
                    return;
                }
                window.prevent_default();
                open_at(
                    &slot,
                    &build,
                    Origin::Point(event.position),
                    false,
                    window,
                    cx,
                );
            })
            .when_some(key.0, |element, anchor| {
                let (slot, build) = (key.1, key.2);
                element.on_action(move |_: &ShowContextMenu, window, cx| {
                    if let Some(at) = anchor(window, cx) {
                        cx.stop_propagation();
                        open_at(&slot, &build, Origin::Point(at), true, window, cx);
                    }
                })
            })
            .when_some(overlay, ParentElement::child)
    }
}

/// Builds the menu and shows it at `origin` once the click has been handled
/// everywhere, so the focus it returns to is the one the click settled on.
/// A menu opened from the `keyboard` starts with its first row selected.
pub(super) fn open_at(
    slot: &Entity<Slot>,
    build: &Build,
    origin: Origin,
    keyboard: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let menu = build(window, cx);
    if menu.is_empty() {
        return;
    }
    let slot = slot.clone();
    window.defer(cx, move |window, cx| {
        // A tip that is up gives way to the menu, and the next ones start from cold.
        tip::hide(cx);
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
        if keyboard {
            view.update(cx, |view, cx| view.select_first(window, cx));
        }
        slot.update(cx, |slot, cx| {
            slot.open = Some(Open { origin, view });
            cx.notify();
        });
    });
}

/// The open menu of `slot`, if it has one, over a backdrop that takes every click and scroll
/// aimed at what is below, and closes the menu.
pub(super) fn overlay(slot: &Entity<Slot>, window: &Window, cx: &App) -> Option<AnyElement> {
    let slot = slot.read(cx);
    let open = slot.open.as_ref()?;
    let place = open.place(slot.bounds.get());
    Some(overlay_of(
        &open.view,
        place,
        window,
        cx,
        std::convert::identity,
    ))
}

/// [`overlay`] for the menu `view` hung from `place`, with `extend` to give the backdrop more to
/// listen to.
pub(super) fn overlay_of(
    view: &Entity<MenuView>,
    place: Place,
    window: &Window,
    cx: &App,
    extend: impl FnOnce(Div) -> Div,
) -> AnyElement {
    view.read(cx).set_place(place);
    let backdrop = {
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
        extend(backdrop.on_scroll(|_, _, cx| cx.stop_propagation()))
    };
    deferred(
        anchored()
            .position(point(px(0.0), px(0.0)))
            .anchor(Anchor::TopLeft)
            .child(backdrop.child(placed(place).child(crate::occlusion::covering(view.clone())))),
    )
    .with_priority(gpui_kit::base::POPUP_PRIORITY)
    .into_any_element()
}
