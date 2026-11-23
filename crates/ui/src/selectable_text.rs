//! A run of text that takes part in the window's text selection and opens
//! the links it holds when clicked.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::{TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};
use gpui_kit::{
    App, BorderStyle, Bounds, Corners, CursorStyle, DispatchPhase, Edges, Element, ElementId, Font,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    SharedString, StyledText, Subscription, TextLayout, TextRun, Window, point, px, size,
    transparent_black,
};

/// Opens the target of a clicked link.
pub type OnLink = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// A pointer that moved less than this between press and release clicked.
const CLICK_SLOP: f32 = 4.0;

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
    selection: Hsla,
    link_underline: Option<Hsla>,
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
            selection,
            link_underline: None,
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
    /// Where the left button went down over a link.
    pressed: Cell<Option<Point<Pixels>>>,
    /// Index of the link under the pointer.
    hovered: Cell<Option<usize>>,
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
        for range in &self.pills {
            for pill in pill_boxes(&layout, range.clone()) {
                window.paint_quad(fill(pill, self.pill_color).corner_radii(px(PILL_RADIUS)));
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

        if self.links.is_empty() {
            return;
        }
        let pointer = id.map_or_else(Rc::default, |id| {
            window.with_element_state(id, |state: Option<Rc<Pointer>>, _| {
                let state = state.unwrap_or_default();
                (Rc::clone(&state), state)
            })
        });
        let over = if hitbox.is_hovered(window) {
            Self::link_at(&self.links, &layout, window.mouse_position())
        } else {
            None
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
    /// A press and release in the same spot on a link opens it; a drag
    /// selects text as everywhere else. A pointer that moves onto or off a
    /// link repaints, for the hover underline.
    fn listen(
        &self,
        pointer: &Rc<Pointer>,
        hitbox: &Hitbox,
        layout: TextLayout,
        window: &mut Window,
    ) {
        let down_hitbox = hitbox.clone();
        let down = Rc::clone(pointer);
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
            if phase == DispatchPhase::Capture
                && event.button == MouseButton::Left
                && down_hitbox.is_hovered(window)
            {
                down.pressed.set(Some(event.position));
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
            let Some(start) = up.pressed.take() else {
                return;
            };
            let moved = (event.position.x - start.x).abs().as_f32()
                + (event.position.y - start.y).abs().as_f32();
            if moved <= CLICK_SLOP
                && up_hitbox.is_hovered(window)
                && let Some(index) = Self::link_at(&links, &up_layout, event.position)
            {
                on_link(&links[index].1, window, cx);
            }
        });
        if self.link_underline.is_none() {
            return;
        }
        let move_hitbox = hitbox.clone();
        let links = Rc::clone(&self.links);
        let moved = Rc::clone(pointer);
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let over = if move_hitbox.is_hovered(window) {
                Self::link_at(&links, &layout, event.position)
            } else {
                None
            };
            if moved.hovered.replace(over) != over {
                window.refresh();
            }
        });
    }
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
