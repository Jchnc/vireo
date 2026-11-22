//! Headless text editing core: buffer, undo history, selections and file I/O.
//!
//! Offsets are byte offsets into UTF-8 text and always fall on character
//! boundaries. Line breaks inside a buffer are always `\n`; the original
//! line ending is restored when saving.

#![warn(missing_docs)]

mod buffer;
mod history;
mod io;
mod line_ending;

pub use buffer::{Buffer, Edit, EditError, Point};
pub use io::{LoadError, LoadedText, SaveError, load, load_preview, save};
pub use line_ending::LineEnding;
