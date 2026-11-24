//! A folder tree in memory, for testing what walks the folders of a project.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vireo_project::{DirEntry, EntryKind};

/// Folders and files by the folder they are in, as a listing answers for them.
#[derive(Default)]
pub(super) struct Disk(HashMap<PathBuf, Vec<DirEntry>>);

impl Disk {
    fn add(&mut self, dir: &str, name: &str, kind: EntryKind) -> &mut DirEntry {
        let dir = PathBuf::from(dir);
        let entries = self.0.entry(dir.clone()).or_default();
        entries.push(DirEntry {
            name: name.to_owned(),
            path: dir.join(name),
            kind,
            is_symlink: false,
            ignored: false,
            hidden: false,
        });
        entries.last_mut().expect("just added")
    }

    /// Puts a file called `name` in `dir`.
    pub(super) fn file(&mut self, dir: &str, name: &str) -> &mut DirEntry {
        self.add(dir, name, EntryKind::File)
    }

    /// Puts a folder called `name` in `dir`.
    pub(super) fn dir(&mut self, dir: &str, name: &str) -> &mut DirEntry {
        self.add(dir, name, EntryKind::Dir)
    }

    /// What `dir` holds, in the order it was filled.
    pub(super) fn list(&self, dir: &Path) -> Vec<DirEntry> {
        self.0.get(dir).cloned().unwrap_or_default()
    }
}
