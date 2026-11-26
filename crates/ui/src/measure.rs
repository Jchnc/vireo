//! Learning where an element is drawn.
//!
//! A menu opens beside its trigger and a tip beside its own, so both need the trigger's bounds as
//! they are drawn. An invisible layer laid over the trigger reports them; [`cover`] makes sure the
//! layer lies exactly over it. An absolutely positioned child without insets sits where it would
//! have stood in the flow, which in a block is under the content that came before it, so a layer
//! that was only given a size reported bounds shifted down by the height of the button it was
//! meant to measure.

use gpui_kit::{App, IntoElement};
use gpui_kit::{Bounds, Pixels, Styled, Window, canvas};

/// Stretches `layer` over its parent, whatever the parent's layout is.
pub(crate) fn cover<S: Styled>(layer: S) -> S {
    layer.absolute().top_0().left_0().size_full()
}

/// An invisible layer that hands the bounds its parent is drawn at to `record`, each frame.
pub(crate) fn probe(
    record: impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    cover(canvas(
        move |bounds, window, cx| record(bounds, window, cx),
        |_, (), _, _| {},
    ))
}
