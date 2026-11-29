//! What the header of the console shows beside the tabs, as far as there is room: a narrow
//! panel has little left of the row once its tabs and its buttons are drawn, and what does not
//! fit is left out, the filter first, instead of being drawn over the tabs.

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
    /// Whether the button for the page of protocol traffic is shown.
    pub protocol: bool,
    /// Whether the button that clears the page is shown.
    pub clear: bool,
}

impl Extras {
    /// What fits in `room` pixels, at a zoom of one, to the right of the tabs: the buttons go
    /// from the left, the filter takes what the buttons leave once it has its minimum.
    pub(super) fn within(room: f32) -> Self {
        let buttons = 2.0 * BUTTON + GAP;
        let filter = room - buttons - BEFORE_BUTTONS;
        Self {
            filter: (filter >= FILTER_MIN).then_some(filter.min(FILTER_MAX)),
            protocol: room >= buttons,
            clear: room >= BUTTON,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_row_has_everything_and_the_filter_stops_growing() {
        let extras = Extras::within(800.0);
        assert_eq!(extras.filter, Some(FILTER_MAX));
        assert!(extras.protocol && extras.clear);
    }

    #[test]
    fn the_filter_takes_what_the_buttons_leave() {
        let extras = Extras::within(2.0 * BUTTON + GAP + BEFORE_BUTTONS + 120.0);
        assert_eq!(extras.filter, Some(120.0));
    }

    #[test]
    fn the_filter_goes_before_the_buttons() {
        let extras = Extras::within(120.0);
        assert_eq!(extras.filter, None);
        assert!(extras.protocol && extras.clear);
    }

    #[test]
    fn the_clear_button_outlasts_the_protocol_one() {
        let extras = Extras::within(30.0);
        assert!(!extras.protocol && extras.clear);
        let extras = Extras::within(10.0);
        assert!(!extras.protocol && !extras.clear);
    }

    #[test]
    fn a_row_without_room_shows_nothing() {
        let extras = Extras::within(0.0);
        assert_eq!(extras.filter, None);
        assert!(!extras.protocol && !extras.clear);
    }
}
