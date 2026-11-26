//! The scrollbars: the one every panel's list wears, and the one of popups.

use gpui_kit::base::{Scrollbar, ScrollbarMode};
use gpui_kit::component::Theme;
use gpui_kit::component::scroll::{ScrollableElement as _, ScrollbarHandle};
use gpui_kit::{
    App, Div, ElementId, Global, IntoElement, ParentElement as _, Pixels, ScrollHandle, Styled,
    div, px,
};

/// How much of the right edge of a scrolling area its scrollbar takes at
/// most: the thumb at its widest, under the pointer, and the space it keeps
/// from the edge. Content that fills the area, as the right-aligned counts
/// and badges of a row do, ends this far short of the edge so that the thumb
/// never lies over it; the rows of a list do with the padding of the list
/// and of the row, which is why [`scrolled`] keeps no room of its own.
pub const SCROLLBAR_GUTTER: Pixels = px(8.0);

/// Keeps the right edge of a scrolling area clear for its scrollbar, for
/// the areas that read as running text or a page, where the thumb over the
/// content would be in the way, and that have no padding of their own there.
pub trait ScrollGutter: Styled + Sized {
    /// Keeps the right edge of the area, where its scrollbar is, free of
    /// content.
    #[must_use]
    fn scroll_gutter(self) -> Self {
        self.pr(SCROLLBAR_GUTTER)
    }
}

impl<T: Styled> ScrollGutter for T {}

/// `content` with the standard scrollbar laid over its right edge, as an
/// overlay: a slim thumb that shows while the pointer is over the area or it
/// scrolls, and widens when the pointer comes to it. The content is a
/// scrolling list or area, sized to fill, whose scroll position `handle`
/// tracks; the result fills its parent, and `min_h_0` lets it shrink inside
/// a column. Sizing it differently is a matter of styling the result.
///
/// No room is kept for the bar, so rows and their hover tint run the whole
/// width, and nothing moves as the bar comes and goes. What the rows show at
/// their right end (counts, badges, status letters, buttons) has to end
/// [`SCROLLBAR_GUTTER`] short of the edge, which the padding of a list and
/// of a `ListRow` does; running text without such padding
/// takes [`ScrollGutter::scroll_gutter`] itself.
///
/// ```ignore
/// scrolled(uniform_list("rows", count, render).track_scroll(&self.scroll).size_full().px_1(), &self.scroll)
/// ```
pub fn scrolled<H: ScrollbarHandle + Clone>(content: impl IntoElement, handle: &H) -> Div {
    div()
        .relative()
        .size_full()
        .min_h_0()
        .child(content)
        .vertical_scrollbar(handle)
}

/// The right padding that text scrolling in a popup takes to keep clear of
/// the scrollbar [`popup_scrollbar`] lays over it: the gutter while there is
/// more than shows, none while it all fits, so that a short tip is not
/// padded for a bar it does not have. It follows the last layout of
/// `handle`, so the text is set in at the frame after the bar appears.
pub fn popup_gutter(handle: &ScrollHandle) -> Pixels {
    if handle.max_offset().y > px(0.5) {
        SCROLLBAR_GUTTER
    } else {
        px(0.0)
    }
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

/// What the scrollbars were last told to do, so that applying the same
/// choice again leaves the windows alone.
struct AlwaysShown(bool);

impl Global for AlwaysShown {}

/// Chooses when every scrollbar made by [`scrolled`] shows: `always` keeps
/// them in view, otherwise they follow the system, which on Windows reveals
/// them while the pointer is over the area or it scrolls.
pub fn show_scrollbars_always(always: bool, cx: &mut App) {
    if cx
        .try_global::<AlwaysShown>()
        .is_some_and(|last| last.0 == always)
    {
        return;
    }
    cx.set_global(AlwaysShown(always));
    if always {
        Theme::set_scrollbar_mode(ScrollbarMode::Always, cx);
    } else {
        Theme::sync_scrollbar_appearance(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_popup_that_fits_keeps_no_gutter() {
        assert_eq!(popup_gutter(&ScrollHandle::new()), px(0.0));
    }

    #[test]
    fn the_gutter_holds_the_thumb_when_it_is_widest() {
        // The thumb is 6 px wide under the pointer, 2 px in from the edge.
        assert!(SCROLLBAR_GUTTER >= px(6.0 + 2.0));
    }

    #[test]
    fn rows_clear_the_scrollbar_without_a_gutter() {
        // A list's own padding and a row's inset keep what a row shows at
        // its end from the thumb.
        let list_padding = 4.0;
        let row_inset = crate::form::FieldSize::Small.inset();
        assert!(px(list_padding + row_inset) >= SCROLLBAR_GUTTER);
    }
}
