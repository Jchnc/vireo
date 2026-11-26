//! The parts every view of the sidebar is made of.
//!
//! A sidebar view is a [`toolbar`] of controls, then sections: a [`SectionHeader`] over rows
//! that show their buttons under the pointer, and where a section or the whole view has
//! nothing in it, an [`EmptyState`] or an [`EmptyNote`]. [`FilterBar`] keeps one kind of what
//! is listed, and [`LinkButton`] is the one quiet action of an empty view. Source control, the
//! debugger, bookmarks, requests and the scratchpad all use them, so they share their
//! margins, sizes, weights and colors and read as one interface at any width.

mod empty;
mod filter_bar;
mod link_button;
mod section_header;
mod toolbar;

pub use empty::{EmptyNote, EmptyState};
pub use filter_bar::FilterBar;
pub use link_button::LinkButton;
pub use section_header::SectionHeader;
pub use toolbar::{INSET, toolbar};
