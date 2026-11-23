//! The folders opened lately, kept on disk for the start screen.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use super::project::strip_verbatim;
use crate::persist;

/// Folders kept in the recent list.
const RECENT_LIMIT: usize = 10;
const RECENT_FILE: &str = "recent-folders.json";

/// Folders opened since the list was last written, oldest first. A request
/// that replaces an earlier one in the writer's queue still carries the
/// folders of the earlier one.
static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn recent_file() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join(RECENT_FILE))
}

/// Puts `root` first in the recent folders list on disk, in the background.
pub(crate) fn remember_folder(root: &Path) {
    let Some(file) = recent_file() else {
        return;
    };
    OPENED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(root.to_path_buf());
    persist::write(file, || {
        let opened = std::mem::take(&mut *OPENED.lock().unwrap_or_else(PoisonError::into_inner));
        let list: Vec<String> = merged(recent_folders(), opened)
            .iter()
            .map(|folder| folder.to_string_lossy().into_owned())
            .collect();
        serde_json::to_vec_pretty(&list).map_err(std::io::Error::other)
    });
}

/// `opened`, which is oldest first, ahead of `saved`, without repeats and
/// no longer than the list keeps.
fn merged(saved: Vec<PathBuf>, opened: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = Vec::new();
    for folder in opened.into_iter().rev().chain(saved) {
        if !list.contains(&folder) {
            list.push(folder);
        }
    }
    list.truncate(RECENT_LIMIT);
    list
}

/// Recently opened local folders that still exist, newest first.
pub(crate) fn recent_folders() -> Vec<PathBuf> {
    let Some(text) = recent_file().and_then(|file| std::fs::read_to_string(file).ok()) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = Vec::new();
    // Older versions saved some folders with a `\\?\` prefix.
    let saved = serde_json::from_str::<Vec<String>>(&text).unwrap_or_default();
    for folder in saved.into_iter().map(|f| strip_verbatim(PathBuf::from(f))) {
        if folder.is_dir() && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn the_newest_folder_goes_first_and_is_not_listed_twice() {
        let list = merged(paths(&["a", "b", "c"]), paths(&["c", "x", "b"]));
        assert_eq!(list, paths(&["b", "x", "c", "a"]));
    }

    #[test]
    fn the_list_keeps_a_few_folders() {
        let saved: Vec<PathBuf> = (0..20).map(|n| PathBuf::from(format!("f{n}"))).collect();
        let list = merged(saved, paths(&["new"]));
        assert_eq!(list.len(), RECENT_LIMIT);
        assert_eq!(list[0], PathBuf::from("new"));
        assert_eq!(list[1], PathBuf::from("f0"));
    }
}
