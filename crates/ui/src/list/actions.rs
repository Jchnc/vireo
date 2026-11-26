//! The buttons a row shows while the pointer is on it.

use gpui_kit::{
    App, Div, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Stateful,
    StatefulInteractiveElement as _, Styled, Window, div,
};

use crate::form::IconButton;
use crate::zoom::zoomed;

/// Space between two buttons, at a zoom of one.
const GAP: f32 = 2.0;

/// Space between the content of a row and its buttons, at a zoom of one.
const LEAD: f32 = 2.0;

/// The buttons at the end of a row: they stay out of the way until the pointer is on the row
/// they belong to, and then take their own room in it, so the label gives way to them and is
/// cut off with an ellipsis instead of running under them.
///
/// Every button is a [`row`](IconButton::row) button, so the icons and the hit areas are the
/// same in every list. The buttons sit on whatever the row is tinted with, which makes no
/// shade of their own to match.
///
/// ```ignore
/// RowActions::new("vireo-list-row", [stage, discard])
/// ```
///
/// [`ListRow`](super::ListRow) draws its [`actions`](super::ListRow::actions) with it; a row of
/// another make uses it to behave the same.
#[derive(IntoElement)]
pub struct RowActions {
    group: &'static str,
    buttons: Vec<IconButton>,
}

impl RowActions {
    /// `buttons`, shown while the pointer is in the group `group`, which the row names with
    /// `group`.
    pub fn new(group: &'static str, buttons: impl IntoIterator<Item = IconButton>) -> Self {
        Self {
            group,
            buttons: buttons.into_iter().map(IconButton::row).collect(),
        }
    }

    /// Whether there is no button to show.
    pub fn is_empty(&self) -> bool {
        self.buttons.is_empty()
    }
}

impl RenderOnce for RowActions {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        tray(self.group).children(self.buttons)
    }
}

/// The element that holds the buttons. It takes no room at all until the group is hovered,
/// which is what lets the label use the whole row at rest.
fn tray(group: &'static str) -> Stateful<Div> {
    div()
        .id("row-actions")
        // A click on a button is not a click on the row it is in.
        .on_click(|_, _, cx| cx.stop_propagation())
        .flex_none()
        .items_center()
        .gap(zoomed(GAP))
        .pl(zoomed(LEAD))
        .hidden()
        .group_hover(group, Styled::flex)
}
