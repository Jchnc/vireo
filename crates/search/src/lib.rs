//! Fuzzy path matching and project-wide text search.
//!
//! All of it is headless: [`PathMatcher`] ranks file paths for a quick open
//! list, [`search`] scans a project tree for text, delivering results file by
//! file so a UI can render them while the walk is still running, and
//! [`Replacement`] rewrites the matches such a search found.

pub mod fuzzy;
pub mod replace;
pub mod text;

pub use fuzzy::{Boost, PathMatch, PathMatcher, PathSearch, Ranked, narrows};
pub use replace::{ReplaceError, Replacement};
pub use text::{
    FileMatches, LineMatch, SearchError, SearchOptions, SearchQuery, SearchSummary, search,
};
