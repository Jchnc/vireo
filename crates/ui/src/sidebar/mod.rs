//! The parts every view of the sidebar is made of.
//!
//! A sidebar view is a block of [`controls`], a few [`toolbar`] rows of fields, pickers and
//! buttons with a [`SummaryLine`] that says how things stand, then sections: a
//! [`SectionHeader`] over rows that show their buttons under the pointer, and where a section
//! or the whole view has nothing in it, an [`EmptyState`] or an [`EmptyNote`]. [`FilterBar`]
//! keeps one kind of what is listed, and [`LinkButton`] is the one quiet action of an empty
//! view or the compact primary action of a toolbar. Source control, the debugger, bookmarks,
//! requests, testing, search and the scratchpad all use them, so they share their margins,
//! rhythm, sizes, weights and colors and read as one interface at any width.

mod empty;
mod filter_bar;
mod link_button;
mod room;
mod section_header;
mod summary;
mod toolbar;

pub use empty::{EmptyNote, EmptyState};
pub use filter_bar::FilterBar;
pub use link_button::LinkButton;
pub use room::{NARROW_BELOW, ROOMY_FROM, is_narrow, is_roomy, set_width};
pub use section_header::SectionHeader;
pub use summary::SummaryLine;
pub use toolbar::{INSET, ROW_INSET, controls, toolbar};
