//! What the header of the console shows beside the tabs, as far as there is room: a narrow
//! panel has little left of the row once its tabs and its buttons are drawn, and what does not
//! fit is left out, the filter first, instead of being drawn over the tabs. The filter is never
//! left out unseen: while it has text and no room, a button says so.

/// The side of a button of the row, in pixels at a zoom of one.
const BUTTON: f32 = 24.0;

/// The space between the buttons.
const GAP: f32 = 2.0;

/// The space between the filter and the buttons.
const BEFORE_BUTTONS: f32 = 4.0;

/// The narrowest the filter is worth drawing at: its icon, and a few letters.
const FILTER_MIN: f32 = 96.0;

/// The widest the filter grows.
pub(super) const FILTER_MAX: f32 = 176.0;

/// What the row has room for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Extras {
    /// The width of the filter, when it fits.
    pub filter: Option<f32>,
    /// Whether the button that says lines are filtered, and clears the filter, is shown: the
    /// filter has text and its field is not, so lines would be left out with nothing to say so.
    pub mark: bool,
    /// Whether the button for the page of protocol traffic is shown.
    pub protocol: bool,
    /// Whether the button that clears the page is shown.
    pub clear: bool,
}

impl Extras {
    /// What fits in `room` pixels, at a zoom of one, to the right of the tabs: the buttons go
    /// from the left, the filter takes what the buttons leave once it has its minimum. A filter
    /// that has text, `filtering`, and does not fit is shown by a button in its place, which goes
    /// last of all but the one that clears the page.
    pub(super) fn within(room: f32, filtering: bool) -> Self {
        let buttons = 2.0 * BUTTON + GAP;
        let filter = room - buttons - BEFORE_BUTTONS;
        let field = (filter >= FILTER_MIN).then_some(filter.min(FILTER_MAX));
        // How many buttons the row holds, taken in the order clear, mark, protocol.
        let held = (0..=3)
            .rev()
            .find(|count| Self::buttons_width(*count) <= room)
            .unwrap_or(0);
        let mark = filtering && field.is_none();
        Self {
            filter: field,
            mark: mark && held >= 2,
            protocol: held >= if mark { 3 } else { 2 },
            clear: held >= 1,
        }
    }

    /// How much room the row must keep for what shows a filter and clears the page, so that the
    /// tabs never take it.
    pub(super) fn reserve(filtering: bool) -> f32 {
        Self::buttons_width(if filtering { 2 } else { 1 })
    }

    fn buttons_width(count: usize) -> f32 {
        match count {
            0 => 0.0,
            count => {
                // Counts as floats, which a few buttons never overflow.
                #[allow(clippy::cast_precision_loss)]
                let count = count as f32;
                count * BUTTON + (count - 1.0) * GAP
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_row_has_everything_and_the_filter_stops_growing() {
        let extras = Extras::within(800.0, true);
        assert_eq!(extras.filter, Some(FILTER_MAX));
        assert!(extras.protocol && extras.clear && !extras.mark);
    }

    #[test]
    fn the_filter_takes_what_the_buttons_leave() {
        let extras = Extras::within(2.0 * BUTTON + GAP + BEFORE_BUTTONS + 120.0, false);
        assert_eq!(extras.filter, Some(120.0));
    }

    #[test]
    fn the_filter_goes_before_the_buttons() {
        let extras = Extras::within(120.0, false);
        assert_eq!(extras.filter, None);
        assert!(extras.protocol && extras.clear && !extras.mark);
    }

    #[test]
    fn the_clear_button_outlasts_the_protocol_one() {
        let extras = Extras::within(30.0, false);
        assert!(!extras.protocol && extras.clear);
        let extras = Extras::within(10.0, false);
        assert!(!extras.protocol && !extras.clear);
    }

    #[test]
    fn a_row_without_room_shows_nothing() {
        let extras = Extras::within(0.0, false);
        assert_eq!(extras.filter, None);
        assert!(!extras.protocol && !extras.clear && !extras.mark);
    }

    #[test]
    fn a_filter_with_text_and_no_field_is_shown_by_a_button() {
        let extras = Extras::within(120.0, true);
        assert_eq!(extras.filter, None);
        assert!(extras.mark && extras.protocol && extras.clear);
        // The field says it itself, so there is no button beside it.
        assert!(!Extras::within(300.0, true).mark);
        // Without text there is nothing to show.
        assert!(!Extras::within(120.0, false).mark);
    }

    #[test]
    fn the_mark_of_a_filter_goes_after_the_clear_button_and_before_the_protocol_one() {
        let two = 2.0 * BUTTON + GAP;
        let extras = Extras::within(two, true);
        assert!(extras.mark && extras.clear && !extras.protocol);
        let extras = Extras::within(BUTTON, true);
        assert!(!extras.mark && extras.clear);
    }

    #[test]
    fn the_room_kept_for_the_tabs_to_leave_holds_the_mark_of_a_filter() {
        assert!(Extras::within(Extras::reserve(true), true).mark);
        assert!(Extras::within(Extras::reserve(false), false).clear);
        assert!(Extras::reserve(true) > Extras::reserve(false));
    }
}
