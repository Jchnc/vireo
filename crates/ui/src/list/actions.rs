//! The buttons a row shows while the pointer is on it.

use gpui_kit::component::StyledExt as _;
use gpui_kit::{
    App, Div, Entity, HitboxBehavior, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, RenderOnce, Stateful, StatefulInteractiveElement as _, StyleRefinement, Styled, Window,
    canvas, div,
};

use crate::form::IconButton;
use crate::zoom::zoomed;

/// Space between two buttons, at a zoom of one.
const GAP: f32 = 2.0;

/// Space between the content of a row and its buttons, at a zoom of one.
const LEAD: f32 = 2.0;

/// The buttons at the end of a row: they stay out of the way until the pointer is on the row
/// they belong to, and then take their own room in it, so the label gives way to them and is
/// cut off with an ellipsis instead of running under them. Whether they are shown is the row's
/// to say, see [`follow_pointer`]: whether the pointer is on the row is not something a style can
/// be asked for while the row is laid out.
///
/// Every button is a [`row`](IconButton::row) button, so the icons and the hit areas are the
/// same in every list. The buttons sit on whatever the row is tinted with, which makes no
/// shade of their own to match.
///
/// ```ignore
/// RowActions::new(shown, inset, [stage, discard])
/// ```
///
/// [`ListRow`](super::ListRow) draws its [`actions`](super::ListRow::actions) with it; a row of
/// another make uses it to behave the same.
#[derive(IntoElement)]
pub struct RowActions {
    shown: bool,
    inset: Pixels,
    buttons: Vec<IconButton>,
}

impl RowActions {
    /// `buttons`, taking their room in the row while `shown`, `inset` from the end of the row as
    /// the padding of the row is: where they wait while they are not shown, so that a frame that
    /// paints them before the layout has made room for them has them where they are once it has.
    pub fn new(shown: bool, inset: Pixels, buttons: impl IntoIterator<Item = IconButton>) -> Self {
        Self {
            shown,
            inset,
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
        tray(self.shown, self.inset).children(self.buttons)
    }
}

/// The element that holds the buttons. It takes no room at all until the row is hovered,
/// which is what lets the label use the whole row at rest.
fn tray(shown: bool, inset: Pixels) -> Stateful<Div> {
    let tray = div()
        .id("row-actions")
        // A click on a button is not a click on the row it is in.
        .on_click(|_, _, cx| cx.stop_propagation())
        .flex()
        .flex_none()
        .items_center()
        .gap(zoomed(GAP))
        .pl(zoomed(LEAD))
        .refine_style(&park(StyleRefinement::default(), inset))
        .invisible();
    if shown {
        tray.refine_style(&take_room(StyleRefinement::default()))
    } else {
        tray
    }
}

/// Where the buttons wait while they are out of the flow of the row: `inset` from its end, as
/// tall as it.
///
/// Whether the row is hovered is not known when it is laid out until the pointer has moved, so
/// a frame can paint the buttons that the layout kept out of the flow, and an element out of the
/// flow with no place of its own is put at the start of the row, over its chevron and its
/// name, where a click on the row would reach a button instead: the one that stages every file
/// of a section, in the Source Control view. At the end of the row it is only where the buttons
/// go anyway, as far from it as the padding of the row keeps them in the flow: from the edge
/// itself they would be painted a few pixels to the right of where the next frame lays them out.
/// [`take_room`] takes the offsets back, which would move the buttons in the flow.
fn park(style: StyleRefinement, inset: Pixels) -> StyleRefinement {
    style.absolute().top_0().bottom_0().right(inset)
}

/// A layer over the row that says, in `shown`, whether the pointer is on it, as of the frame
/// that was just painted, and has a frame laid out again when that changes.
///
/// What a row looks like with the pointer on it takes the room of its buttons, so it has to be
/// known when the row is laid out. A style asking for the group the row is in is not: the state
/// it is laid out by is only brought up to date by a listener of the buttons, which they have
/// once they are painted, and out of sight they are not. A row the pointer had only just come on
/// was laid out as if it had not until the pointer moved again, and a long label ran under the
/// buttons. Nor does anything tell the row when what is under the pointer moves, as a list that
/// is scrolled or loaded does. The layer is painted whatever the row looks like and sees how the
/// frame was hit. It must be a child of the row, which must be positioned.
pub(super) fn follow_pointer(shown: Entity<bool>) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, cx| {
            let hovered = hitbox.is_hovered(window);
            if *shown.read(cx) != hovered {
                let shown = shown.clone();
                // Not while the frame is painted: what draws it again is told after it.
                cx.defer(move |cx| {
                    shown.update(cx, |state, cx| {
                        *state = hovered;
                        cx.notify();
                    });
                });
            }
        },
    )
    .absolute()
    .inset_0()
}

/// What a part of a row that is not shown looks like: out of the flow of the row, so that it
/// takes no room, and out of sight.
///
/// It is never `display: none`. Whether the pointer is on a row is only known for sure once
/// the frame is laid out, so the style the hover gives is not the same when the frame is
/// prepared as when it is painted when what is under the pointer moves in between, such as a
/// list that has just loaded. An element that is `display: none` at one and not at the other
/// is painted without having been prepared, which GPUI does not survive.
pub(super) fn give_way(style: StyleRefinement) -> StyleRefinement {
    style.absolute().invisible()
}

/// As [`give_way`], waiting `inset` from the end of the row, as tall as it, where the part
/// belongs: a frame can be drawn with the pointer elsewhere than the layout had it, and a part
/// out of the flow with no place of its own is put at the start of the row, over its name.
pub(super) fn give_way_at_end(style: StyleRefinement, inset: Pixels) -> StyleRefinement {
    give_way(style).top_0().bottom_0().right(inset)
}

/// What a part of a row looks like once it is shown again: in the flow, taking its room, and not
/// moved from there by the offset it waited at, which a part in the flow is moved by.
pub(super) fn take_room(style: StyleRefinement) -> StyleRefinement {
    style.relative().visible().right_0()
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Position, Visibility, px};

    use super::*;

    #[test]
    fn what_gives_way_leaves_the_flow_and_the_sight_of_the_row() {
        let style = give_way(StyleRefinement::default());
        assert_eq!(style.position, Some(Position::Absolute));
        assert_eq!(style.visibility, Some(Visibility::Hidden));
    }

    #[test]
    fn buttons_out_of_the_flow_wait_at_the_end_of_the_row_not_at_its_start() {
        let style = park(StyleRefinement::default(), px(8.0));
        assert_eq!(style.position, Some(Position::Absolute));
        let zero = Some(px(0.0).into());
        // As far from the end as the padding of the row, where the buttons are in the flow.
        assert_eq!(style.inset.right, Some(px(8.0).into()));
        // Pinned to the top and the bottom, the buttons are centered in the height of the row.
        assert_eq!((style.inset.top, style.inset.bottom), (zero, zero));
        // Nothing pins them to the start, which is where an element with no place of its own
        // is put.
        assert_eq!(style.inset.left, None);
    }

    #[test]
    fn what_gives_way_waits_at_the_end_of_the_row_not_at_its_start() {
        let style = give_way_at_end(StyleRefinement::default(), px(8.0));
        assert_eq!(style.position, Some(Position::Absolute));
        assert_eq!(style.visibility, Some(Visibility::Hidden));
        assert_eq!(style.inset.right, Some(px(8.0).into()));
        let zero = Some(px(0.0).into());
        assert_eq!((style.inset.top, style.inset.bottom), (zero, zero));
        assert_eq!(style.inset.left, None);
    }

    #[test]
    fn what_takes_room_comes_back_into_the_flow_and_sight() {
        let style = take_room(give_way(StyleRefinement::default()));
        assert_eq!(style.position, Some(Position::Relative));
        assert_eq!(style.visibility, Some(Visibility::Visible));
    }

    /// An offset moves a part that is in the flow, so the one it waited at must not outlast it.
    #[test]
    fn what_takes_room_is_not_moved_by_the_offset_it_waited_at() {
        let style = take_room(park(StyleRefinement::default(), px(8.0)));
        assert_eq!(style.inset.right, Some(px(0.0).into()));
    }

    /// The buttons take their room when the row says the pointer is on it, and wait out of the
    /// flow at its end otherwise, whatever a style would say of the pointer.
    #[test]
    fn the_tray_takes_its_room_only_while_the_row_says_the_pointer_is_on_it() {
        let mut shown = tray(true, px(8.0));
        let style = shown.style();
        assert_eq!(style.position, Some(Position::Relative));
        assert_eq!(style.visibility, Some(Visibility::Visible));
        let mut resting = tray(false, px(8.0));
        let style = resting.style();
        assert_eq!(style.position, Some(Position::Absolute));
        assert_eq!(style.visibility, Some(Visibility::Hidden));
    }

    /// A hover that changes `display` is painted without being prepared when the pointer
    /// leaves or enters between the two, which crashed the Testing panel as it loaded.
    #[test]
    fn neither_look_changes_the_display() {
        assert!(give_way(StyleRefinement::default()).display.is_none());
        assert!(take_room(StyleRefinement::default()).display.is_none());
    }
}
