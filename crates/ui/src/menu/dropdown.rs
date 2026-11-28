//! Opening a menu below a button with the left mouse button, as the arrow of a split button does.

use std::cell::Cell;
use std::panic::Location;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, RenderOnce, Window,
};

use super::Menu;
use super::trigger::{Build, Origin, Slot, open_at, overlay};
use crate::measure::probe;

/// Gives an element a menu that opens below it on a left click: left edges together, a small gap
/// between them, above it where the window ends first, and never out of the window.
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
            opened: None,
        }
    }
}

impl<E: InteractiveElement + ParentElement + IntoElement + 'static> DropdownMenuExt for E {}

/// Whether the menu of a dropdown is open, for the trigger to show it.
///
/// Make one, hand a clone to the trigger and the other to [`DropdownMenu::opened`]; the dropdown
/// sets it each time it is drawn, before the trigger inside it is, so the trigger reads it as it
/// is drawn and the two never disagree. A button that takes one shows itself pressed while its
/// menu is open, as the title of a menu bar does.
///
/// ```ignore
/// let open = Opened::default();
/// div()
///     .child(IconButton::new("more", IconName::Ellipsis).opened(&open))
///     .dropdown_menu(build)
///     .opened(&open)
/// ```
#[derive(Clone, Debug, Default)]
pub struct Opened(Rc<Cell<bool>>);

impl Opened {
    /// Whether the menu is open, as of the last time its dropdown was drawn.
    pub fn get(&self) -> bool {
        self.0.get()
    }
}

/// An element with a dropdown menu, as made by [`DropdownMenuExt::dropdown_menu`].
#[derive(IntoElement)]
pub struct DropdownMenu<E: InteractiveElement + ParentElement + IntoElement + 'static> {
    id: ElementId,
    element: E,
    build: Build,
    opened: Option<Opened>,
}

impl<E: InteractiveElement + ParentElement + IntoElement + 'static> DropdownMenu<E> {
    /// Tells `opened` whether the menu is open, for the trigger that shares it.
    #[must_use]
    pub fn opened(mut self, opened: &Opened) -> Self {
        self.opened = Some(opened.clone());
        self
    }
}

impl<E: InteractiveElement + ParentElement + IntoElement + 'static> RenderOnce for DropdownMenu<E> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let slot = window.use_keyed_state(self.id, cx, |_, _| Slot::default());
        let overlay = overlay(&slot, window, cx);
        if let Some(opened) = &self.opened {
            opened.0.set(overlay.is_some());
        }
        let build = self.build;
        let measured = slot.clone();
        let pressed = slot;
        self.element
            // Measures the element, to open the menu under it.
            .child(probe(move |bounds, _, cx| {
                measured.read(cx).bounds.set(bounds);
            }))
            // The capture phase, which runs before anything inside the element: a focusable
            // child such as a button takes the focus when the press reaches it and marks the
            // press as handled, which would otherwise leave the menu closed.
            .capture_any_mouse_down(move |event, window, cx| {
                if event.button != MouseButton::Left {
                    return;
                }
                // The children that would take the focus leave it where it is.
                window.prevent_default();
                open_at(&pressed, &build, Origin::Trigger, false, window, cx);
            })
            .when_some(overlay, ParentElement::child)
    }
}
