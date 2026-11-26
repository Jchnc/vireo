//! Small drawings of an element's settings, for the buttons that change them: a line of the width
//! it would have, a shape with the fill it would get, an arrow with the head it would end in.
//! They are painted the way the canvas paints, so a button shows what it will do.

use vireo_scratchpad::Element;
use vireo_ui::gpui::{IntoElement, Styled as _, canvas};
use vireo_ui::zoom::zoomed;

use super::{Frame, Tessellations};

/// A sample `element`, made in a box of `width` by `height` canvas units at the origin, painted
/// in a box that is as big as that at the interface's zoom.
pub(in crate::scratchpad) fn glyph(element: Element, width: f32, height: f32) -> impl IntoElement {
    let zoom = zoomed(1.0).as_f32();
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            let frame = Frame {
                origin: bounds.origin,
                zoom,
                top_left: [0.0, 0.0],
            };
            Tessellations::paint_once(window, cx, &element, frame);
        },
    )
    .w(zoomed(width))
    .h(zoomed(height))
    .flex_none()
}
