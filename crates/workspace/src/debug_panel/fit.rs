//! How the name of a variable or of a watched expression and its value share a row.
//!
//! The value is what one looks at a debugger for, so it keeps the room and the name gives way:
//! a name as short as a few words never does, and a long one shrinks, with an ellipsis, down to a
//! floor that still tells which it is. Whether that is needed depends on the room of the row,
//! which flexbox knows, so what is worked out here is only what the flex rules are given: how
//! far a name may shrink, and whether the text is long enough to be worth a tip.

/// The narrowest a name that is longer than this is shrunk to, in pixels at a zoom of one: about
/// ten letters, enough to tell `request.headers` from `request.body`.
pub(super) const NAME_FLOOR: f32 = 76.0;

/// The weight of the name in the shrinking of the row, against one for the value to be
/// shrunk by: the name gives up nearly all of what is missing before the value gives any.
pub(super) const VALUE_SHRINK: f32 = 0.04;

/// A value longer than this, in pixels at a zoom of one, may not fit a narrow view, so it has a
/// tip with all of it.
const VALUE_TIP: f32 = 160.0;

/// What the rules of a row's layout are given for one name and value, whose widths were
/// measured at the zoom they are drawn at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Fit {
    /// The width below which the name is not shrunk: all of it when it is short.
    pub name_min: f32,
    /// Whether the row has a tip with the whole name and value.
    pub tipped: bool,
}

impl Fit {
    /// The fit of a name `name` wide and a value `value` wide, where `zoom` is how many pixels a
    /// pixel of the interface is, and `clipped` tells that the value is cut to its first line.
    pub(super) fn of(name: f32, value: f32, zoom: f32, clipped: bool) -> Self {
        let floor = NAME_FLOOR * zoom;
        Self {
            name_min: name.min(floor),
            tipped: clipped || name > floor || value > VALUE_TIP * zoom,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_name_keeps_all_its_width() {
        let fit = Fit::of(30.0, 50.0, 1.0, false);
        assert!((fit.name_min - 30.0).abs() < f32::EPSILON);
        assert!(!fit.tipped);
    }

    #[test]
    fn a_long_name_shrinks_down_to_the_floor() {
        let fit = Fit::of(400.0, 50.0, 1.0, false);
        assert!((fit.name_min - NAME_FLOOR).abs() < f32::EPSILON);
        assert!(fit.tipped);
    }

    #[test]
    fn a_name_just_at_the_floor_does_not_shrink() {
        let fit = Fit::of(NAME_FLOOR, 20.0, 1.0, false);
        assert!((fit.name_min - NAME_FLOOR).abs() < f32::EPSILON);
        assert!(!fit.tipped);
    }

    #[test]
    fn the_floor_follows_the_zoom() {
        let fit = Fit::of(400.0, 50.0, 1.5, false);
        assert!((fit.name_min - NAME_FLOOR * 1.5).abs() < 1e-3);
        // A name that is long at one is short at a zoom that makes the floor wider.
        let name = NAME_FLOOR * 1.2;
        assert!(Fit::of(name, 10.0, 1.0, false).tipped);
        assert!(!Fit::of(name, 10.0, 1.5, false).tipped);
    }

    #[test]
    fn a_long_or_clipped_value_has_a_tip() {
        assert!(Fit::of(30.0, 300.0, 1.0, false).tipped);
        assert!(Fit::of(30.0, 20.0, 1.0, true).tipped);
        assert!(!Fit::of(30.0, 120.0, 1.0, false).tipped);
    }
}
