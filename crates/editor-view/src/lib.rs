//! Text editor view: renders an editor and turns input into editing commands.
//!
//! [`EditorView`] draws only the visible lines with a custom element, so
//! cost follows the viewport rather than the file size. Call [`init`] once to
//! register the key bindings.

#![warn(missing_docs)]

mod actions;
mod element;
mod geometry;
mod input;
mod lines;
mod view;

pub use actions::init;
pub use view::{EditorEvent, EditorView};
