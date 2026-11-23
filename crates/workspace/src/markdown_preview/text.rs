//! A run of preview text that takes part in the window's text selection
//! and opens the links it holds when clicked.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use vireo_ui::gpui::base::{TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};
use vireo_ui::gpui::{
    App, BorderStyle, Bounds, Corners, CursorStyle, DispatchPhase, Edges, Element, ElementId,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId,
    MouseButton, MouseDownEvent, MouseUpEvent, PaintQuad, Pixels, Point, SharedString, StyledText,
    Subscription, TextLayout, TextRun, Window, transparent_black,
};

/// Opens the target of a clicked link.
pub(super) type OnLink = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// A pointer that moved less than this between press and release clicked.
const CLICK_SLOP: f32 = 4.0;

pub(super) struct PreviewText {
    id: ElementId,
    order: u64,
    text: SharedString,
    styled: StyledText,
    links: Rc<[(Range<usize>, SharedString)]>,
    on_link: OnLink,
    selection: Hsla,
}

impl PreviewText {
    pub(super) fn new(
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
        }
    }

    fn link_at(
        links: &[(Range<usize>, SharedString)],
        layout: &TextLayout,
        position: Point<Pixels>,
    ) -> Option<SharedString> {
        let index = layout.index_for_position(position).ok()?;
        links
            .iter()
            .find(|(range, _)| range.contains(&index))
            .map(|(_, url)| url.clone())
    }
}

impl IntoElement for PreviewText {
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

impl Element for PreviewText {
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
            id.expect("preview text has an id"),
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
            paint_selection(&layout, range, tint, window);
        }

        if self.links.is_empty() {
            return;
        }
        if hitbox.is_hovered(window)
            && Self::link_at(&self.links, &layout, window.mouse_position()).is_some()
        {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }
        // A press and release in the same spot on a link opens it; a drag
        // selects text as everywhere else.
        let Some(id) = id else { return };
        let pressed =
            window.with_element_state(id, |state: Option<Rc<Cell<Option<Point<Pixels>>>>>, _| {
                let state = state.unwrap_or_default();
                (Rc::clone(&state), state)
            });
        let down_hitbox = hitbox.clone();
        let down = Rc::clone(&pressed);
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
            if phase == DispatchPhase::Capture
                && event.button == MouseButton::Left
                && down_hitbox.is_hovered(window)
            {
                down.set(Some(event.position));
            }
        });
        let up_hitbox = hitbox.clone();
        let links = Rc::clone(&self.links);
        let on_link = Rc::clone(&self.on_link);
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                return;
            }
            let Some(start) = pressed.take() else { return };
            let moved = (event.position.x - start.x).abs().as_f32()
                + (event.position.y - start.y).abs().as_f32();
            if moved <= CLICK_SLOP
                && up_hitbox.is_hovered(window)
                && let Some(url) = Self::link_at(&links, &layout, event.position)
            {
                on_link(&url, window, cx);
            }
        });
    }
}

/// Fills the selected part of `layout`, one box per wrapped line.
fn paint_selection(layout: &TextLayout, range: Range<usize>, color: Hsla, window: &mut Window) {
    let (Some(start), Some(end)) = (
        layout.position_for_index(range.start),
        layout.position_for_index(range.end),
    ) else {
        return;
    };
    let line_height = layout.line_height();
    let bounds = layout.bounds();
    let quad = |bounds: Bounds<Pixels>| PaintQuad {
        bounds,
        background: color.into(),
        corner_radii: Corners::default(),
        border_widths: Edges::default(),
        border_color: transparent_black(),
        border_style: BorderStyle::default(),
    };
    if start.y == end.y {
        window.paint_quad(quad(Bounds::from_corners(
            start,
            Point::new(end.x, end.y + line_height),
        )));
        return;
    }
    // First line to the right edge, full middle lines, last line to the end.
    window.paint_quad(quad(Bounds::from_corners(
        start,
        Point::new(bounds.right(), start.y + line_height),
    )));
    if end.y > start.y + line_height {
        window.paint_quad(quad(Bounds::from_corners(
            Point::new(bounds.left(), start.y + line_height),
            Point::new(bounds.right(), end.y),
        )));
    }
    window.paint_quad(quad(Bounds::from_corners(
        Point::new(bounds.left(), end.y),
        Point::new(end.x, end.y + line_height),
    )));
}
