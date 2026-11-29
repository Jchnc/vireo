//! How the name of a variable or of a watched expression, its value and its type share a row.
//!
//! The value is what one looks at a debugger for, so it keeps the room and the name gives way:
//! a name as short as a few words never does, and a long one shrinks, with an ellipsis, down to a
//! floor that still tells which it is. The type is shown only when all of the row fits beside it,
//! as a type cut to its first letters and an ellipsis tells nothing. Which of that is needed
//! depends on the room of the row; the flex rules do the shrinking, and what is worked out here
//! is what they are given: how far a name may shrink, whether the type is drawn, and whether the
//! text is long enough to be worth a tip.

/// The narrowest a name that is longer than this is shrunk to, in pixels at a zoom of one: about
/// ten letters, enough to tell `request.headers` from `request.body`.
pub(super) const NAME_FLOOR: f32 = 76.0;

/// How much more than the value (whose weight is one) a long name is shrunk when the two do
/// not fit: it gives up nearly all of what is missing before the value gives any. The weights
/// have to add up to more than one, or a flex row only shrinks by a part of what is missing.
pub(super) const NAME_SHRINK: f32 = 24.0;

/// A value longer than this, in pixels at a zoom of one, may not fit a narrow view, so it has a
/// tip with all of it.
const VALUE_TIP: f32 = 160.0;

/// What a row spends besides its text, in pixels at a zoom of one: the room around the rows, the
/// chevron with its gap, the gaps between the name, the value and the type, and a margin for
/// the scrollbar.
const ROW_CHROME: f32 = 8.0 + 6.0 + 6.0 + 14.0 + 6.0 + 6.0 + 6.0 + 10.0;

/// What the buttons that show on a row take, in pixels at a zoom of one, which a value that is
/// cut leaves free so that the row does not change when the pointer comes onto it.
const ACTIONS: f32 = 54.0;

/// The gap between the name and the value, in pixels at a zoom of one.
const NAME_GAP: f32 = 6.0;

/// The widths of the texts of a row, as they are drawn at the zoom now, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Widths {
    pub name: f32,
    pub value: f32,
    /// The type, when the row has one.
    pub type_name: Option<f32>,
    /// How wide the view of the rows is.
    pub view: f32,
    /// How far in from the edge of the view the row's content starts, which grows with its depth.
    pub indent: f32,
}

/// What the rules of a row's layout are given for one name and value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Fit {
    /// The width below which the name is not shrunk: all of it when it is short.
    pub name_min: f32,
    /// The width below which the value is not shrunk: all of it, unless the room that the name
    /// leaves at its floor is less.
    pub value_min: f32,
    /// Whether the type is drawn at the end of the row.
    pub type_shown: bool,
    /// Whether the row has a tip with the whole name and value, and the type if it is not drawn.
    pub tipped: bool,
}

impl Fit {
    /// The fit of a row with these `widths`, where `zoom` is how many pixels a pixel of the
    /// interface is, and `clipped` tells that the value is cut to its first line.
    pub(super) fn of(widths: Widths, zoom: f32, clipped: bool) -> Self {
        let floor = NAME_FLOOR * zoom;
        let room = widths.view - widths.indent - ROW_CHROME * zoom;
        let type_shown = widths
            .type_name
            .is_some_and(|type_name| widths.name + widths.value + type_name <= room);
        let type_hidden = widths.type_name.is_some() && !type_shown;
        let name_min = widths.name.min(floor);
        let for_value = room - (ACTIONS + NAME_GAP) * zoom - name_min;
        Self {
            name_min,
            value_min: widths.value.min(for_value.max(0.0)),
            type_shown,
            tipped: clipped
                || type_hidden
                || widths.name > floor
                || widths.value > VALUE_TIP * zoom,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widths(name: f32, value: f32, type_name: Option<f32>, view: f32) -> Widths {
        Widths {
            name,
            value,
            type_name,
            view,
            indent: 0.0,
        }
    }

    #[test]
    fn a_short_name_keeps_all_its_width() {
        let fit = Fit::of(widths(30.0, 50.0, None, 300.0), 1.0, false);
        assert!((fit.name_min - 30.0).abs() < f32::EPSILON);
        assert!(!fit.tipped);
    }

    #[test]
    fn a_long_name_shrinks_down_to_the_floor() {
        let fit = Fit::of(widths(400.0, 50.0, None, 300.0), 1.0, false);
        assert!((fit.name_min - NAME_FLOOR).abs() < f32::EPSILON);
        assert!(fit.tipped);
    }

    #[test]
    fn a_name_just_at_the_floor_does_not_shrink() {
        let fit = Fit::of(widths(NAME_FLOOR, 20.0, None, 300.0), 1.0, false);
        assert!((fit.name_min - NAME_FLOOR).abs() < f32::EPSILON);
        assert!(!fit.tipped);
    }

    #[test]
    fn the_floor_follows_the_zoom() {
        let fit = Fit::of(widths(400.0, 50.0, None, 600.0), 1.5, false);
        assert!((fit.name_min - NAME_FLOOR * 1.5).abs() < 1e-3);
        // A name that is long at one is short at a zoom that makes the floor wider.
        let name = NAME_FLOOR * 1.2;
        assert!(Fit::of(widths(name, 10.0, None, 300.0), 1.0, false).tipped);
        assert!(!Fit::of(widths(name, 10.0, None, 600.0), 1.5, false).tipped);
    }

    #[test]
    fn a_long_or_clipped_value_has_a_tip() {
        assert!(Fit::of(widths(30.0, 300.0, None, 900.0), 1.0, false).tipped);
        assert!(Fit::of(widths(30.0, 20.0, None, 900.0), 1.0, true).tipped);
        assert!(!Fit::of(widths(30.0, 120.0, None, 900.0), 1.0, false).tipped);
    }

    #[test]
    fn a_value_keeps_its_width_while_the_name_can_give_way() {
        let fit = Fit::of(widths(400.0, 50.0, None, 300.0), 1.0, false);
        assert!((fit.value_min - 50.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_long_value_is_left_what_the_name_leaves_at_its_floor() {
        let fit = Fit::of(widths(400.0, 900.0, None, 300.0), 1.0, false);
        let room = 300.0 - ROW_CHROME - (ACTIONS + NAME_GAP) - NAME_FLOOR;
        assert!((fit.value_min - room).abs() < 1e-3);
        let squeezed = Fit::of(widths(400.0, 900.0, None, 100.0), 1.0, false);
        assert!(squeezed.value_min.abs() < f32::EPSILON);
    }

    #[test]
    fn the_type_is_shown_when_all_of_the_row_fits() {
        let fit = Fit::of(widths(40.0, 30.0, Some(30.0), 300.0), 1.0, false);
        assert!(fit.type_shown && !fit.tipped);
    }

    #[test]
    fn the_type_is_left_out_when_it_would_be_cut_and_the_tip_has_it() {
        let fit = Fit::of(widths(40.0, 180.0, Some(60.0), 300.0), 1.0, false);
        assert!(!fit.type_shown && fit.tipped);
    }

    #[test]
    fn a_row_without_a_type_has_none_to_show() {
        let fit = Fit::of(widths(40.0, 30.0, None, 300.0), 1.0, false);
        assert!(!fit.type_shown);
    }

    #[test]
    fn what_is_set_in_takes_from_the_room() {
        let flat = widths(40.0, 100.0, Some(40.0), 250.0);
        assert!(Fit::of(flat, 1.0, false).type_shown);
        let deep = Widths {
            indent: 60.0,
            ..flat
        };
        assert!(!Fit::of(deep, 1.0, false).type_shown);
    }
}
