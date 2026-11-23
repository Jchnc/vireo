//! The scrollbar of popups.

use gpui_kit::base::{Scrollbar, ScrollbarMode};
use gpui_kit::{Div, ElementId, ParentElement as _, ScrollHandle, Styled as _, div};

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
