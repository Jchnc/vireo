//! Git status and line changes.
//!
//! Everything here is blocking and headless: the interface calls it from a background thread and
//! turns the results into tree colours and gutter marks.

mod blame;
#[cfg(test)]
mod blame_tests;
mod branch;
#[cfg(test)]
mod branch_tests;
mod changes;
mod cli;
#[cfg(test)]
mod cli_tests;
mod clone;
mod commit_info;
#[cfg(test)]
mod commit_info_tests;
mod diff;
mod error;
mod graph;
#[cfg(test)]
mod graph_tests;
mod graph_walk;
mod guard;
mod head;
mod history;
#[cfg(test)]
mod history_tests;
mod hunks;
#[cfg(test)]
mod hunks_tests;
mod lanes;
#[cfg(test)]
mod lanes_tests;
mod log;
mod ops;
mod remote;
mod repository;
mod rewrite;
#[cfg(test)]
mod rewrite_tests;
#[cfg(test)]
mod sandbox;
mod side_by_side;
mod stash;
#[cfg(test)]
mod stash_tests;
mod status;
mod sync;
#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod testutil;

pub use blame::{Blame, BlameCommit, CommitDetails};
pub use branch::{Branch, BranchKind};
pub use changes::{Change, Changes, FileChange};
pub use cli::{LocalRunner, Output, REDIRECTING_VARS, Request, Runner, Streaming};
pub use clone::{CloneProgress, clone, repository_name};
pub use commit_info::{CommitInfo, Person};
pub use diff::{ChangeKind, Hunk, LineChange, hunks, line_changes};
pub use error::GitError;
pub use graph::{GraphCommit, GraphPage, GraphQuery, GraphRef, GraphScope, RefKind};
pub use graph_walk::GraphWalk;
pub use guard::{
    HOST_LISTING as HOST_GUARD_LISTING, host_arguments as host_guard_arguments, is_restricted,
    keep_empty_hooks_in, restrict_where,
};
pub use head::{current_branch, remote_url};
pub use history::FileCommit;
pub use lanes::{Edge, GraphRow, LaneLayout, PALETTE};
pub use log::LogCommit;
pub use ops::HeadCommit;
pub use remote::{Overview, Registration, register};
pub use repository::Repository;
pub use rewrite::{PickOutcome, ResetMode};
pub use side_by_side::{DiffRow, RowKind, aligned_rows, changed_span};
pub use stash::{Stash, StashKind, StashOutcome};
pub use status::{FileStatus, Status};
pub use sync::SyncStatus;
