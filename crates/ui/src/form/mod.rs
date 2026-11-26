//! Form controls shared by every panel: text, search, number, choice and
//! switch fields, buttons and checkboxes.
//!
//! Every field sits in one [`FieldFrame`]: the same height (24, 28 or 32 px,
//! see [`FieldSize`]), radius and 1 px border, a lighter border under the
//! pointer, the focus color while the field or anything in it has the focus,
//! the error color when invalid, and a fade when disabled. Buttons share the
//! heights and the hover and pressed looks, so a find bar, a form and a
//! palette read as one interface.
//!
//! The controls draw; the caller keeps the state (`InputState`,
//! `SelectState`, ...), its events and its focus, exactly as with the
//! component library's own widgets. Use these instead of styling library
//! widgets by hand.

mod button;
mod check_field;
mod choice_field;
mod frame;
mod icon_button;
mod number_field;
mod search_field;
mod segmented;
mod select_field;
mod size;
mod split_button;
mod switch;
mod text_area;
mod text_field;
pub(crate) mod tone;

pub use button::{Button, ButtonKind};
pub use check_field::CheckField;
pub use choice_field::ChoiceField;
pub use frame::FieldFrame;
pub use icon_button::IconButton;
pub use number_field::NumberField;
pub use search_field::SearchField;
pub use segmented::{Segment, SegmentedControl};
pub use select_field::SelectField;
pub use size::FieldSize;
pub use split_button::SplitButton;
pub use switch::Switch;
pub use text_area::TextArea;
pub use text_field::TextField;
