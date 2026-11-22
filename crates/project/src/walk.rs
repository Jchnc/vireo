use std::ffi::OsStr;
use std::path::Path;

use ignore::{DirEntry, WalkBuilder};

/// Walker shared by the listing and the index.
///
/// Ignore rules are read only from `root` downwards so the project never
/// inherits rules from unrelated parent directories. `.git` is always pruned.
pub(crate) fn builder(
    root: &Path,
    keep: impl Fn(&DirEntry) -> bool + Send + Sync + 'static,
) -> WalkBuilder {
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(false)
        .parents(false)
        .require_git(false)
        .follow_links(false)
        .filter_entry(move |entry| {
            (entry.depth() == 0 || entry.file_name() != OsStr::new(".git")) && keep(entry)
        });
    builder
}

/// `path` relative to `root`, joined with `/` on every platform.
///
/// Returns `None` when `path` is outside `root` or not valid UTF-8.
pub(crate) fn relative_slash(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = relative
        .components()
        .map(|component| component.as_os_str().to_str())
        .collect();
    Some(parts?.join("/"))
}
