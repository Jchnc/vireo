//! The folders and workspaces opened lately, kept on disk for the start screen and in
//! memory for drawing it: the disk is read, and the folders checked, in the
//! background.
//!
//! Each folder remembers when it was opened and whether it is pinned.
//! Pinned folders stay at the top of the list and never fall off its end.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use vireo_ui::gpui::Context;

use super::Workspace;
use super::project::strip_verbatim;
use crate::accent::{self, Accent};
use crate::persist;
use crate::workspace_file::is_workspace_file;

/// Folders kept in the recent list besides the pinned ones.
const RECENT_LIMIT: usize = 10;
const RECENT_FILE: &str = "recent-folders.json";

/// Changes made since the list was last written, oldest first. A request
/// that replaces an earlier one in the writer's queue still carries the
/// changes of the earlier one.
static PENDING: Mutex<Vec<Change>> = Mutex::new(Vec::new());

fn recent_file() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join(RECENT_FILE))
}

/// Seconds since the Unix epoch.
pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// A folder of the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Folder {
    pub path: PathBuf,
    /// When it was last opened, in seconds since the Unix epoch; none for a
    /// folder an older version listed.
    pub opened: Option<u64>,
    pub pinned: bool,
    /// The branch it is on when it is a repository, found in the background.
    pub branch: Option<String>,
    /// The accent color the folder's settings give it, found in the background.
    pub accent: Option<Accent>,
}

impl Folder {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            ..Self::default()
        }
    }

    /// Whether the entry is a workspace file, which opens several folders, rather than a folder.
    pub(crate) fn is_workspace(&self) -> bool {
        is_workspace_file(&self.path)
    }
}

/// What the user did to the list.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Change {
    Opened(PathBuf, u64),
    Pinned(PathBuf, bool),
    Removed(PathBuf),
}

/// Applies `change` to `list`, which stays pinned folders first and each
/// group newest first, and as short as the list keeps.
fn apply(list: &mut Vec<Folder>, change: &Change) {
    match change {
        Change::Opened(path, at) => {
            // Another window opened it later, as a list read again shows.
            if list
                .iter()
                .any(|folder| folder.path == *path && folder.opened > Some(*at))
            {
                return;
            }
            let mut folder = take(list, path).unwrap_or_else(|| Folder::new(path.clone()));
            folder.opened = Some(*at);
            list.insert(0, folder);
        }
        Change::Pinned(path, pinned) => {
            if let Some(folder) = list.iter_mut().find(|folder| folder.path == *path) {
                folder.pinned = *pinned;
            }
        }
        Change::Removed(path) => {
            take(list, path);
        }
    }
    tidy(list);
}

/// Puts the pinned folders first, each group keeping its order, and drops
/// the unpinned ones past what the list keeps.
fn tidy(list: &mut Vec<Folder>) {
    list.sort_by_key(|folder| !folder.pinned);
    let mut unpinned = 0;
    list.retain(|folder| {
        unpinned += usize::from(!folder.pinned);
        folder.pinned || unpinned <= RECENT_LIMIT
    });
}

fn take(list: &mut Vec<Folder>, path: &Path) -> Option<Folder> {
    let at = list.iter().position(|folder| folder.path == path)?;
    Some(list.remove(at))
}

/// The recent folders as the window last knew them.
#[derive(Default)]
pub(super) struct Recent {
    /// Pinned folders first, then the others, newest first; empty until the
    /// first read finishes.
    folders: Vec<Folder>,
    /// What this window changed, which a read that was started earlier may
    /// not have seen.
    changes: Vec<Change>,
}

impl Recent {
    /// The folders to list.
    pub(super) fn folders(&self) -> &[Folder] {
        &self.folders
    }

    fn change(&mut self, change: Change) {
        apply(&mut self.folders, &change);
        self.changes.push(change);
    }

    /// Takes the folders `read` found, behind what this window changed since it began.
    fn loaded(&mut self, read: Vec<Folder>) {
        let mut folders = read;
        tidy(&mut folders);
        for change in &self.changes {
            apply(&mut folders, change);
        }
        self.folders = folders;
    }
}

impl Workspace {
    /// Reads the recent folders off the disk in the background, and checks
    /// that they still exist and which branch they are on, so drawing the
    /// start screen does none of it.
    pub(super) fn load_recent_folders(cx: &mut Context<Self>) {
        // What the folders that say nothing of it have: the user's setting.
        let fallback = crate::settings::settings(cx).workbench.accent_color;
        let reading = cx.background_executor().spawn(async move {
            let mut folders = recent_folders();
            for folder in &mut folders {
                if !folder.is_workspace() {
                    folder.branch = vireo_git::current_branch(&folder.path);
                    folder.accent = accent::of_folder(&folder.path, &fallback);
                }
            }
            folders
        });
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
        self.change_recent(Change::Opened(root.to_path_buf(), now()));
    }

    /// Pins `folder` to the top of the list, or lets it age like the others.
    pub(super) fn pin_recent_folder(
        &mut self,
        folder: &Path,
        pinned: bool,
        cx: &mut Context<Self>,
    ) {
        self.change_recent(Change::Pinned(folder.to_path_buf(), pinned));
        cx.notify();
    }

    /// Takes `folder` off the list; the folder itself stays on the disk.
    pub(super) fn forget_recent_folder(&mut self, folder: &Path, cx: &mut Context<Self>) {
        self.change_recent(Change::Removed(folder.to_path_buf()));
        cx.notify();
    }

    fn change_recent(&mut self, change: Change) {
        self.recent.change(change.clone());
        write_change(change);
    }
}

/// Applies `change` to the list on disk, in the background.
fn write_change(change: Change) {
    let Some(file) = recent_file() else {
        return;
    };
    PENDING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(change);
    persist::write(file, || {
        let changes = std::mem::take(&mut *PENDING.lock().unwrap_or_else(PoisonError::into_inner));
        let mut list = recent_folders();
        for change in &changes {
            apply(&mut list, change);
        }
        serde_json::to_vec_pretty(&list.iter().map(Stored::from).collect::<Vec<_>>())
            .map_err(std::io::Error::other)
    });
}

/// A folder as the file keeps it. Older versions kept the paths alone, which
/// are still read.
#[derive(Deserialize)]
#[serde(untagged)]
enum Read {
    Path(String),
    Entry(Stored),
}

#[derive(Serialize, Deserialize)]
struct Stored {
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    opened: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pinned: bool,
}

impl From<&Folder> for Stored {
    fn from(folder: &Folder) -> Self {
        Self {
            path: folder.path.to_string_lossy().into_owned(),
            opened: folder.opened,
            pinned: folder.pinned,
        }
    }
}

impl From<Read> for Stored {
    fn from(read: Read) -> Self {
        match read {
            Read::Path(path) => Self {
                path,
                opened: None,
                pinned: false,
            },
            Read::Entry(entry) => entry,
        }
    }
}

/// Recently opened local folders and workspace files that still exist, as the file lists them.
fn recent_folders() -> Vec<Folder> {
    let Some(text) = recent_file().and_then(|file| std::fs::read_to_string(file).ok()) else {
        return Vec::new();
    };
    let mut folders: Vec<Folder> = Vec::new();
    let saved = serde_json::from_str::<Vec<Read>>(&text).unwrap_or_default();
    for stored in saved.into_iter().map(Stored::from) {
        // Older versions saved some folders with a `\\?\` prefix.
        let path = strip_verbatim(PathBuf::from(stored.path));
        let exists = path.is_dir() || (is_workspace_file(&path) && path.is_file());
        if exists && folders.iter().all(|folder| folder.path != path) {
            folders.push(Folder {
                path,
                opened: stored.opened,
                pinned: stored.pinned,
                branch: None,
                accent: None,
            });
        }
    }
    folders
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, opened: u64, pinned: bool) -> Folder {
        Folder {
            path: PathBuf::from(name),
            opened: Some(opened),
            pinned,
            branch: None,
            accent: None,
        }
    }

    fn names(list: &[Folder]) -> Vec<&str> {
        list.iter()
            .map(|folder| folder.path.to_str().expect("text"))
            .collect()
    }

    fn opened(name: &str, at: u64) -> Change {
        Change::Opened(PathBuf::from(name), at)
    }

    #[test]
    fn a_workspace_file_is_told_from_a_folder_by_its_extension() {
        assert!(folder("/work/shop.vireo-workspace", 1, false).is_workspace());
        assert!(!folder("/work/shop", 1, false).is_workspace());
        // It lists, ages and pins like a folder.
        let mut list = vec![folder("/work/a", 1, false)];
        apply(&mut list, &opened("/work/shop.vireo-workspace", 5));
        apply(&mut list, &Change::Pinned("/work/a".into(), true));
        assert_eq!(names(&list), ["/work/a", "/work/shop.vireo-workspace"]);
    }

    #[test]
    fn the_newest_folder_goes_first_and_is_not_listed_twice() {
        let mut list = vec![folder("a", 1, false), folder("b", 2, false)];
        apply(&mut list, &opened("b", 9));
        apply(&mut list, &opened("x", 10));
        assert_eq!(names(&list), ["x", "b", "a"]);
        assert_eq!(list[1].opened, Some(9));
    }

    #[test]
    fn a_folder_keeps_its_branch_when_it_is_opened_again() {
        let mut list = vec![Folder {
            branch: Some("main".into()),
            ..folder("a", 1, false)
        }];
        apply(&mut list, &opened("a", 5));
        assert_eq!(list[0].branch.as_deref(), Some("main"));
    }

    #[test]
    fn an_older_opening_does_not_move_a_folder_another_window_opened_later() {
        let mut list = vec![folder("b", 9, false), folder("a", 5, false)];
        apply(&mut list, &opened("a", 3));
        assert_eq!(names(&list), ["b", "a"]);
        assert_eq!(list[1].opened, Some(5));
        // Opened again at the same moment it is still moved to the front.
        apply(&mut list, &opened("a", 5));
        assert_eq!(names(&list), ["a", "b"]);
    }

    #[test]
    fn pinned_folders_stay_above_the_newer_ones() {
        let mut list = vec![folder("a", 1, false), folder("b", 2, false)];
        apply(&mut list, &Change::Pinned("b".into(), true));
        apply(&mut list, &opened("a", 9));
        assert_eq!(names(&list), ["b", "a"]);
        apply(&mut list, &opened("b", 10));
        apply(&mut list, &opened("c", 11));
        assert_eq!(names(&list), ["b", "c", "a"]);
        apply(&mut list, &Change::Pinned("b".into(), false));
        assert_eq!(names(&list), ["b", "c", "a"]);
        assert!(!list[0].pinned);
    }

    #[test]
    fn a_removed_folder_is_gone() {
        let mut list = vec![folder("a", 1, false), folder("b", 2, true)];
        apply(&mut list, &Change::Removed("b".into()));
        apply(&mut list, &Change::Removed("missing".into()));
        assert_eq!(names(&list), ["a"]);
    }

    #[test]
    fn the_list_keeps_a_few_folders_and_every_pinned_one() {
        let mut list: Vec<Folder> = (0..20)
            .map(|n| folder(&format!("f{n}"), n, n == 19))
            .collect();
        apply(&mut list, &opened("new", 99));
        assert_eq!(list.len(), RECENT_LIMIT + 1);
        assert_eq!(list[0].path, PathBuf::from("f19"));
        assert_eq!(list[1].path, PathBuf::from("new"));
    }

    #[test]
    fn what_a_window_changed_while_the_disk_was_read_is_kept() {
        let mut recent = Recent::default();
        recent.change(opened("new", 7));
        recent.change(Change::Pinned("a".into(), true));
        recent.loaded(vec![folder("a", 1, false), folder("b", 2, false)]);
        assert_eq!(names(recent.folders()), ["a", "new", "b"]);
        assert!(recent.folders()[0].pinned);
    }

    #[test]
    fn a_list_read_from_the_disk_leads_with_its_pinned_folders() {
        let mut recent = Recent::default();
        recent.loaded(vec![
            folder("a", 3, false),
            folder("b", 2, true),
            folder("c", 1, false),
        ]);
        assert_eq!(names(recent.folders()), ["b", "a", "c"]);
    }

    #[test]
    fn older_lists_of_paths_are_read() {
        let read: Vec<Read> = serde_json::from_str(
            r#"["a", { "path": "b", "opened": 5, "pinned": true }, { "path": "c" }]"#,
        )
        .expect("both layouts");
        let stored: Vec<Stored> = read.into_iter().map(Stored::from).collect();
        assert_eq!(stored[0].opened, None);
        assert_eq!((stored[1].opened, stored[1].pinned), (Some(5), true));
        assert!(!stored[2].pinned);
        let text = serde_json::to_string(&stored[2]).expect("written");
        assert_eq!(text, r#"{"path":"c"}"#);
    }
}
