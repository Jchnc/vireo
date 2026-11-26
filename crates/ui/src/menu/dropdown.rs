//! Opening a menu below a button with the left mouse button, as the arrow of a split button does.

use std::panic::Location;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, RenderOnce,
    Styled, Window, canvas, point, px,
};

use super::Menu;
use super::trigger::{Build, Slot, open_at, overlay};

/// Gap between the button and the menu below it.
const GAP: f32 = 4.0;

/// Gives an element a menu that opens below it on a left click.
pub trait DropdownMenuExt:
    InteractiveElement + ParentElement + IntoElement + Sized + 'static
{
    /// The menu `build` returns, built anew each time the menu opens. The menu's left edge lines
    /// up with the element's.
    ///
    /// The element keeps its id (elements without one share the call site).
    #[track_caller]
    fn dropdown_menu(
        mut self,
        build: impl Fn(&mut Window, &mut App) -> Menu + 'static,
    ) -> DropdownMenu<Self> {
        let id = match self.interactivity().element_id.clone() {
            Some(id) => ElementId::Name(format!("dropdown-menu-{id:?}").into()),
            None => ElementId::CodeLocation(*Location::caller()),
        };
        DropdownMenu {
            id,
            element: self,
            build: Rc::new(build),
        }
    }
}

impl<E: InteractiveElement + ParentElement + IntoElement + 'static> DropdownMenuExt for E {}

/// An element with a dropdown menu, as made by [`DropdownMenuExt::dropdown_menu`].
#[derive(IntoElement)]
pub struct DropdownMenu<E: InteractiveElement + ParentElement + IntoElement + 'static> {
    id: ElementId,
    element: E,
    build: Build,
}

impl<E: InteractiveElement + ParentElement + IntoElement + 'static> RenderOnce for DropdownMenu<E> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let slot = window.use_keyed_state(self.id, cx, |_, _| Slot::default());
        let overlay = slot
            .read(cx)
            .open
            .as_ref()
            .map(|open| overlay(open, window));
        let build = self.build;
        let measured = slot.clone();
        let pressed = slot;
        self.element
            // Measures the element, to open the menu under it.
            .child(
                canvas(
                    move |bounds, _, cx| measured.read(cx).bounds.set(bounds),
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            )
            // The capture phase, which runs before anything inside the element: a focusable
            // child such as a button takes the focus when the press reaches it and marks the
            // press as handled, which would otherwise leave the menu closed.
            .capture_any_mouse_down(move |event, window, cx| {
                if event.button != MouseButton::Left {
                    return;
                }
                // The children that would take the focus leave it where it is.
                window.prevent_default();
                let bounds = pressed.read(cx).bounds.get();
                let at = point(bounds.left(), bounds.bottom() + px(GAP));
                open_at(&pressed, &build, at, false, window, cx);
            })
            .when_some(overlay, ParentElement::child)
    }
}
