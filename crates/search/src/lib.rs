//! Fuzzy path matching and project-wide text search.
//!
//! All of it is headless: [`Scorer`] is the fuzzy matching every picker list
//! shares, [`PathMatcher`] ranks file paths with it for a quick open list,
//! [`search`] scans a project tree for text, delivering results file by file
//! so a UI can render them while the walk is still running,
//! [`Replacement`] rewrites the matches such a search found, and
//! [`IndexHandle`] keeps a trigram index that lets [`search_indexed`] skip the
//! files that cannot match. [`TextSearch`] is what a search panel runs
//! against, so the same panel serves folders on this machine
//! ([`LocalSearch`]) and on others.

pub mod fuzzy;
mod index;
mod provider;
pub mod replace;
mod required;
pub mod scorer;
pub mod text;
mod trigram;

pub use fuzzy::{Boost, PathMatch, PathMatcher, PathSearch, Ranked, narrows};
pub use index::{IndexHandle, IndexLimits, IndexStats, IndexStatus, TrigramIndex};
pub use provider::{LocalSearch, MultiSearch, PathFilter, TextSearch};
pub use replace::{ReplaceError, Replacement};
pub use scorer::{Kind, Query, Scorer, TextMatcher, byte_ranges};
pub use text::{
    FileMatches, LineMatch, LineMatcher, SearchError, SearchOptions, SearchQuery, SearchSummary,
    check_glob, parse_globs, search, search_indexed,
};
