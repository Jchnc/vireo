//! Language detection, tree-sitter parsing and syntax highlighting.
//!
//! A [`LanguageRegistry`] picks a [`Language`] for a file. A [`Syntax`] parses
//! the buffer's rope with it, incrementally from the buffer's
//! [`TextChange`](vireo_editor_core::TextChange) log, and answers
//! [`highlights`](Syntax::highlights) for the visible byte range.

mod bundled;
mod bundled_more;
mod check;
mod comment_tags;
mod docs;
mod dotenv;
mod expand;
mod folds;
mod highlight;
mod indents;
mod keywords;
mod language;
mod outline;
mod problems;
mod query;
mod registry;
mod runnables;
mod spec;
mod syntax;
mod wasm;
pub mod web;
mod window;

pub use check::{Problem, Severity, check};
pub use comment_tags::{CommentSyntax, REPEATED_OPENER, Tagged, find_in_line, tag_at};
pub use docs::{Documentation, SYMBOL_LINK};
pub use dotenv::{Secret, secrets};
pub use folds::{FoldKind, FoldRange, from_indentation, normalize};
pub use highlight::{Highlight, HighlightSpan};
pub use keywords::keywords;
pub use language::{Language, LanguageError};
pub use outline::{OutlineItem, OutlineKind};
pub use problems::{LoadProblem, ProblemKind, set_problem_sink};
pub use query::QueryCompileError;
pub use registry::{BundledEffect, Contribution, LanguageRegistry, bundled_effect, bundled_specs};
pub use runnables::{Runnable, RunnableKind, is_debuggable, scan};
pub use spec::{Grammar, LanguageSpec, Queries, QueryKind, Source};
pub use syntax::{MAX_PARSE_BYTES, Syntax};
pub use wasm::GrammarError;
pub use window::Window;
