//! Project model: lazy directory listing, the file index and file watching.

mod index;
mod listing;
mod walk;
mod watcher;

pub use index::FileIndex;
pub use listing::{DirEntry, EntryKind, list_dir};
pub use watcher::{ChangeKind, PathChange, ProjectWatcher, WatchError};
