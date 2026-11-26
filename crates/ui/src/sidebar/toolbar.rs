//! The rows of controls at the top of a view.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{Div, Styled as _};

use crate::zoom::zoomed;

/// Space left and right of the controls of a view: the edge of its fields and buttons.
pub const INSET: f32 = 8.0;

/// Space left of the words and icons of a row of a list, whose own margin (4), border (1) and
/// padding (6) put them there. The lines that sit between the controls and the list start their
/// words at this edge, so that everything that is read lines up with the rows below it.
pub const ROW_INSET: f32 = 11.0;

/// Space above the first row of controls, between two rows and below the last one: the beat of
/// every view.
const GAP: f32 = 3.0;

/// A row for the controls of a view: a field, a picker, a few buttons or filters. It is as
/// wide as the view, keeps the same margins as every other view and puts a small gap between
/// its children, which give way as the view narrows when they are given `min_w_0`.
///
/// ```ignore
/// toolbar().child(div().flex_1().min_w_0().child(picker)).child(start)
/// ```
///
/// The primary action of a view goes here, in the row, instead of a button as wide as the
/// view below it. Rows go in [`controls`], which keeps them an even distance apart.
pub fn toolbar() -> Div {
    h_flex()
        .w_full()
        .flex_none()
        .items_center()
        .gap(zoomed(4.0))
        .px(zoomed(INSET))
        .py(zoomed(GAP))
}

/// The block at the top of a view that holds its [`toolbar`]s and [`SummaryLine`]s, which keeps
/// the same space above, between and under them in every view, so that the list below starts at
/// the same height wherever the rows of controls are the same.
///
/// ```ignore
/// controls().child(toolbar().child(search)).child(toolbar().child(filters))
/// ```
///
/// [`SummaryLine`]: super::SummaryLine
pub fn controls() -> Div {
    v_flex().w_full().flex_none().py(zoomed(GAP))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_of_a_line_start_where_those_of_a_row_do() {
        // The margin of the list, the border of a row and the inset of the small size.
        assert!((ROW_INSET - (4.0 + 1.0 + 6.0)).abs() < f32::EPSILON);
        const { assert!(ROW_INSET > INSET) };
    }
}
