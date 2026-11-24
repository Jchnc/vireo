//! Project model: lazy directory listing, the file index and file watching.

mod fs_listing;
mod index;
mod listing;
mod walk;
mod watcher;

pub use fs_listing::{IgnoreCache, list_dir_with};
pub use index::FileIndex;
pub use listing::{DirEntry, EntryKind, list_dir, sort_entries};
pub use vireo_fs::{ChangeKind, PathChange};
pub use watcher::{ProjectWatcher, WatchError};
