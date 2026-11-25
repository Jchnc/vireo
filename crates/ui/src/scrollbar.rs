//! The scrollbars: the one every panel's list wears, and the one of popups.

use gpui_kit::base::{Scrollbar, ScrollbarMode};
use gpui_kit::component::scroll::{ScrollableElement as _, ScrollbarHandle};
use gpui_kit::{Div, ElementId, IntoElement, ParentElement as _, ScrollHandle, Styled as _, div};

/// `content` with the standard scrollbar laid over its right edge: a slim
/// thumb that shows while the pointer is over the area or it scrolls. The
/// content is a scrolling list or area, sized to fill, whose scroll position
/// `handle` tracks; the result fills its parent, and `min_h_0` lets it shrink
/// inside a column. Sizing it differently is a matter of styling the result.
///
/// ```ignore
/// scrolled(uniform_list("rows", count, render).track_scroll(&self.scroll).size_full(), &self.scroll)
/// ```
pub fn scrolled<H: ScrollbarHandle + Clone>(content: impl IntoElement, handle: &H) -> Div {
    div()
        .relative()
        .size_full()
        .min_h_0()
        .child(content)
        .vertical_scrollbar(handle)
}

/// A thin vertical scrollbar laid over the container it is a child of, which
/// must be positioned and whose scroll area `handle` tracks. Unlike the usual
/// ones it stays in view while there is more to scroll, so that a popup with
/// a long text shows that it has more.
pub fn popup_scrollbar(id: impl Into<ElementId>, handle: &ScrollHandle) -> Div {
    div().absolute().inset_0().child(
        Scrollbar::vertical(handle)
            .id(id)
            .mode(ScrollbarMode::Always)
            .viewport_from_layout(),
    )
}
