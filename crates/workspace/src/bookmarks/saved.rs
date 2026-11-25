//! The bookmarks of each folder, kept between runs in `state.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Bookmark, Bookmarks, MAX_PER_FOLDER};
use crate::view_state::same_path;

/// How many folders keep their bookmarks; the least recently used go first.
pub(crate) const MAX_FOLDERS: usize = 50;

/// The bookmarks of one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FileBookmarks {
    path: String,
    bookmarks: Vec<Bookmark>,
}

/// The bookmarks of one folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FolderBookmarks {
    folder: String,
    files: Vec<FileBookmarks>,
}

impl FolderBookmarks {
    fn of(folder: &str, bookmarks: &Bookmarks) -> Self {
        Self {
            folder: folder.to_owned(),
            files: bookmarks
                .files()
                .filter_map(|path| {
                    Some(FileBookmarks {
                        path: path.to_str()?.to_owned(),
                        bookmarks: bookmarks.of(path).to_vec(),
                    })
                })
                .collect(),
        }
    }
}

/// The bookmarks of the folders used lately, the latest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct SavedBookmarks {
    entries: Vec<FolderBookmarks>,
}

impl SavedBookmarks {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The bookmarks kept for `folder`.
    pub(crate) fn get(&self, folder: &Path) -> Bookmarks {
        let mut bookmarks = Bookmarks::default();
        let Some(folder) = folder.to_str() else {
            return bookmarks;
        };
        let Some(entry) = self
            .entries
            .iter()
            .find(|entry| same_path(&entry.folder, folder))
        else {
            return bookmarks;
        };
        for file in &entry.files {
            bookmarks.replace_file(&PathBuf::from(&file.path), file.bookmarks.clone());
        }
        bookmarks
    }

    /// Keeps `bookmarks` as those of `folder`, which then leads the folders;
    /// whether that differs from what was kept.
    pub(crate) fn record(&mut self, folder: &Path, bookmarks: &Bookmarks) -> bool {
        let Some(folder) = folder.to_str() else {
            return false;
        };
        let position = self
            .entries
            .iter()
            .position(|entry| same_path(&entry.folder, folder));
        let entry = FolderBookmarks::of(folder, bookmarks);
        if entry.files.is_empty() && position.is_none() {
            return false;
        }
        if position == Some(0) && self.entries[0] == entry {
            return false;
        }
        if let Some(at) = position {
            self.entries.remove(at);
        }
        if !entry.files.is_empty() {
            self.entries.insert(0, entry);
        }
        self.entries.truncate(MAX_FOLDERS);
        true
    }

    /// Keeps what a file edited by hand may have grown past the limits.
    pub(crate) fn truncate(&mut self) {
        self.entries.truncate(MAX_FOLDERS);
        for entry in &mut self.entries {
            let mut left = MAX_PER_FOLDER;
            for file in &mut entry.files {
                file.bookmarks.truncate(left);
                left -= file.bookmarks.len();
            }
            entry.files.retain(|file| !file.bookmarks.is_empty());
        }
        self.entries.retain(|entry| !entry.files.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder_with(file: &str, lines: &[usize]) -> Bookmarks {
        let mut bookmarks = Bookmarks::default();
        bookmarks.replace_file(
            Path::new(file),
            lines
                .iter()
                .map(|line| Bookmark::new(*line, "text"))
                .collect(),
        );
        bookmarks
    }

    #[test]
    fn the_bookmarks_of_a_folder_come_back_as_they_were_kept() {
        let mut saved = SavedBookmarks::default();
        let mut bookmarks = folder_with("/work/a/src/main.rs", &[3, 9]);
        bookmarks.set_label(Path::new("/work/a/src/main.rs"), 9, "entry");
        assert!(saved.record(Path::new("/work/a"), &bookmarks));
        assert_eq!(saved.get(Path::new("/work/a")), bookmarks);
        assert!(saved.get(Path::new("/work/b")).is_empty());
    }

    #[test]
    fn keeping_the_same_bookmarks_again_changes_nothing() {
        let mut saved = SavedBookmarks::default();
        let bookmarks = folder_with("/work/a/x.rs", &[1]);
        assert!(saved.record(Path::new("/work/a"), &bookmarks));
        assert!(!saved.record(Path::new("/work/a"), &bookmarks));
        // A folder that never had any is not written either.
        assert!(!saved.record(Path::new("/work/b"), &Bookmarks::default()));
        assert!(!saved.is_empty());
    }

    #[test]
    fn a_folder_with_none_left_is_forgotten() {
        let mut saved = SavedBookmarks::default();
        saved.record(Path::new("/work/a"), &folder_with("/work/a/x.rs", &[1]));
        assert!(saved.record(Path::new("/work/a"), &Bookmarks::default()));
        assert!(saved.is_empty());
    }

    #[test]
    fn the_folder_used_last_leads_and_the_oldest_are_dropped() {
        let mut saved = SavedBookmarks::default();
        for index in 0..=MAX_FOLDERS {
            let folder = format!("/work/{index}");
            saved.record(
                Path::new(&folder),
                &folder_with(&format!("{folder}/x.rs"), &[1]),
            );
        }
        assert_eq!(saved.entries.len(), MAX_FOLDERS);
        assert!(saved.get(Path::new("/work/0")).is_empty());
        assert!(!saved.get(Path::new("/work/1")).is_empty());
        // Using an old one again brings it to the front.
        saved.record(Path::new("/work/1"), &folder_with("/work/1/y.rs", &[2]));
        assert_eq!(saved.entries[0].folder, "/work/1");
    }

    #[test]
    fn what_a_file_edited_by_hand_has_too_many_of_is_cut() {
        let mut saved = SavedBookmarks::default();
        let lines: Vec<usize> = (0..MAX_PER_FOLDER).collect();
        let mut bookmarks = folder_with("/work/a/one.rs", &lines);
        bookmarks.absorb(folder_with("/work/a/two.rs", &[1, 2, 3]));
        saved
            .entries
            .push(FolderBookmarks::of("/work/a", &bookmarks));
        saved.truncate();
        assert_eq!(saved.get(Path::new("/work/a")).len(), MAX_PER_FOLDER);
    }

    #[test]
    fn saved_bookmarks_are_a_list_of_folders_and_older_files_load_without_them() {
        let mut saved = SavedBookmarks::default();
        saved.record(Path::new("/work/a"), &folder_with("/work/a/x.rs", &[4]));
        let json = serde_json::to_string(&saved).expect("serializes");
        assert!(json.starts_with(r#"[{"folder":"/work/a""#), "{json}");
        let loaded: SavedBookmarks = serde_json::from_str(&json).expect("reads");
        assert_eq!(loaded, saved);
    }
}
