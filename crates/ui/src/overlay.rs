//! Panels that open over the interface: the hover and completion popups of the
//! editor, menus and tips.
//!
//! A web page is a window of the operating system and is drawn above whatever
//! GPUI draws, so a panel that opens over one must tell it what it covers
//! (see [`occlusion`](crate::occlusion)). Every panel that is not a popup
//! of the component library, which reports for itself, is made with
//! [`overlay`], so that none of them has to remember.

use gpui_kit::{Deferred, IntoElement, ParentElement, deferred};

use crate::occlusion;

/// A panel drawn above everything else, placed by `place` (a [`placed`](crate::placement::placed)
/// panel, or an [`anchored`](gpui_kit::anchored) with its position, anchor and offset) and
/// holding `content`. What the panel covers is reported as the page below it is concerned,
/// wherever the placing puts it. Give the layer a priority with [`Deferred::with_priority`]
/// when it has to be over or under another.
pub fn overlay<P>(place: P, content: impl IntoElement) -> Deferred
where
    P: ParentElement + IntoElement,
{
    deferred(place.child(occlusion::covering(content)))
}
