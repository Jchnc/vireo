//! Language detection, tree-sitter parsing and syntax highlighting.
//!
//! A [`LanguageRegistry`] picks a [`Language`] for a file. A [`Syntax`] parses
//! the buffer's rope with it, incrementally from the buffer's
//! [`TextChange`](vireo_editor_core::TextChange) log, and answers
//! [`highlights`](Syntax::highlights) for the visible byte range.

mod docs;
mod dotenv;
mod expand;
mod folds;
mod highlight;
mod language;
mod registry;
mod runnables;
mod syntax;

pub use docs::{Documentation, SYMBOL_LINK};
pub use dotenv::{Secret, secrets};
pub use folds::{FoldKind, FoldRange, from_indentation, normalize};
pub use highlight::{Highlight, HighlightSpan};
pub use language::{Language, QueryCompileError};
pub use registry::LanguageRegistry;
pub use runnables::{Runnable, RunnableKind, scan};
pub use syntax::{MAX_PARSE_BYTES, Syntax};
