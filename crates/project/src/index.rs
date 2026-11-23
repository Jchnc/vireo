use std::cmp::Ordering;
use std::fs;
use std::mem;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;

use ignore::WalkState;

use vireo_fs::Fs;

use crate::fs_listing::{IgnoreCache, scan_files};
use crate::walk;
use crate::watcher::{ChangeKind, PathChange};

/// Flat, sorted list of the files the finder can open.
///
/// Holds every non-ignored file under the root, including dotfiles, as paths
/// relative to the root with `/` separators. `.git` is never indexed.
#[derive(Debug, Clone)]
pub struct FileIndex {
    root: PathBuf,
    paths: Vec<Arc<str>>,
    truncated: bool,
}

impl FileIndex {
    /// Walks `root` in parallel and returns the sorted index.
    ///
    /// Unreadable entries and paths that are not valid UTF-8 are skipped.
    pub fn scan(root: &Path) -> Self {
        let mut paths = walk_all(root);
        paths.sort_unstable();
        Self {
            root: root.to_path_buf(),
            paths,
            truncated: false,
        }
    }

    /// Scans `root` through `fs`, which may be remote, and returns the sorted
    /// index.
    ///
    /// Directories are listed breadth-first, up to eight at a time. The rules
    /// are the same as [`FileIndex::scan`]'s, with the ignore files read
    /// through `fs` and not followed above `root`. At most `limit` files are
    /// kept; [`FileIndex::truncated`] tells whether more existed, in which
    /// case which ones are kept depends on the order the listings complete. An
    /// unreadable `root` gives an empty index.
    ///
    /// The index is not kept up to date by [`FileIndex::apply`] for created
    /// or modified paths, which it checks on the local disk; scan again to
    /// refresh a remote one.
    pub async fn scan_with(fs: Arc<dyn Fs>, root: &Path, limit: usize) -> Self {
        Self::scan_with_cache(fs, &IgnoreCache::new(), root, limit).await
    }

    /// Like [`FileIndex::scan_with`], reusing the ignore files `cache`
    /// already holds, such as those fetched to list folders.
    pub async fn scan_with_cache(
        fs: Arc<dyn Fs>,
        cache: &IgnoreCache,
        root: &Path,
        limit: usize,
    ) -> Self {
        let (mut paths, truncated) = scan_files(fs, cache, root, limit).await;
        paths.sort_unstable();
        Self {
            root: root.to_path_buf(),
            paths,
            truncated,
        }
    }

    /// Whether a scan stopped at its file limit, so the index is incomplete.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// The directory the paths are relative to.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// All indexed paths in ascending order.
    pub fn paths(&self) -> &[Arc<str>] {
        &self.paths
    }

    /// Number of indexed files.
    pub fn len(&self) -> usize {
        self.paths.len()
    }

    /// Whether no file is indexed.
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// Brings the index in line with a batch of file system changes.
    ///
    /// Removals drop the path and everything under it. Created directories
    /// and files are re-scanned so ignore rules decide what enters the index.
    /// A changed `.gitignore` or `.ignore` re-scans its directory. The disk is
    /// the source of truth for created and modified paths, so a batch should
    /// carry one change per path, as [`ProjectWatcher`](crate::ProjectWatcher)
    /// delivers it.
    pub fn apply(&mut self, changes: &[PathChange]) {
        let mut stale: Vec<String> = Vec::new();
        let mut rescans: Vec<(String, PathBuf)> = Vec::new();

        for change in changes {
            let Some(relative) = walk::relative_slash(&self.root, &change.path) else {
                continue;
            };
            if is_ignore_file(&change.path) {
                if let Some(parent) = change.path.parent()
                    && let Some(parent_relative) = walk::relative_slash(&self.root, parent)
                {
                    rescans.push((parent_relative, parent.to_path_buf()));
                }
                continue;
            }
            if relative.is_empty() {
                continue;
            }
            match change.kind {
                ChangeKind::Removed => stale.push(relative),
                ChangeKind::Created | ChangeKind::Modified => {
                    let Ok(metadata) = fs::metadata(&change.path) else {
                        continue;
                    };
                    let known = !metadata.is_dir() && self.contains(&relative);
                    let wanted = if metadata.is_dir() {
                        change.kind == ChangeKind::Created
                    } else {
                        change.kind == ChangeKind::Created || !known
                    };
                    if wanted {
                        rescans.push((relative, change.path.clone()));
                    }
                }
            }
        }

        let doomed: Vec<&str> = stale
            .iter()
            .chain(rescans.iter().map(|(relative, _)| relative))
            .map(String::as_str)
            .collect();
        self.remove_within(&doomed);
        let mut added = walk_targets(
            &self.root,
            rescans.into_iter().map(|(_, target)| target).collect(),
        );
        if !added.is_empty() {
            added.sort_unstable();
            self.paths = merge(mem::take(&mut self.paths), added);
        }
    }

    fn contains(&self, relative: &str) -> bool {
        self.paths
            .binary_search_by(|path| (**path).cmp(relative))
            .is_ok()
    }

    /// Removes each of `relatives` and every path below it, in one pass over
    /// the index.
    fn remove_within(&mut self, relatives: &[&str]) {
        if relatives.contains(&"") {
            self.paths.clear();
            return;
        }
        let mut doomed: Vec<Range<usize>> = Vec::new();
        for relative in relatives {
            if let Ok(position) = self.paths.binary_search_by(|path| (**path).cmp(relative)) {
                doomed.push(position..position + 1);
            }
            // Everything below `relative` sorts between "relative/" and
            // "relative0", because '0' is the character after '/'.
            let start = format!("{relative}/");
            let end = format!("{relative}0");
            let first = self.paths.partition_point(|path| &**path < start.as_str());
            let last = self.paths.partition_point(|path| &**path < end.as_str());
            doomed.push(first..last);
        }
        doomed.sort_by_key(|range| range.start);
        let mut doomed = doomed.into_iter().peekable();
        let mut index = 0;
        self.paths.retain(|_| {
            let at = index;
            index += 1;
            while doomed.next_if(|range| range.end <= at).is_some() {}
            doomed.peek().is_none_or(|range| range.start > at)
        });
    }
}

/// The union of two sorted lists, without repeats.
fn merge(old: Vec<Arc<str>>, new: Vec<Arc<str>>) -> Vec<Arc<str>> {
    let mut out = Vec::with_capacity(old.len() + new.len());
    let (mut old, mut new) = (old.into_iter().peekable(), new.into_iter().peekable());
    while let (Some(a), Some(b)) = (old.peek(), new.peek()) {
        let next = match a.cmp(b) {
            Ordering::Less => old.next(),
            Ordering::Greater => new.next(),
            Ordering::Equal => {
                new.next();
                old.next()
            }
        };
        out.extend(next);
    }
    out.extend(old);
    out.extend(new);
    out
}

fn is_ignore_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == ".gitignore" || name == ".ignore")
}

/// Collects the files at or below any of `targets`, in one walk.
///
/// The walk still starts at `root` so the ignore files of the ancestors
/// apply; it is pruned to the targets' ancestors and subtrees.
fn walk_targets(root: &Path, mut targets: Vec<PathBuf>) -> Vec<Arc<str>> {
    targets.sort();
    // A target inside an earlier one is covered by it; what remains sorts
    // so that everything below a target follows it directly.
    targets.dedup_by(|later, earlier| later.starts_with(earlier));
    if targets.is_empty() {
        return Vec::new();
    }
    let targets = Arc::new(targets);
    let kept = Arc::clone(&targets);
    let walker = walk::builder(root, move |entry| {
        is_ancestor_of_any(&kept, entry.path()) || is_below_any(&kept, entry.path())
    })
    .build();
    walker
        .filter_map(Result::ok)
        .filter(|entry| is_below_any(&targets, entry.path()))
        .filter_map(|entry| file_path(root, &entry))
        .collect()
}

/// Whether `path` is one of the sorted `targets` or lies below one.
fn is_below_any(targets: &[PathBuf], path: &Path) -> bool {
    let after = targets.partition_point(|target| target.as_path() <= path);
    after
        .checked_sub(1)
        .is_some_and(|at| path.starts_with(&targets[at]))
}

/// Whether one of the sorted `targets` lies at or below `path`.
fn is_ancestor_of_any(targets: &[PathBuf], path: &Path) -> bool {
    let first = targets.partition_point(|target| target.as_path() < path);
    targets
        .get(first)
        .is_some_and(|target| target.starts_with(path))
}

/// Collects every file under `root`.
fn walk_all(root: &Path) -> Vec<Arc<str>> {
    let (tx, rx) = mpsc::channel();
    walk::builder(root, |_| true).build_parallel().run(|| {
        let mut batch = Batch {
            tx: tx.clone(),
            paths: Vec::new(),
        };
        Box::new(move |result| {
            if let Ok(entry) = result
                && let Some(path) = file_path(root, &entry)
            {
                batch.paths.push(path);
            }
            WalkState::Continue
        })
    });
    drop(tx);
    rx.into_iter().flatten().collect()
}

/// Per-thread buffer, handed over when the walker thread finishes.
struct Batch {
    tx: mpsc::Sender<Vec<Arc<str>>>,
    paths: Vec<Arc<str>>,
}

impl Drop for Batch {
    fn drop(&mut self) {
        let _ = self.tx.send(mem::take(&mut self.paths));
    }
}

fn file_path(root: &Path, entry: &ignore::DirEntry) -> Option<Arc<str>> {
    let file_type = entry.file_type()?;
    // Symlinked files are listed, symlinked directories are not followed.
    let is_file = file_type.is_file()
        || (file_type.is_symlink() && fs::metadata(entry.path()).is_ok_and(|m| m.is_file()));
    if !is_file {
        return None;
    }
    walk::relative_slash(root, entry.path()).map(Arc::from)
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn touch(root: &Path, relative: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().expect("has parent")).expect("create dirs");
        fs::write(path, "x").expect("write file");
    }

    fn paths(index: &FileIndex) -> Vec<&str> {
        index.paths().iter().map(|path| &**path).collect()
    }

    fn fixture() -> TempDir {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        fs::write(root.join(".gitignore"), "ignored_dir/\n*.tmp\n").expect("write");
        touch(root, "README.md");
        touch(root, ".hidden");
        touch(root, "src/main.rs");
        touch(root, "src/lib.rs");
        touch(root, "src/nested/deep.rs");
        touch(root, "ignored_dir/skipped.txt");
        touch(root, "scratch.tmp");
        touch(root, ".git/config");
        touch(root, ".git/objects/ab/cdef");
        dir
    }

    fn change(root: &Path, relative: &str, kind: ChangeKind) -> PathChange {
        PathChange {
            path: root.join(relative),
            kind,
        }
    }

    #[test]
    fn scan_lists_visible_files_sorted_with_slashes() {
        let dir = fixture();

        let index = FileIndex::scan(dir.path());

        assert_eq!(
            paths(&index),
            [
                ".gitignore",
                ".hidden",
                "README.md",
                "src/lib.rs",
                "src/main.rs",
                "src/nested/deep.rs"
            ]
        );
        assert_eq!(index.len(), 6);
        assert!(!index.is_empty());
        assert_eq!(index.root(), dir.path());
    }

    #[test]
    fn scan_of_an_empty_directory_is_empty() {
        let dir = TempDir::new().expect("temp dir");

        let index = FileIndex::scan(dir.path());

        assert!(index.is_empty());
    }

    #[test]
    fn scan_handles_many_files() {
        let dir = TempDir::new().expect("temp dir");
        for folder in 0..20 {
            for file in 0..100 {
                touch(dir.path(), &format!("d{folder:02}/f{file:03}.txt"));
            }
        }

        let index = FileIndex::scan(dir.path());

        assert_eq!(index.len(), 2000);
        assert!(index.paths().windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn apply_adds_created_files_unless_ignored() {
        let dir = fixture();
        let root = dir.path();
        let mut index = FileIndex::scan(root);
        touch(root, "src/new.rs");
        touch(root, "other.tmp");
        touch(root, "ignored_dir/more.txt");

        index.apply(&[
            change(root, "src/new.rs", ChangeKind::Created),
            change(root, "other.tmp", ChangeKind::Created),
            change(root, "ignored_dir/more.txt", ChangeKind::Created),
        ]);

        assert!(paths(&index).contains(&"src/new.rs"));
        assert_eq!(index.len(), 7);
        assert!(paths(&index).windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn apply_handles_a_batch_of_overlapping_changes() {
        let dir = fixture();
        let root = dir.path();
        let mut index = FileIndex::scan(root);
        touch(root, "src/a.rs");
        touch(root, "src/b.rs");
        touch(root, "src/nested/c.rs");
        touch(root, "src-extra/d.rs");
        touch(root, "ignored_dir/e.rs");
        fs::remove_file(root.join("README.md")).expect("remove");
        fs::remove_file(root.join("src/main.rs")).expect("remove");

        index.apply(&[
            change(root, "src/a.rs", ChangeKind::Created),
            change(root, "src/b.rs", ChangeKind::Created),
            change(root, "src/nested", ChangeKind::Created),
            change(root, "src-extra", ChangeKind::Created),
            change(root, "ignored_dir/e.rs", ChangeKind::Created),
            change(root, "README.md", ChangeKind::Removed),
            change(root, "src/main.rs", ChangeKind::Removed),
        ]);

        assert_eq!(
            paths(&index),
            [
                ".gitignore",
                ".hidden",
                "src-extra/d.rs",
                "src/a.rs",
                "src/b.rs",
                "src/lib.rs",
                "src/nested/c.rs",
                "src/nested/deep.rs",
            ]
        );
    }

    #[test]
    fn apply_removes_files_and_whole_directories() {
        let dir = fixture();
        let root = dir.path();
        let mut index = FileIndex::scan(root);
        touch(root, "src.txt");
        index.apply(&[change(root, "src.txt", ChangeKind::Created)]);
        fs::remove_file(root.join("README.md")).expect("remove");
        fs::remove_dir_all(root.join("src")).expect("remove");

        index.apply(&[
            change(root, "README.md", ChangeKind::Removed),
            change(root, "src", ChangeKind::Removed),
        ]);

        // "src.txt" shares a prefix with "src" and must survive.
        assert_eq!(paths(&index), [".gitignore", ".hidden", "src.txt"]);
    }

    #[test]
    fn apply_rescans_a_created_directory_subtree() {
        let dir = fixture();
        let root = dir.path();
        let mut index = FileIndex::scan(root);
        touch(root, "moved/a.rs");
        touch(root, "moved/deep/b.rs");
        touch(root, "moved/c.tmp");

        index.apply(&[change(root, "moved", ChangeKind::Created)]);

        let found = paths(&index);
        assert!(found.contains(&"moved/a.rs"));
        assert!(found.contains(&"moved/deep/b.rs"));
        assert!(!found.contains(&"moved/c.tmp"));
    }

    #[test]
    fn apply_ignores_modified_known_files_and_directories() {
        let dir = fixture();
        let root = dir.path();
        let mut index = FileIndex::scan(root);
        let before = index.paths().to_vec();

        index.apply(&[
            change(root, "README.md", ChangeKind::Modified),
            change(root, "src", ChangeKind::Modified),
        ]);

        assert_eq!(index.paths(), before.as_slice());
    }

    #[test]
    fn apply_picks_up_unknown_modified_files() {
        let dir = fixture();
        let root = dir.path();
        let mut index = FileIndex::scan(root);
        touch(root, "late.txt");

        index.apply(&[change(root, "late.txt", ChangeKind::Modified)]);

        assert!(paths(&index).contains(&"late.txt"));
    }

    #[test]
    fn apply_rescans_when_an_ignore_file_changes() {
        let dir = fixture();
        let root = dir.path();
        let mut index = FileIndex::scan(root);
        fs::write(root.join(".gitignore"), "README.md\n").expect("write");

        index.apply(&[change(root, ".gitignore", ChangeKind::Modified)]);

        let found = paths(&index);
        assert!(!found.contains(&"README.md"));
        assert!(found.contains(&"scratch.tmp"));
        assert!(found.contains(&".gitignore"));
    }

    #[test]
    fn apply_skips_paths_outside_the_root() {
        let dir = fixture();
        let other = TempDir::new().expect("temp dir");
        touch(other.path(), "stray.txt");
        let mut index = FileIndex::scan(dir.path());

        index.apply(&[change(other.path(), "stray.txt", ChangeKind::Created)]);

        assert_eq!(index.len(), 6);
    }
}
