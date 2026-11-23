//! The folders opened lately, kept on disk for the start screen and in
//! memory for drawing it: the disk is read, and the folders checked, in the
//! background.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use vireo_ui::gpui::Context;

use super::Workspace;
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

/// The recent folders as the window last knew them.
#[derive(Default)]
pub(super) struct Recent {
    /// Newest first; empty until the first read finishes.
    folders: Vec<PathBuf>,
    /// Folders opened by this window, oldest first, which a read that was
    /// started earlier may not have seen.
    opened: Vec<PathBuf>,
}

impl Recent {
    /// The folders to list, newest first.
    pub(super) fn folders(&self) -> &[PathBuf] {
        &self.folders
    }

    /// Puts `root` first.
    fn opened(&mut self, root: &Path) {
        self.opened.push(root.to_path_buf());
        self.folders = merged(std::mem::take(&mut self.folders), vec![root.to_path_buf()]);
    }

    /// Takes the folders `read` found, behind those opened since it began.
    fn loaded(&mut self, read: Vec<PathBuf>) {
        self.folders = merged(read, self.opened.clone());
    }
}

impl Workspace {
    /// Reads the recent folders off the disk in the background, and checks
    /// that they still exist, so drawing the start screen does neither.
    pub(super) fn load_recent_folders(cx: &mut Context<Self>) {
        let reading = cx.background_executor().spawn(async { recent_folders() });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.recent.loaded(read);
                cx.notify();
            });
        })
        .detach();
    }

    /// Notes that `root` was opened: it leads the list at once and goes to
    /// the disk in the background.
    pub(super) fn remember_recent_folder(&mut self, root: &Path) {
        self.recent.opened(root);
        remember_folder(root);
    }
}

/// Puts `root` first in the recent folders list on disk, in the background.
fn remember_folder(root: &Path) {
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
fn recent_folders() -> Vec<PathBuf> {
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
    fn a_folder_opened_while_the_disk_was_read_stays_first() {
        let mut recent = Recent::default();
        recent.opened(Path::new("new"));
        recent.loaded(paths(&["a", "b"]));
        assert_eq!(recent.folders(), paths(&["new", "a", "b"]));
        recent.opened(Path::new("a"));
        assert_eq!(recent.folders(), paths(&["a", "new", "b"]));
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
