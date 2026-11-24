//! What a file watcher reports, however it learns of it: from the operating
//! system on a local disk or by looking at a remote host.

use std::collections::BTreeMap;
use std::path::PathBuf;

/// What happened to a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    /// The path appeared, including the destination of a rename.
    Created,
    /// The path's contents or metadata changed.
    Modified,
    /// The path disappeared, including the source of a rename.
    Removed,
}

/// A net change to one absolute path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathChange {
    /// Absolute path, built from the watched root.
    pub path: PathBuf,
    /// What happened to it.
    pub kind: ChangeKind,
}

/// Folds a stream of changes into one net change per path.
///
/// A path that appears and disappears within a batch is not reported at all,
/// and a file that is removed and created again (as editors that save
/// through a temporary file do) counts as modified.
#[derive(Debug, Default)]
pub struct ChangeBatch {
    changes: BTreeMap<PathBuf, ChangeKind>,
}

impl ChangeBatch {
    /// Takes in what happened to `path` after everything recorded so far.
    pub fn record(&mut self, path: PathBuf, kind: ChangeKind) {
        match merge(self.changes.get(&path).copied(), kind) {
            Some(merged) => {
                self.changes.insert(path, merged);
            }
            None => {
                self.changes.remove(&path);
            }
        }
    }

    /// Whether nothing worth reporting has been recorded.
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// The net changes, ordered by path, leaving the batch empty.
    pub fn take(&mut self) -> Vec<PathChange> {
        std::mem::take(&mut self.changes)
            .into_iter()
            .map(|(path, kind)| PathChange { path, kind })
            .collect()
    }
}

/// Combines the change already recorded for a path with a newer one.
///
/// `None` means the two cancel out: the path came and went within the batch.
fn merge(previous: Option<ChangeKind>, next: ChangeKind) -> Option<ChangeKind> {
    use ChangeKind::{Created, Modified, Removed};

    match (previous, next) {
        (None, next) => Some(next),
        (Some(Created), Removed) => None,
        (Some(Created), Created | Modified) => Some(Created),
        // Editors that save through a temporary file remove and recreate the
        // target; to a reader of the file that is an in-place change.
        (Some(Removed | Modified), Created | Modified) => Some(Modified),
        (Some(Removed | Modified), Removed) => Some(Removed),
    }
}

#[cfg(test)]
mod tests {
    use super::ChangeKind::{Created, Modified, Removed};
    use super::*;

    #[test]
    fn merge_collapses_event_sequences() {
        assert_eq!(merge(None, Modified), Some(Modified));
        assert_eq!(merge(Some(Created), Modified), Some(Created));
        assert_eq!(merge(Some(Created), Removed), None);
        assert_eq!(merge(Some(Removed), Created), Some(Modified));
        assert_eq!(merge(Some(Modified), Removed), Some(Removed));
        assert_eq!(merge(Some(Modified), Modified), Some(Modified));
    }

    #[test]
    fn batches_keep_one_net_change_per_path() {
        let mut batch = ChangeBatch::default();
        assert!(batch.is_empty());
        batch.record("b".into(), Created);
        batch.record("a".into(), Modified);
        batch.record("b".into(), Modified);
        batch.record("gone".into(), Created);
        batch.record("gone".into(), Removed);
        assert!(!batch.is_empty());
        let paths: Vec<_> = batch
            .take()
            .into_iter()
            .map(|change| (change.path, change.kind))
            .collect();
        assert_eq!(paths, [("a".into(), Modified), ("b".into(), Created)]);
        assert!(batch.is_empty());
    }
}
