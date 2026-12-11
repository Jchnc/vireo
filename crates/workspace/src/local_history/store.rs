//! The copies of files, kept in folders of their own.
//!
//! A file's copies live in `<root>/<key>/`, where the key is a digest of its
//! path: one `<id>.snap` per copy, as the file was encoded, and an
//! `index.json` that names the file and lists the copies. Everything here is
//! synchronous; callers run it off the UI thread.

use std::io;
use std::path::{Path, PathBuf};

use super::hash::{digest, file_key};
use super::index::{Entry, Index, Reason};

/// Extension of a kept copy.
const SNAPSHOT_EXTENSION: &str = "snap";

/// How much is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    /// Copies of one file; the oldest go first.
    pub copies: usize,
    /// Largest file that is copied, in bytes.
    pub bytes: u64,
    /// How long a copy is kept, in seconds.
    pub age: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            copies: 50,
            bytes: 1024 * 1024,
            age: 30 * 24 * 60 * 60,
        }
    }
}

/// Makes `dir` and what is above it that is missing, and on Unix has it for its owner alone: the
/// folders that were made before are closed too, which closes the copies below them.
pub(super) fn private_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)
}

/// The folder of every file's copies.
#[derive(Debug, Clone)]
pub(crate) struct Store {
    root: PathBuf,
}

impl Store {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn folder(&self, path: &str) -> PathBuf {
        self.root.join(file_key(path))
    }

    /// Keeps `bytes` as a copy of the file at `path`, unless the last copy
    /// holds the same, or they are over the size limit. Copies past the
    /// limits go. Returns the copy made.
    ///
    /// # Errors
    /// Fails when the copy or the index cannot be written.
    pub(crate) fn snapshot(
        &self,
        path: &str,
        bytes: &[u8],
        reason: Reason,
        now: u64,
        limits: &Limits,
    ) -> io::Result<Option<Entry>> {
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if size > limits.bytes {
            return Ok(None);
        }
        let folder = self.folder(path);
        let mut index = read_index(&folder);
        let hash = digest(bytes);
        if index
            .entries
            .last()
            .is_some_and(|last| last.hash == hash && last.size == size)
        {
            return Ok(None);
        }
        // A clock set back must not put a copy before the ones already kept.
        let time = index.entries.last().map_or(now, |last| now.max(last.time));
        let entry = Entry {
            id: index.next_id(time),
            time,
            reason,
            size,
            hash,
        };
        // The copies are of files that may be private, so nobody else enters.
        private_dir(&self.root)?;
        private_dir(&folder)?;
        vireo_fs::write_atomic_private(&snapshot_path(&folder, &entry.id), bytes)?;
        path.clone_into(&mut index.path);
        index.entries.push(entry.clone());
        let removed = expire(&mut index, limits, now);
        index.write(&folder)?;
        remove_copies(&folder, &removed);
        Ok(Some(entry))
    }

    /// The copies of the file at `path`, the latest first.
    ///
    /// # Errors
    /// Fails when the index exists and cannot be read.
    pub(crate) fn list(&self, path: &str) -> io::Result<Vec<Entry>> {
        let mut entries = Index::read(&self.folder(path))?.entries;
        entries.reverse();
        Ok(entries)
    }

    /// The bytes of the copy `id` of the file at `path`.
    ///
    /// # Errors
    /// Fails when the copy does not exist or cannot be read.
    pub(crate) fn read(&self, path: &str, id: &str) -> io::Result<Vec<u8>> {
        if !is_id(id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not the id of a copy",
            ));
        }
        std::fs::read(snapshot_path(&self.folder(path), id))
    }

    /// Forgets the copy `id` of the file at `path`, if there is one.
    ///
    /// # Errors
    /// Fails when the index cannot be written.
    pub(crate) fn delete(&self, path: &str, id: &str) -> io::Result<()> {
        let folder = self.folder(path);
        let mut index = Index::read(&folder)?;
        let before = index.entries.len();
        index.entries.retain(|entry| entry.id != id);
        if index.entries.len() == before {
            return Ok(());
        }
        index.write(&folder)?;
        remove_copies(&folder, &[id.to_owned()]);
        Ok(())
    }

    /// Applies the limits to every file's copies, drops the ones whose
    /// content is gone and the content no index lists, and removes the
    /// folders left empty.
    ///
    /// # Errors
    /// Fails when the root cannot be listed.
    pub(crate) fn prune(&self, limits: &Limits, now: u64) -> io::Result<()> {
        let folders = match std::fs::read_dir(&self.root) {
            Ok(folders) => folders,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err),
        };
        for folder in folders.flatten().map(|entry| entry.path()) {
            if folder.is_dir()
                && let Err(err) = prune_folder(&folder, limits, now)
            {
                tracing::debug!(folder = %folder.display(), "cannot prune the copies: {err}");
            }
        }
        Ok(())
    }
}

/// The index of `folder`; one that cannot be read is started over, since the
/// copies it listed are then cleared by [`Store::prune`].
fn read_index(folder: &Path) -> Index {
    Index::read(folder).unwrap_or_else(|err| {
        tracing::warn!(folder = %folder.display(), "the index of the copies is unreadable: {err}");
        Index::default()
    })
}

fn prune_folder(folder: &Path, limits: &Limits, now: u64) -> io::Result<()> {
    let mut index = Index::read(folder)?;
    let before = index.entries.len();
    let mut removed = expire(&mut index, limits, now);
    let (kept, lost): (Vec<_>, Vec<_>) = index
        .entries
        .drain(..)
        .partition(|entry| snapshot_path(folder, &entry.id).is_file());
    index.entries = kept;
    let changed = index.entries.len() != before;
    removed.extend(lost.into_iter().map(|entry| entry.id));
    if index.entries.is_empty() {
        return std::fs::remove_dir_all(folder);
    }
    if changed {
        index.write(folder)?;
    }
    remove_copies(folder, &removed);
    remove_unlisted(folder, &index);
    Ok(())
}

/// Removes the copies in `folder` that `index` does not list. Hidden files
/// are other writers' temporary files and are left alone.
fn remove_unlisted(folder: &Path, index: &Index) {
    let Ok(files) = std::fs::read_dir(folder) else {
        return;
    };
    for file in files.flatten().map(|file| file.path()) {
        let stem = file.file_stem().and_then(|stem| stem.to_str());
        let is_copy = file
            .extension()
            .is_some_and(|ext| ext == SNAPSHOT_EXTENSION);
        if is_copy && stem.is_some_and(|id| index.entries.iter().all(|entry| entry.id != id)) {
            let _ = std::fs::remove_file(&file);
        }
    }
}

/// Drops the copies past the age and count limits from `index`, returning
/// their ids.
fn expire(index: &mut Index, limits: &Limits, now: u64) -> Vec<String> {
    let oldest_kept = now.saturating_sub(limits.age);
    let mut removed = Vec::new();
    index.entries.retain(|entry| {
        let keep = entry.time >= oldest_kept;
        if !keep {
            removed.push(entry.id.clone());
        }
        keep
    });
    let excess = index.entries.len().saturating_sub(limits.copies);
    removed.extend(index.entries.drain(..excess).map(|entry| entry.id));
    removed
}

fn snapshot_path(folder: &Path, id: &str) -> PathBuf {
    folder.join(format!("{id}.{SNAPSHOT_EXTENSION}"))
}

fn remove_copies(folder: &Path, ids: &[String]) {
    for id in ids {
        if let Err(err) = std::fs::remove_file(snapshot_path(folder, id))
            && err.kind() != io::ErrorKind::NotFound
        {
            tracing::debug!(id, "cannot remove the copy: {err}");
        }
    }
}

/// Whether `id` is spelled as [`Index::next_id`] writes it, so it names a
/// file inside the folder and nothing else.
fn is_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|ch| ch.is_ascii_digit() || ch == '-')
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::super::index::INDEX_FILE;
    use super::*;

    const PATH: &str = "/work/src/lib.rs";

    fn store() -> (TempDir, Store) {
        let dir = TempDir::new().expect("temp dir");
        let store = Store::new(dir.path().join("history"));
        (dir, store)
    }

    fn keep(store: &Store, text: &str, now: u64) -> Option<Entry> {
        store
            .snapshot(
                PATH,
                text.as_bytes(),
                Reason::Saved,
                now,
                &Limits::default(),
            )
            .expect("kept")
    }

    /// What the index of the file at `path` lists, the oldest first.
    fn entries(store: &Store, path: &str) -> Vec<Entry> {
        Index::read(&store.folder(path)).expect("index").entries
    }

    /// The content of the copies of `PATH`, the oldest first.
    fn texts(store: &Store) -> Vec<String> {
        let folder = store.folder(PATH);
        entries(store, PATH)
            .iter()
            .map(|entry| {
                let bytes = std::fs::read(snapshot_path(&folder, &entry.id)).expect("copy");
                String::from_utf8(bytes).expect("text")
            })
            .collect()
    }

    #[test]
    fn a_copy_is_kept_with_what_the_index_says_about_it() {
        let (_dir, store) = store();
        let entry = keep(&store, "fn main() {}\n", 1_000).expect("a copy");
        assert_eq!(
            (entry.time, entry.size, entry.reason),
            (1_000, 13, Reason::Saved)
        );
        assert_eq!(entries(&store, PATH), std::slice::from_ref(&entry));
        assert_eq!(texts(&store), ["fn main() {}\n"]);
    }

    #[cfg(unix)]
    #[test]
    fn copies_and_their_folders_are_for_their_owner_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let (_dir, store) = store();
        let entry = keep(&store, "SECRET=1\n", 1_000).expect("a copy");
        let folder = store.folder(PATH);
        let mode = |path: &Path| {
            std::fs::metadata(path)
                .expect("a file")
                .permissions()
                .mode()
        };
        for path in [
            store.root.as_path(),
            folder.as_path(),
            &snapshot_path(&folder, &entry.id),
            &folder.join(INDEX_FILE),
        ] {
            assert_eq!(mode(path) & 0o077, 0, "{}", path.display());
        }
    }

    #[test]
    fn copies_are_kept_in_the_order_they_are_made() {
        let (_dir, store) = store();
        for (at, text) in [(10, "one"), (20, "two"), (30, "three")] {
            keep(&store, text, at);
        }
        assert_eq!(texts(&store), ["one", "two", "three"]);
    }

    #[test]
    fn a_copy_equal_to_the_last_one_is_skipped() {
        let (_dir, store) = store();
        assert!(keep(&store, "same", 10).is_some());
        assert!(keep(&store, "same", 20).is_none());
        assert_eq!(entries(&store, PATH).len(), 1);
        // Equal to an earlier copy, but not to the last: kept.
        assert!(keep(&store, "other", 30).is_some());
        assert!(keep(&store, "same", 40).is_some());
        assert_eq!(texts(&store), ["same", "other", "same"]);
    }

    #[test]
    fn files_over_the_size_limit_are_not_copied() {
        let (_dir, store) = store();
        let limits = Limits {
            bytes: 4,
            ..Limits::default()
        };
        let kept = |text: &str| {
            store
                .snapshot(PATH, text.as_bytes(), Reason::Saved, 1, &limits)
                .expect("no error")
        };
        assert!(kept("four").is_some());
        assert!(kept("fives").is_none());
        assert_eq!(entries(&store, PATH).len(), 1);
    }

    #[test]
    fn the_oldest_copies_go_past_the_count_limit() {
        let (_dir, store) = store();
        let limits = Limits {
            copies: 2,
            ..Limits::default()
        };
        for (at, text) in [(1, "a"), (2, "b"), (3, "c"), (4, "d")] {
            store
                .snapshot(PATH, text.as_bytes(), Reason::Saved, at, &limits)
                .expect("kept");
        }
        assert_eq!(texts(&store), ["c", "d"]);
        let files = std::fs::read_dir(store.folder(PATH))
            .expect("folder")
            .count();
        // Two copies and the index.
        assert_eq!(files, 3);
    }

    #[test]
    fn copies_past_the_age_limit_go_when_a_new_one_is_kept() {
        let (_dir, store) = store();
        let limits = Limits {
            age: 100,
            ..Limits::default()
        };
        for (at, text) in [(0, "old"), (50, "middle"), (180, "new")] {
            store
                .snapshot(PATH, text.as_bytes(), Reason::Saved, at, &limits)
                .expect("kept");
        }
        // At 180 only copies from 80 on are young enough.
        assert_eq!(texts(&store), ["new"]);
    }

    #[test]
    fn pruning_applies_the_limits_to_every_file_and_clears_what_is_left_over() {
        let (_dir, store) = store();
        let keep_at = |path: &str, text: &str, at: u64| {
            store
                .snapshot(path, text.as_bytes(), Reason::Saved, at, &Limits::default())
                .expect("kept");
        };
        keep_at("/a.rs", "old", 0);
        keep_at("/b.rs", "old", 0);
        keep_at("/b.rs", "new", 900);
        let folder = store.folder("/b.rs");
        std::fs::write(folder.join("000000000001-000.snap"), "stray").expect("written");
        let limits = Limits {
            age: 500,
            ..Limits::default()
        };
        store.prune(&limits, 1_000).expect("pruned");

        // Everything of /a.rs was too old, so its folder is gone.
        assert!(!store.folder("/a.rs").exists());
        assert_eq!(entries(&store, "/b.rs").len(), 1);
        let files: Vec<_> = std::fs::read_dir(&folder)
            .expect("folder")
            .map(|file| file.expect("entry").file_name())
            .collect();
        assert_eq!(files.len(), 2, "{files:?}");
    }

    #[test]
    fn pruning_drops_entries_whose_content_is_missing() {
        let (_dir, store) = store();
        let entry = keep(&store, "gone", 5).expect("a copy");
        keep(&store, "kept", 6);
        std::fs::remove_file(snapshot_path(&store.folder(PATH), &entry.id)).expect("removed");
        store.prune(&Limits::default(), 10).expect("pruned");
        assert_eq!(texts(&store), ["kept"]);
    }

    #[test]
    fn pruning_without_a_store_does_nothing() {
        let (_dir, store) = store();
        store.prune(&Limits::default(), 10).expect("nothing to do");
    }

    #[test]
    fn copies_are_listed_latest_first() {
        let (_dir, store) = store();
        for (at, text) in [(10, "one"), (20, "two"), (30, "three")] {
            keep(&store, text, at);
        }
        let listed = store.list(PATH).expect("listed");
        let times: Vec<u64> = listed.iter().map(|entry| entry.time).collect();
        assert_eq!(times, [30, 20, 10]);
        assert_eq!(store.read(PATH, &listed[0].id).expect("read"), b"three");
    }

    #[test]
    fn a_deleted_copy_is_gone_from_the_list_and_from_disk() {
        let (_dir, store) = store();
        let first = keep(&store, "first", 1).expect("a copy");
        keep(&store, "second", 2);
        store.delete(PATH, &first.id).expect("deleted");
        assert_eq!(texts(&store), ["second"]);
        assert!(store.read(PATH, &first.id).is_err());
        // Deleting it again is not an error.
        store.delete(PATH, &first.id).expect("already gone");
    }

    #[test]
    fn only_ids_of_copies_are_read() {
        let (_dir, store) = store();
        keep(&store, "text", 1);
        for id in ["", "..", "../index", "index.json", "a/b", "x"] {
            assert!(store.read(PATH, id).is_err(), "{id}");
        }
    }

    #[test]
    fn files_have_copies_of_their_own() {
        let (_dir, store) = store();
        let kept = |path: &str, text: &str| {
            store
                .snapshot(
                    path,
                    text.as_bytes(),
                    Reason::Reloaded,
                    1,
                    &Limits::default(),
                )
                .expect("kept");
        };
        kept("/a.rs", "a");
        kept("/b.rs", "b");
        assert_eq!(store.list("/a.rs").expect("listed").len(), 1);
        assert_eq!(
            store.list("/b.rs").expect("listed")[0].reason,
            Reason::Reloaded
        );
        assert_eq!(store.list("/c.rs").expect("listed"), vec![]);
    }

    #[test]
    fn a_broken_index_is_started_over() {
        let (_dir, store) = store();
        keep(&store, "before", 1);
        std::fs::write(store.folder(PATH).join(INDEX_FILE), "oops").expect("written");
        assert!(keep(&store, "after", 2).is_some());
        assert_eq!(texts(&store), ["after"]);
        // The copy the broken index lost track of is cleared by pruning.
        store.prune(&Limits::default(), 3).expect("pruned");
        let copies = std::fs::read_dir(store.folder(PATH))
            .expect("folder")
            .flatten()
            .filter(|file| file.path().extension().is_some_and(|ext| ext == "snap"))
            .count();
        assert_eq!(copies, 1);
    }

    #[test]
    fn the_index_remembers_where_the_file_lives() {
        let (_dir, store) = store();
        keep(&store, "text", 1);
        let index = Index::read(&store.folder(PATH)).expect("index");
        assert_eq!(index.path, PATH);
    }
}
