//! Headless text editing core: buffer, undo history, selections and file I/O.
//!
//! Offsets are byte offsets into UTF-8 text and always fall on character
//! boundaries. Line breaks inside a buffer are always `\n`; the original
//! line ending is restored when saving.

#![warn(missing_docs)]

mod buffer;
mod column;
pub mod conflicts;
mod editor;
mod history;
mod io;
mod line_ending;
mod movement;
mod pairs;
mod progress;
mod reindent;
mod search;
mod selection;
mod shared;
mod snippet;
mod stamp;

pub use buffer::{Buffer, Edit, EditError, Point, TextChange};
pub use column::{BoxCorner, ColumnBox};
pub use editor::{Case, ClipboardText, Editor, EditorSettings, SelectionHistory};
pub use io::{
    LoadError, LoadedText, SaveError, decode, encode, load, load_observed, load_preview, save,
};
pub use line_ending::LineEnding;
pub use movement::{
    display_column, document_end, document_start, line_end, line_start, move_down, move_up,
    next_grapheme, next_word_end, offset_at_display_column, prev_grapheme, prev_word_start,
    smart_home,
};
pub use pairs::Typing;
pub use progress::ReadProgress;
pub use search::{FindError, FindQuery, Finder, Replacer};
pub use selection::{Motion, Selection, Selections};
pub use snippet::{Clock, Expansion, Snippet, TabStop, Variables, expand_snippet, is_variable};
pub use stamp::{DiskFacts, DiskLook};
