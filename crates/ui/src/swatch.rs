//! A small filled dot of one color, which marks a place or a choice with it.
//!
//! The title bar marks the window with one, the recent folders and the list of windows mark
//! theirs, and the picker of the window's accent shows each choice as one.

use gpui_kit::{Div, Hsla, ParentElement as _, Styled as _, div};

use crate::zoom::zoomed;

/// A round dot `side` pixels across at a zoom of one, in `color`.
#[must_use]
pub fn dot(side: f32, color: Hsla) -> Div {
    div()
        .flex_none()
        .size(zoomed(side))
        .rounded_full()
        .bg(color)
}

/// A slot `box_side` pixels across with a dot of `side` pixels centered in it, which keeps a dot
/// in line with the icons of the rows around it.
#[must_use]
pub fn dot_in(box_side: f32, side: f32, color: Hsla) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(zoomed(box_side))
        .child(dot(side, color))
}
