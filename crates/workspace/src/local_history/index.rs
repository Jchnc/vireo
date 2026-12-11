//! What is written beside a file's copies: where the file lives and what
//! each copy is.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Name of the index inside a file's folder.
pub(super) const INDEX_FILE: &str = "index.json";

/// Why a copy was kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reason {
    /// The file on disk, as a save was about to replace it.
    Saved,
    /// The text of the editor, as a change on disk was about to replace it.
    Reloaded,
    /// The file on disk, as discarding changes was about to replace it.
    Reverted,
    /// The text of the editor, as restoring a copy was about to replace it.
    Restored,
}

impl Reason {
    /// The word the list shows.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Saved => "Saved",
            Self::Reloaded => "Reloaded",
            Self::Reverted => "Reverted",
            Self::Restored => "Restored",
        }
    }
}

/// One kept copy of a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    /// Names the copy in the file's folder; later copies sort after earlier ones.
    pub id: String,
    /// When it was kept, in seconds since the Unix epoch.
    pub time: u64,
    pub reason: Reason,
    /// Size of the copy in bytes.
    pub size: u64,
    /// Digest of the content, to skip a copy equal to the last one.
    pub hash: String,
}

/// The index of one file: its path as it was given, and its copies,
/// oldest first.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Index {
    pub path: String,
    pub entries: Vec<Entry>,
}

impl Index {
    /// Reads the index in `dir`; a missing one is an empty index.
    ///
    /// # Errors
    /// Fails when the file cannot be read or does not parse.
    pub(super) fn read(dir: &Path) -> io::Result<Self> {
        match std::fs::read(dir.join(INDEX_FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err),
        }
    }

    /// Writes the index into `dir`, replacing the one there.
    ///
    /// # Errors
    /// Fails when the folder or the file cannot be written.
    pub(super) fn write(&self, dir: &Path) -> io::Result<()> {
        super::store::private_dir(dir)?;
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        vireo_fs::write_atomic_private(&dir.join(INDEX_FILE), &bytes)
    }

    /// The id for a copy kept at `time`: unique among the copies, and after
    /// every earlier one.
    pub(super) fn next_id(&self, time: u64) -> String {
        let latest = self.entries.last().map_or(0, |entry| entry.time).max(time);
        let sequence = self
            .entries
            .iter()
            .filter(|entry| entry.time == latest)
            .count();
        format!("{latest:012}-{sequence:03}")
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn entry(id: &str, time: u64) -> Entry {
        Entry {
            id: id.into(),
            time,
            reason: Reason::Saved,
            size: 3,
            hash: "abc".into(),
        }
    }

    #[test]
    fn an_index_reads_back_as_it_was_written() {
        let dir = TempDir::new().expect("temp dir");
        let index = Index {
            path: "/work/a.rs".into(),
            entries: vec![entry("1", 10), entry("2", 20)],
        };
        index.write(&dir.path().join("nested")).expect("written");
        assert_eq!(
            Index::read(&dir.path().join("nested")).expect("read"),
            index
        );
    }

    #[test]
    fn a_missing_index_is_empty_and_a_broken_one_is_an_error() {
        let dir = TempDir::new().expect("temp dir");
        assert_eq!(Index::read(dir.path()).expect("empty"), Index::default());
        std::fs::write(dir.path().join(INDEX_FILE), "{ not json").expect("written");
        assert!(Index::read(dir.path()).is_err());
    }

    #[test]
    fn reasons_are_written_in_snake_case() {
        let json = serde_json::to_string(&Reason::Reloaded).expect("serializes");
        assert_eq!(json, "\"reloaded\"");
    }

    #[test]
    fn ids_are_unique_and_sort_after_earlier_ones() {
        let mut index = Index::default();
        let mut ids = Vec::new();
        for time in [100, 100, 100, 101] {
            let id = index.next_id(time);
            index.entries.push(entry(&id, time));
            ids.push(id);
        }
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted, ids);
    }

    #[test]
    fn a_clock_that_went_back_still_sorts_after_the_last_copy() {
        let mut index = Index::default();
        index.entries.push(entry(&index.next_id(500), 500));
        let id = index.next_id(100);
        assert!(id > index.entries[0].id, "{id}");
    }
}
