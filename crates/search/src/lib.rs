//! Fuzzy path matching and project-wide text search.
//!
//! Both halves are headless: [`PathMatcher`] ranks file paths for a quick
//! open list, and [`search`] scans a project tree for text, delivering results
//! file by file so a UI can render them while the walk is still running.

pub mod fuzzy;
pub mod text;

pub use fuzzy::{PathMatch, PathMatcher};
pub use text::{
    FileMatches, LineMatch, SearchError, SearchOptions, SearchQuery, SearchSummary, search,
};
