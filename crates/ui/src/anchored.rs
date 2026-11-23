//! Tooltips that stay with their trigger.
//!
//! GPUI keeps a tooltip up as long as the pointer is inside the bounds the
//! trigger had when the tooltip appeared, and shows one that was waiting for
//! its delay even after a click. When the click moves the trigger, as
//! maximizing a panel does, the tooltip is left floating where it was. An
//! anchored tooltip draws nothing once its trigger moved from under the
//! pointer or was pressed.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Bounds, Context, ElementId, Empty, Entity,
    InteractiveElement, IntoElement, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point,
    Render, StatefulInteractiveElement, Styled as _, Window, canvas,
};

/// What a tooltip's trigger builds its tooltip with.
pub(crate) type TooltipBuilder = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// Where the trigger is and whether a press hid its tooltip.
#[derive(Default)]
struct Anchor {
    bounds: Bounds<Pixels>,
    /// Set by a press on the trigger, until the pointer leaves it.
    pressed: bool,
}

impl Anchor {
    /// Whether a tooltip raised with the pointer at `at` still belongs here.
    fn holds(&self, at: Point<Pixels>) -> bool {
        !self.pressed && self.bounds.contains(&at)
    }

    fn press(&mut self, at: Point<Pixels>) {
        if self.bounds.contains(&at) {
            self.pressed = true;
        }
    }

    fn hover(&mut self, at: Point<Pixels>) {
        if !self.bounds.contains(&at) {
            self.pressed = false;
        }
    }
}

/// The tooltip as drawn: `tip` while its trigger holds the pointer.
struct Guarded {
    tip: AnyView,
    anchor: Entity<Anchor>,
    /// Where the pointer was when the tooltip was raised.
    at: Point<Pixels>,
}

impl Render for Guarded {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.anchor.read(cx).holds(self.at) {
            self.tip.clone().into_any_element()
        } else {
            Empty.into_any_element()
        }
    }
}

/// An invisible layer over the trigger that reports its bounds and the
/// pointer's presses and moves.
fn watch(anchor: Entity<Anchor>) -> AnyElement {
    let bounds = anchor.clone();
    canvas(
        move |area, _, cx| bounds.update(cx, |anchor, _| anchor.bounds = area),
        move |_, (), window, _| {
            let presses = anchor.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, _, _, cx| {
                presses.update(cx, |anchor, _| anchor.press(event.position));
            });
            window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| {
                anchor.update(cx, |anchor, _| anchor.hover(event.position));
            });
        },
    )
    .absolute()
    .size_full()
    .into_any_element()
}

/// Gives `element`, which `id` names, the tooltip `build` makes when one is
/// given. The tooltip goes away with a press on the element and when the
/// element moves away from the pointer.
pub(crate) fn anchored<E>(
    element: E,
    id: &ElementId,
    build: Option<TooltipBuilder>,
    window: &mut Window,
    cx: &mut App,
) -> E
where
    E: InteractiveElement + StatefulInteractiveElement + ParentElement,
{
    let Some(build) = build else {
        return element;
    };
    let key = ElementId::NamedChild(Arc::new(id.clone()), "tooltip-anchor".into());
    let anchor = window.use_keyed_state(key, cx, |_, _| Anchor::default());
    let guard = anchor.clone();
    element.child(watch(anchor)).tooltip(move |window, cx| {
        let tip = build(window, cx);
        let at = window.mouse_position();
        cx.new(|_| Guarded {
            tip,
            anchor: guard.clone(),
            at,
        })
        .into()
    })
}

#[cfg(test)]
mod tests {
    use gpui_kit::{point, px, size};

    use super::*;

    fn anchor() -> Anchor {
        Anchor {
            bounds: Bounds::new(point(px(100.0), px(100.0)), size(px(24.0), px(24.0))),
            pressed: false,
        }
    }

    #[test]
    fn a_tooltip_belongs_where_the_pointer_was_raised_over_the_trigger() {
        let anchor = anchor();
        assert!(anchor.holds(point(px(110.0), px(110.0))));
        assert!(!anchor.holds(point(px(300.0), px(110.0))));
    }

    #[test]
    fn a_trigger_that_moved_away_drops_its_tooltip() {
        let mut anchor = anchor();
        let at = point(px(110.0), px(110.0));
        anchor.bounds = Bounds::new(point(px(100.0), px(0.0)), size(px(24.0), px(24.0)));
        assert!(!anchor.holds(at));
    }

    #[test]
    fn a_press_hides_the_tooltip_until_the_pointer_leaves() {
        let mut anchor = anchor();
        let inside = point(px(110.0), px(110.0));
        anchor.press(inside);
        assert!(!anchor.holds(inside));
        anchor.hover(point(px(112.0), px(111.0)));
        assert!(!anchor.holds(inside));
        anchor.hover(point(px(500.0), px(500.0)));
        assert!(anchor.holds(inside));
    }

    #[test]
    fn a_press_elsewhere_leaves_the_tooltip_alone() {
        let mut anchor = anchor();
        anchor.press(point(px(500.0), px(500.0)));
        assert!(anchor.holds(point(px(110.0), px(110.0))));
    }
}
