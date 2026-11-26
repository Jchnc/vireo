//! The compact row of controls at the top of a view.

use gpui_kit::component::h_flex;
use gpui_kit::{Div, Styled as _};

use crate::zoom::zoomed;

/// Space left and right of the controls of a view, as far in as the rows under them.
pub const INSET: f32 = 8.0;

/// A row for the controls of a view: a field, a picker, a few buttons or filters. It is as
/// wide as the view, keeps the same margins as every other view and puts a small gap between
/// its children, which give way as the view narrows when they are given `min_w_0`.
///
/// ```ignore
/// toolbar().child(div().flex_1().min_w_0().child(picker)).child(start)
/// ```
///
/// The primary action of a view goes here, in the row, instead of a button as wide as the
/// view below it.
pub fn toolbar() -> Div {
    h_flex()
        .w_full()
        .flex_none()
        .items_center()
        .gap(zoomed(4.0))
        .px(zoomed(INSET))
        .py(zoomed(3.0))
}
