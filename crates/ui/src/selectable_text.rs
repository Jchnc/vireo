//! A run of text that takes part in the window's text selection and opens
//! the links it holds when clicked.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::{TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};
use gpui_kit::{
    App, BorderStyle, Bounds, Corners, CursorStyle, DispatchPhase, Edges, Element, ElementId, Font,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels,
    Point, SharedString, StyledText, Subscription, TextLayout, TextRun, Window, point, px, size,
    transparent_black,
};

/// Opens the target of a clicked link.
pub type OnLink = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// The pointer moving onto or off a link, with the link's target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkHover<'a> {
    /// The pointer is over the link.
    Over(&'a str),
    /// The pointer left the link. Texts hand over to each other in either
    /// order, so a listener clears what it shows for this target only.
    Off(&'a str),
}

/// Tells that the pointer moved onto or off a link.
pub type OnLinkHover = Rc<dyn Fn(LinkHover<'_>, &mut Window, &mut App)>;

/// A pointer that stayed within this many pixels between press and release
/// clicked. A hand does not hold still to the pixel.
const CLICK_SLOP: f32 = 6.0;

/// How far the tint of a hovered link reaches past its text on each side.
const TINT_PAD: f32 = 2.0;

/// Corner radius of the tint of a hovered link.
const TINT_RADIUS: f32 = 3.0;

/// How far a pill reaches past its text on each side.
const PILL_PAD: f32 = 3.0;

/// How far a pill stays clear of the top and bottom of its line.
const PILL_INSET: f32 = 1.5;

/// Corner radius of a pill.
const PILL_RADIUS: f32 = 4.0;

/// Styled text that can be selected with the mouse, together with the other
/// selectable text of the window, and whose links open on click.
pub struct SelectableText {
    id: ElementId,
    order: u64,
    text: SharedString,
    styled: StyledText,
    links: Rc<[(Range<usize>, SharedString)]>,
    on_link: OnLink,
    on_link_hover: Option<OnLinkHover>,
    selection: Hsla,
    link_underline: Option<Hsla>,
    /// Color of the background drawn behind a link under the pointer.
    link_tint: Option<Hsla>,
    /// Byte ranges drawn on rounded, padded backgrounds, and their color.
    pills: Vec<Range<usize>>,
    pill_color: Hsla,
}

impl SelectableText {
    /// Text drawn with one run per styled stretch (`runs` must cover all of
    /// `text`). `order` is its place in reading order among the selectable
    /// text of the window, `links` the byte ranges that open their target
    /// through `on_link`, and `selection` the color of the selected part.
    pub fn new(
        id: impl Into<ElementId>,
        order: u64,
        text: SharedString,
        runs: Vec<TextRun>,
        links: Vec<(Range<usize>, SharedString)>,
        on_link: OnLink,
        selection: Hsla,
    ) -> Self {
        Self {
            id: id.into(),
            order,
            styled: StyledText::new(text.clone()).with_runs(runs),
            text,
            links: links.into(),
            on_link,
            on_link_hover: None,
            selection,
            link_underline: None,
            link_tint: None,
            pills: Vec::new(),
            pill_color: transparent_black(),
        }
    }

    /// Text in one `font` and `color`, with no links.
    pub fn plain(
        id: impl Into<ElementId>,
        order: u64,
        text: impl Into<SharedString>,
        font: Font,
        color: Hsla,
        selection: Hsla,
    ) -> Self {
        let text = text.into();
        let run = TextRun {
            len: text.len(),
            font,
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        Self::new(
            id,
            order,
            text,
            vec![run],
            Vec::new(),
            Rc::new(|_, _, _| {}),
            selection,
        )
    }

    /// Draws `ranges` of the text, such as inline code, on rounded
    /// backgrounds of `color` that reach a little past the text. Text runs
    /// cannot pad or round their own background.
    #[must_use]
    pub fn pills(mut self, ranges: Vec<Range<usize>>, color: Hsla) -> Self {
        self.pills = ranges;
        self.pill_color = color;
        self
    }

    /// Underlines a link in `color` while the pointer is over it.
    #[must_use]
    pub fn underline_links_on_hover(mut self, color: Hsla) -> Self {
        self.link_underline = Some(color);
        self
    }

    /// Tints a link, in `color`, while the pointer is over it.
    #[must_use]
    pub fn tint_links_on_hover(mut self, color: Hsla) -> Self {
        self.link_tint = Some(color);
        self
    }

    /// Calls `on_hover` when the pointer moves onto or off a link, such as
    /// to show where the link leads.
    #[must_use]
    pub fn on_link_hover(mut self, on_hover: OnLinkHover) -> Self {
        self.on_link_hover = Some(on_hover);
        self
    }

    fn link_at(
        links: &[(Range<usize>, SharedString)],
        layout: &TextLayout,
        position: Point<Pixels>,
    ) -> Option<usize> {
        let index = layout.index_for_position(position).ok()?;
        links.iter().position(|(range, _)| range.contains(&index))
    }
}

impl IntoElement for SelectableText {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

/// The selection participant of one piece of text, kept between frames.
/// Each piece needs its own: a participant reports one region.
struct Participant {
    handle: TextSelectionHandle,
    // A drag changes the selection without a frame of its own.
    _refresh: Subscription,
}

/// What the pointer is doing over a piece of text, kept between frames.
#[derive(Default)]
struct Pointer {
    /// Where the left button went down over the text, and the link it was on.
    pressed: Cell<Option<(Point<Pixels>, Option<usize>)>>,
    /// Index of the link under the pointer.
    hovered: Cell<Option<usize>>,
}

impl Pointer {
    /// The pointer is over link `over` now. A change repaints, which
    /// refreshes the cursor and the hover look, and tells `on_hover`.
    fn hover(
        &self,
        over: Option<usize>,
        links: &[(Range<usize>, SharedString)],
        on_hover: Option<&OnLinkHover>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let before = self.hovered.replace(over);
        if before == over {
            return;
        }
        window.refresh();
        let Some(on_hover) = on_hover else {
            return;
        };
        let (left, entered) = changed_links(before, over, links);
        if let Some(target) = left {
            on_hover(LinkHover::Off(target), window, cx);
        }
        if let Some(target) = entered {
            on_hover(LinkHover::Over(target), window, cx);
        }
    }
}

/// The targets of the link the pointer left and of the one it came over, among `links`. The text
/// is drawn again with other links under the same element, so an index kept from an earlier frame
/// may name none now; it names nothing then.
fn changed_links(
    before: Option<usize>,
    over: Option<usize>,
    links: &[(Range<usize>, SharedString)],
) -> (Option<&SharedString>, Option<&SharedString>) {
    let target =
        |index: Option<usize>| index.and_then(|index| links.get(index)).map(|link| &link.1);
    (target(before), target(over))
}

impl Element for SelectableText {
    type RequestLayoutState = TextSelectionHandle;
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let handle = window.with_element_state(
            id.expect("selectable text has an id"),
            |state: Option<Participant>, window| {
                let state = state.unwrap_or_else(|| {
                    let handle = TextSelectionHandle::new(self.text.to_string(), cx);
                    let refresh = handle.refresh_window_on_change(window, cx);
                    Participant {
                        handle,
                        _refresh: refresh,
                    }
                });
                (state.handle.clone(), state)
            },
        );
        let (layout, ()) = self.styled.request_layout(id, inspector_id, window, cx);
        (layout, handle)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        handle: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled
            .prepaint(id, inspector_id, bounds, &mut (), window, cx);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let registration = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_document_order(self.order)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(handle, window, cx);
        handle.register(registration, window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        handle: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();
        let projection = handle.update_runs(
            &[
                TextSelectionRun::new(self.text.clone(), layout.clone(), bounds)
                    .with_document_order(self.order),
            ],
            cx,
        );
        // The link under the pointer is looked up before anything is drawn,
        // for the tint behind the text.
        let pointer = (!self.links.is_empty()).then(|| {
            id.map_or_else(Rc::default, |id| {
                window.with_element_state(id, |state: Option<Rc<Pointer>>, _| {
                    let state = state.unwrap_or_default();
                    (Rc::clone(&state), state)
                })
            })
        });
        let over = if pointer.is_some() && hitbox.is_hovered(window) {
            Self::link_at(&self.links, &layout, window.mouse_position())
        } else {
            None
        };
        for range in &self.pills {
            for pill in pill_boxes(&layout, range.clone()) {
                window.paint_quad(fill(pill, self.pill_color).corner_radii(px(PILL_RADIUS)));
            }
        }
        if let Some((color, index)) = self.link_tint.zip(over) {
            for line in range_boxes(&layout, self.links[index].0.clone()) {
                let tint = Bounds::from_corners(
                    point(line.left() - px(TINT_PAD), line.top() + px(PILL_INSET)),
                    point(line.right() + px(TINT_PAD), line.bottom() - px(PILL_INSET)),
                );
                window.paint_quad(fill(tint, color).corner_radii(px(TINT_RADIUS)));
            }
        }
        self.styled
            .paint(id, inspector_id, bounds, &mut (), &mut (), window, cx);
        // Over the text, so inline code backgrounds do not cut the band; an
        // opaque theme color is thinned so the text stays readable.
        let tint = if self.selection.a > 0.5 {
            self.selection.opacity(0.35)
        } else {
            self.selection
        };
        for range in projection.ranges().iter().flatten().cloned() {
            for line in range_boxes(&layout, range) {
                window.paint_quad(fill(line, tint));
            }
        }

        let Some(pointer) = pointer else {
            return;
        };
        if over.is_some() {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }
        if let Some((color, index)) = self.link_underline.zip(over) {
            for line in range_boxes(&layout, self.links[index].0.clone()) {
                let strip = Bounds::new(
                    point(line.left(), line.bottom() - px(2.0)),
                    size(line.size.width, px(1.0)),
                );
                window.paint_quad(fill(strip, color));
            }
        }
        self.listen(&pointer, hitbox, layout, window);
    }
}

impl SelectableText {
    /// A press and release on the same link, in the same spot, opens it; a
    /// drag selects text as everywhere else. A pointer that moves onto or
    /// off a link repaints, so that the cursor and the hover look follow it,
    /// and is reported to the hover listener.
    fn listen(
        &self,
        pointer: &Rc<Pointer>,
        hitbox: &Hitbox,
        layout: TextLayout,
        window: &mut Window,
    ) {
        let down_hitbox = hitbox.clone();
        let down_layout = layout.clone();
        let links = Rc::clone(&self.links);
        let down = Rc::clone(pointer);
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
            if phase == DispatchPhase::Capture
                && event.button == MouseButton::Left
                && down_hitbox.is_hovered(window)
            {
                let link = Self::link_at(&links, &down_layout, event.position);
                down.pressed.set(Some((event.position, link)));
            }
        });
        let up_hitbox = hitbox.clone();
        let links = Rc::clone(&self.links);
        let on_link = Rc::clone(&self.on_link);
        let up = Rc::clone(pointer);
        let up_layout = layout.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                return;
            }
            let Some((start, link)) = up.pressed.take() else {
                return;
            };
            if is_click(start, event.position)
                && up_hitbox.is_hovered(window)
                && let Some(index) = link
                && Self::link_at(&links, &up_layout, event.position) == Some(index)
            {
                on_link(&links[index].1, window, cx);
            }
        });
        let move_hitbox = hitbox.clone();
        let links = Rc::clone(&self.links);
        let on_hover = self.on_link_hover.clone();
        let moved = Rc::clone(pointer);
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let over = if move_hitbox.is_hovered(window) {
                Self::link_at(&links, &layout, event.position)
            } else {
                None
            };
            moved.hover(over, &links, on_hover.as_ref(), window, cx);
        });
        let exit_links = Rc::clone(&self.links);
        let on_hover = self.on_link_hover.clone();
        let exited = Rc::clone(pointer);
        window.on_mouse_event(move |_: &MouseExitEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                exited.hover(None, &exit_links, on_hover.as_ref(), window, cx);
            }
        });
    }
}

/// Whether a press at `start` and a release at `end` make a click rather than
/// the start of a drag.
fn is_click(start: Point<Pixels>, end: Point<Pixels>) -> bool {
    let (dx, dy) = ((end.x - start.x).as_f32(), (end.y - start.y).as_f32());
    dx * dx + dy * dy <= CLICK_SLOP * CLICK_SLOP
}

fn fill(bounds: Bounds<Pixels>, color: Hsla) -> PaintQuad {
    PaintQuad {
        bounds,
        background: color.into(),
        corner_radii: Corners::default(),
        border_widths: Edges::default(),
        border_color: transparent_black(),
        border_style: BorderStyle::default(),
    }
}

/// The backgrounds of a pill over `range`: the boxes of the text, wider by
/// [`PILL_PAD`] at its first and last end and shorter than their lines.
fn pill_boxes(layout: &TextLayout, range: Range<usize>) -> Vec<Bounds<Pixels>> {
    let mut boxes = range_boxes(layout, range);
    let last = boxes.len().saturating_sub(1);
    for (at, line) in boxes.iter_mut().enumerate() {
        let left = if at == 0 { PILL_PAD } else { 0.0 };
        let right = if at == last { PILL_PAD } else { 0.0 };
        *line = Bounds::from_corners(
            point(line.left() - px(left), line.top() + px(PILL_INSET)),
            point(line.right() + px(right), line.bottom() - px(PILL_INSET)),
        );
    }
    boxes
}

/// The boxes covering `range` of `layout`, one per wrapped line.
fn range_boxes(layout: &TextLayout, range: Range<usize>) -> Vec<Bounds<Pixels>> {
    let (Some(start), Some(end)) = (
        layout.position_for_index(range.start),
        layout.position_for_index(range.end),
    ) else {
        return Vec::new();
    };
    let line_height = layout.line_height();
    let bounds = layout.bounds();
    if start.y == end.y {
        return vec![Bounds::from_corners(
            start,
            Point::new(end.x, end.y + line_height),
        )];
    }
    // First line to the right edge, full middle lines, last line to the end.
    let mut boxes = vec![Bounds::from_corners(
        start,
        Point::new(bounds.right(), start.y + line_height),
    )];
    if end.y > start.y + line_height {
        boxes.push(Bounds::from_corners(
            Point::new(bounds.left(), start.y + line_height),
            Point::new(bounds.right(), end.y),
        ));
    }
    boxes.push(Bounds::from_corners(
        Point::new(bounds.left(), end.y),
        Point::new(end.x, end.y + line_height),
    ));
    boxes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_that_is_gone_is_not_looked_up() {
        let link = |text: &str| (0..1, SharedString::from(text.to_owned()));
        let links = [link("a"), link("b")];

        let (left, entered) = changed_links(Some(1), Some(0), &links);
        assert_eq!(
            (left.map(|t| &**t), entered.map(|t| &**t)),
            (Some("b"), Some("a"))
        );

        // The pointer rested on the fifth link, and the text now has two.
        let (left, entered) = changed_links(Some(4), Some(7), &links);
        assert_eq!((left, entered), (None, None));
        assert_eq!(changed_links(None, None, &links), (None, None));
    }

    #[test]
    fn a_hand_that_drifts_a_little_still_clicks() {
        let at = |x: f32, y: f32| point(px(x), px(y));
        assert!(is_click(at(10.0, 10.0), at(10.0, 10.0)));
        assert!(is_click(at(10.0, 10.0), at(13.0, 12.0)));
        assert!(!is_click(at(10.0, 10.0), at(20.0, 10.0)));
        assert!(!is_click(at(10.0, 10.0), at(15.0, 15.0)));
    }
}
