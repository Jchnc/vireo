//! Fuzzy path matching and project-wide text search.
//!
//! All of it is headless: [`Scorer`] is the fuzzy matching every picker list
//! shares, [`PathMatcher`] ranks file paths with it for a quick open list,
//! [`search`] scans a project tree for text, delivering results file by file
//! so a UI can render them while the walk is still running,
//! [`Replacement`] rewrites the matches such a search found, and
//! [`IndexHandle`] keeps a trigram index that lets [`search_indexed`] skip the
//! files that cannot match.

pub mod fuzzy;
mod index;
pub mod replace;
mod required;
pub mod scorer;
pub mod text;
mod trigram;

pub use fuzzy::{Boost, PathMatch, PathMatcher, PathSearch, Ranked, narrows};
pub use index::{IndexHandle, IndexLimits, IndexStats, IndexStatus, TrigramIndex};
pub use replace::{ReplaceError, Replacement};
pub use scorer::{Kind, Query, Scorer, TextMatcher, byte_ranges};
pub use text::{
    FileMatches, LineMatch, SearchError, SearchOptions, SearchQuery, SearchSummary, check_glob,
    parse_globs, search, search_indexed,
};
