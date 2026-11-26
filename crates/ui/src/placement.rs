//! Where a panel that opens over the interface goes: menus and tips.
//!
//! Every such panel is hung from something, the control that opened it or the pointer, and has
//! the same manners. It opens below, leaving a small gap, with its edge on the trigger's; where
//! the window ends first it opens above instead, or on the other side of the trigger's edge, and
//! when neither side has room it slides back into the window, which it never leaves. A submenu
//! opens beside its row, on the side with room. [`fit`] is the arithmetic of it, on plain
//! numbers in the pixels of the window, so that it holds at any zoom: the callers hand it
//! gaps and margins that are already zoomed. [`Placed`] is the element that does it with the
//! size the panel was laid out at, and [`Place::tallest`] tells a panel how high it may grow
//! before it has to scroll, which is the room on the side it will take.

use gpui_kit::{
    AnyElement, App, Bounds, Display, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ParentElement, Pixels, Point, Position, Style, Window, point, px,
};

use crate::zoom::zoomed;

/// Gap between a trigger and the panel that opens below it.
const GAP: f32 = 4.0;
/// Room kept between a panel and the edge of the window.
const MARGIN: f32 = 8.0;
/// The least height a menu is squeezed to before it would rather cover its trigger.
const FLOOR: f32 = 120.0;

/// A rectangle of the window, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Rect {
    /// The rectangle with this top left corner and size.
    pub fn new(left: f32, top: f32, width: f32, height: f32) -> Self {
        Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    fn of(bounds: Bounds<Pixels>) -> Self {
        Self {
            left: bounds.left().as_f32(),
            top: bounds.top().as_f32(),
            right: bounds.right().as_f32(),
            bottom: bounds.bottom().as_f32(),
        }
    }

    fn center(self) -> f32 {
        f32::midpoint(self.left, self.right)
    }
}

/// How a panel lines up with its trigger along the trigger's edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// Left edges together, as a menu under its button.
    Start,
    /// Centers together, as a tip.
    Center,
}

/// Which way a panel hangs from its trigger.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Under the trigger, or over it when there is no room below.
    Below(Align),
    /// Beside the trigger, as a submenu is. `across` is how far it is from the trigger's edge
    /// (negative to overlap it) and `up` how far its top is above the trigger's.
    Beside {
        /// Distance from the trigger's edge.
        across: f32,
        /// How far above the trigger's top the panel starts.
        up: f32,
    },
}

/// What a panel hangs from, and how, in pixels of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
    /// The trigger: a control, a row, or the pointer as a rectangle without size.
    pub target: Rect,
    /// How the panel hangs from it.
    pub kind: Kind,
    /// Empty space between the trigger and the panel across the way it hangs.
    pub gap: f32,
    /// Room the panel keeps from the window's edge.
    pub margin: f32,
    /// The least a panel is squeezed to, which keeps a menu from becoming a sliver.
    pub floor: f32,
}

/// The room a panel has below and above the trigger, within the margins.
fn rooms(spec: &Spec, view_height: f32) -> (f32, f32) {
    let below = view_height - spec.target.bottom - spec.gap - spec.margin;
    let above = spec.target.top - spec.gap - spec.margin;
    (below, above)
}

/// The tallest a panel may be where it opens: the room on the side with more of it, so that one
/// that is too tall for below goes above rather than covering its trigger. A panel that has to
/// be taller than either side scrolls inside the room.
pub fn tallest(spec: &Spec, view_height: f32) -> f32 {
    let cap = (view_height - 2.0 * spec.margin).max(0.0);
    match spec.kind {
        Kind::Beside { .. } => cap,
        Kind::Below(_) => {
            let (below, above) = rooms(spec, view_height);
            below.max(above).clamp(spec.floor.min(cap), cap)
        }
    }
}

/// The top left corner of a panel of `width` by `height` hung from `spec` in a window of
/// `view_width` by `view_height`.
pub fn fit(spec: &Spec, width: f32, height: f32, view: (f32, f32)) -> (f32, f32) {
    let (view_width, view_height) = view;
    let Spec {
        target,
        kind,
        gap,
        margin,
        ..
    } = *spec;
    let slide_x = |x: f32| x.min(view_width - margin - width).max(margin);
    let slide_y = |y: f32| y.min(view_height - margin - height).max(margin);
    match kind {
        Kind::Below(align) => {
            let wanted = match align {
                Align::Start => target.left,
                Align::Center => target.center() - width / 2.0,
            };
            let fits = |x: f32| x >= margin && x + width <= view_width - margin;
            let x = if fits(wanted) {
                wanted
            } else if align == Align::Start && fits(target.right - width) {
                // Against the other edge of the trigger, as a dropdown at the end of a bar does.
                target.right - width
            } else {
                slide_x(wanted)
            };
            let (below, above) = rooms(spec, view_height);
            let y = if height <= below {
                target.bottom + gap
            } else if height <= above || above > below {
                slide_y(target.top - gap - height)
            } else {
                slide_y(target.bottom + gap)
            };
            (x, y)
        }
        Kind::Beside { across, up } => {
            let right = target.right + across;
            let left = target.left - across - width;
            let (room_right, room_left) =
                (view_width - margin - right, target.left - across - margin);
            let x = if width <= room_right {
                right
            } else if width <= room_left || room_left > room_right {
                slide_x(left)
            } else {
                slide_x(right)
            };
            (x, slide_y(target.top - up))
        }
    }
}

/// Where a panel hangs from, in the window and at the zoom now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place(Spec);

impl Place {
    /// Below `trigger`, its left edge on the trigger's: a dropdown menu.
    pub fn dropdown(trigger: Bounds<Pixels>) -> Self {
        Self::below(Rect::of(trigger), Align::Start, GAP)
    }

    /// At `pointer`, which is the corner of the menu: a context menu. It goes to the other side
    /// of the pointer where it would leave the window.
    pub fn pointer(pointer: Point<Pixels>) -> Self {
        let at = Rect::new(pointer.x.as_f32(), pointer.y.as_f32(), 0.0, 0.0);
        Self::below(at, Align::Start, 0.0)
    }

    /// Below `trigger`, centered on it, a little further off than a menu: a tip.
    pub fn centered(trigger: Bounds<Pixels>, gap: f32) -> Self {
        Self::below(Rect::of(trigger), Align::Center, gap)
    }

    /// Beside `row`, level with it: a submenu. It sits `across` from the row's edge, which is
    /// negative to overlap it, and starts `up` above the row.
    pub fn beside(row: Bounds<Pixels>, across: f32, up: f32) -> Self {
        Self(Spec {
            target: Rect::of(row),
            kind: Kind::Beside { across, up },
            gap: 0.0,
            margin: zoomed(MARGIN).as_f32(),
            floor: zoomed(FLOOR).as_f32(),
        })
    }

    /// `gap` is in pixels at a zoom of one.
    fn below(target: Rect, align: Align, gap: f32) -> Self {
        Self(Spec {
            target,
            kind: Kind::Below(align),
            gap: zoomed(gap).as_f32(),
            margin: zoomed(MARGIN).as_f32(),
            floor: zoomed(FLOOR).as_f32(),
        })
    }

    /// The tallest a panel may grow here before it scrolls.
    pub fn tallest(self, view_height: Pixels) -> Pixels {
        px(tallest(&self.0, view_height.as_f32()))
    }
}

/// A panel hung from a [`Place`]: it is laid out at its own size, then put where [`fit`] says,
/// which is only known once the size is. Wrap it in [`overlay`](crate::overlay::overlay) to draw
/// it above everything else.
pub struct Placed {
    place: Place,
    children: Vec<AnyElement>,
}

/// A panel hung from `place`.
pub fn placed(place: Place) -> Placed {
    Placed {
        place,
        children: Vec::new(),
    }
}

impl ParentElement for Placed {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl IntoElement for Placed {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Placed {
    type RequestLayoutState = Vec<LayoutId>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let children: Vec<_> = self
            .children
            .iter_mut()
            .map(|child| child.request_layout(window, cx))
            .collect();
        let style = Style {
            position: Position::Absolute,
            display: Display::Flex,
            ..Style::default()
        };
        let id = window.request_layout(style, children.iter().copied(), cx);
        (id, children)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        children: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(extent) = children
            .iter()
            .map(|id| window.layout_bounds(*id))
            .reduce(|all, next| all.union(&next))
        else {
            return;
        };
        let view = window.viewport_size();
        let (x, y) = fit(
            &self.place.0,
            extent.size.width.as_f32(),
            extent.size.height.as_f32(),
            (view.width.as_f32(), view.height.as_f32()),
        );
        let shift = point(px(x), px(y)) - bounds.origin;
        let shift = point(shift.x.round(), shift.y.round());
        window.with_element_offset(shift, |window| {
            for child in &mut self.children {
                child.prepaint(window, cx);
            }
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        (): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for child in &mut self.children {
            child.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: (f32, f32) = (800.0, 600.0);

    fn spec(target: Rect, kind: Kind) -> Spec {
        Spec {
            target,
            kind,
            gap: 4.0,
            margin: 8.0,
            floor: 120.0,
        }
    }

    fn button(left: f32, top: f32) -> Rect {
        Rect::new(left, top, 80.0, 24.0)
    }

    #[test]
    fn a_dropdown_opens_below_its_trigger_with_a_gap_and_its_left_edge() {
        let spec = spec(button(100.0, 100.0), Kind::Below(Align::Start));
        assert_eq!(fit(&spec, 220.0, 200.0, VIEW), (100.0, 128.0));
    }

    #[test]
    fn a_dropdown_that_does_not_fit_below_goes_above() {
        let spec = spec(button(100.0, 500.0), Kind::Below(Align::Start));
        // 200 tall does not fit in the 64 px under the button, but fits in the 488 above it.
        assert_eq!(fit(&spec, 220.0, 200.0, VIEW), (100.0, 296.0));
    }

    #[test]
    fn a_dropdown_slides_back_when_neither_side_has_room() {
        let spec = spec(button(100.0, 300.0), Kind::Below(Align::Start));
        // 580 is the tallest a menu may be in this window; below has 264 and above 288, so it
        // takes the side with more room, slid to sit within the margins.
        assert_eq!(fit(&spec, 220.0, 580.0, VIEW), (100.0, 8.0));
        // With more room below, it slides up from there instead.
        let high = self::spec(button(100.0, 100.0), Kind::Below(Align::Start));
        assert_eq!(fit(&high, 220.0, 580.0, VIEW).1, 12.0);
    }

    #[test]
    fn a_dropdown_at_the_end_of_a_bar_lines_up_with_the_other_edge() {
        // 100 wide at x 700 would run to 920 in an 800 window; its right edge goes to the
        // trigger's instead.
        let spec = spec(
            Rect::new(700.0, 100.0, 60.0, 24.0),
            Kind::Below(Align::Start),
        );
        assert_eq!(fit(&spec, 220.0, 100.0, VIEW).0, 540.0);
    }

    #[test]
    fn a_panel_wider_than_the_room_slides_inside_the_margins() {
        let spec = spec(
            Rect::new(10.0, 100.0, 30.0, 24.0),
            Kind::Below(Align::Start),
        );
        assert_eq!(fit(&spec, 300.0, 100.0, (200.0, 600.0)).0, 8.0);
        let spec = self::spec(
            Rect::new(150.0, 100.0, 30.0, 24.0),
            Kind::Below(Align::Start),
        );
        // Wider than the window, it keeps its left edge in view.
        assert_eq!(fit(&spec, 400.0, 100.0, (200.0, 600.0)).0, 8.0);
    }

    #[test]
    fn a_tip_is_centered_and_stays_in_the_window() {
        let spec = spec(
            Rect::new(300.0, 100.0, 24.0, 24.0),
            Kind::Below(Align::Center),
        );
        // 100 wide, centered on 312.
        assert_eq!(fit(&spec, 100.0, 22.0, VIEW), (262.0, 128.0));
        let edge = self::spec(
            Rect::new(0.0, 100.0, 24.0, 24.0),
            Kind::Below(Align::Center),
        );
        assert_eq!(fit(&edge, 100.0, 22.0, VIEW).0, 8.0);
        let far = self::spec(
            Rect::new(776.0, 100.0, 24.0, 24.0),
            Kind::Below(Align::Center),
        );
        assert_eq!(fit(&far, 100.0, 22.0, VIEW).0, 692.0);
    }

    #[test]
    fn a_tip_at_the_bottom_flips_over_its_trigger_and_never_covers_it() {
        let spec = spec(
            Rect::new(300.0, 570.0, 24.0, 24.0),
            Kind::Below(Align::Center),
        );
        let (_, y) = fit(&spec, 100.0, 22.0, VIEW);
        assert_eq!(y, 544.0);
        assert!(y + 22.0 <= 570.0);
    }

    #[test]
    fn a_context_menu_opens_at_the_pointer_and_turns_back_at_the_edges() {
        let pointer = |x: f32, y: f32| Spec {
            gap: 0.0,
            ..spec(Rect::new(x, y, 0.0, 0.0), Kind::Below(Align::Start))
        };
        assert_eq!(
            fit(&pointer(100.0, 100.0), 200.0, 300.0, VIEW),
            (100.0, 100.0)
        );
        // Near the right edge the menu's right edge is at the pointer.
        assert_eq!(fit(&pointer(700.0, 100.0), 200.0, 300.0, VIEW).0, 500.0);
        // Near the bottom its bottom edge is.
        assert_eq!(fit(&pointer(100.0, 500.0), 200.0, 300.0, VIEW).1, 200.0);
    }

    #[test]
    fn a_submenu_opens_beside_its_row_on_the_side_with_room() {
        let row = Rect::new(100.0, 200.0, 220.0, 26.0);
        let beside = Kind::Beside {
            across: 4.0,
            up: 6.0,
        };
        let spec = spec(row, beside);
        // Right of the row, 4 px past its edge, 6 px above its top.
        assert_eq!(fit(&spec, 220.0, 100.0, VIEW), (324.0, 194.0));
        // With no room to the right, it opens on the left.
        let near_edge = self::spec(Rect::new(560.0, 200.0, 220.0, 26.0), beside);
        assert_eq!(fit(&near_edge, 220.0, 100.0, VIEW).0, 336.0);
        // With room on neither side it goes to the side with more, slid inside the window.
        let wide = self::spec(Rect::new(20.0, 200.0, 740.0, 26.0), beside);
        assert_eq!(fit(&wide, 220.0, 100.0, VIEW).0, 572.0);
    }

    #[test]
    fn a_submenu_slides_up_when_it_would_run_past_the_bottom() {
        let row = Rect::new(100.0, 500.0, 220.0, 26.0);
        let spec = spec(
            row,
            Kind::Beside {
                across: 4.0,
                up: 6.0,
            },
        );
        assert_eq!(fit(&spec, 220.0, 300.0, VIEW).1, 292.0);
    }

    #[test]
    fn a_menu_may_be_as_tall_as_the_room_on_its_better_side() {
        let low = spec(button(100.0, 500.0), Kind::Below(Align::Start));
        // Below has 64 and above 488.
        assert_eq!(tallest(&low, 600.0), 488.0);
        let high = spec(button(100.0, 20.0), Kind::Below(Align::Start));
        // Below has 600 - 44 - 4 - 8 = 544.
        assert_eq!(tallest(&high, 600.0), 544.0);
    }

    #[test]
    fn a_menu_is_never_taller_than_the_window_nor_a_sliver() {
        let middle = spec(button(100.0, 300.0), Kind::Below(Align::Start));
        assert_eq!(tallest(&middle, 600.0), 288.0);
        // A short window: the cap of the window's height less the margins.
        assert_eq!(tallest(&middle, 200.0), 184.0);
        // Both sides squeezed: the floor holds.
        let tight = spec(button(100.0, 100.0), Kind::Below(Align::Start));
        assert_eq!(tallest(&tight, 200.0), 120.0);
        // A submenu has the window.
        let row = spec(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Kind::Beside {
                across: 0.0,
                up: 0.0,
            },
        );
        assert_eq!(tallest(&row, 600.0), 584.0);
    }

    #[test]
    fn placing_is_the_same_at_any_zoom() {
        // Everything the placing reads is in pixels of the window, zoomed by the caller, so
        // scaling it all scales the answer.
        let at = |k: f32| {
            let spec = Spec {
                target: Rect::new(700.0 * k, 520.0 * k, 60.0 * k, 24.0 * k),
                kind: Kind::Below(Align::Start),
                gap: 4.0 * k,
                margin: 8.0 * k,
                floor: 120.0 * k,
            };
            let (x, y) = fit(&spec, 220.0 * k, 200.0 * k, (800.0 * k, 600.0 * k));
            (x / k, y / k, tallest(&spec, 600.0 * k) / k)
        };
        let base = at(1.0);
        for k in [0.5, 1.5, 2.0] {
            let scaled = at(k);
            assert!((scaled.0 - base.0).abs() < 1e-3);
            assert!((scaled.1 - base.1).abs() < 1e-3);
            assert!((scaled.2 - base.2).abs() < 1e-3);
        }
    }
}
