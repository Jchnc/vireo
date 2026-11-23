//! Git status and line changes.
//!
//! Everything here is blocking and headless: the interface calls it from a background thread and
//! turns the results into tree colours and gutter marks.

mod diff;
mod error;
mod repository;
mod status;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod testutil;

pub use diff::{ChangeKind, LineChange, line_changes};
pub use error::GitError;
pub use repository::Repository;
pub use status::{FileStatus, Status};
