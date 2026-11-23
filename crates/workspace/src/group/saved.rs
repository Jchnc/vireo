//! Tab groups kept by name in a folder, to be opened again later: their
//! look and the files they held.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{GroupIcon, Kept, Look, TabGroupColor};
use crate::view_state::same_path;

/// How many folders keep groups.
pub(crate) const MAX_FOLDERS: usize = 50;

/// How many groups a folder keeps.
pub(crate) const MAX_PER_FOLDER: usize = 30;

/// A tab group kept for later.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SavedGroup {
    pub name: String,
    #[serde(default)]
    pub color: TabGroupColor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<GroupIcon>,
    pub files: Vec<PathBuf>,
}

impl SavedGroup {
    /// How the group looks when it is opened again: open, and not locked.
    pub(crate) fn kept(&self) -> Kept {
        Kept {
            look: Look {
                name: self.name.clone(),
                color: self.color,
                icon: self.icon,
            },
            collapsed: false,
            locked: false,
        }
    }
}

/// The groups kept in one folder, the latest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct FolderGroups {
    folder: String,
    groups: Vec<SavedGroup>,
}

/// The groups kept in each folder, folders used last first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct SavedGroups {
    entries: Vec<FolderGroups>,
}

impl SavedGroups {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The groups kept in `folder`, the latest first.
    pub(crate) fn get(&self, folder: &Path) -> &[SavedGroup] {
        let Some(folder) = folder.to_str() else {
            return &[];
        };
        self.entries
            .iter()
            .find(|entry| same_path(&entry.folder, folder))
            .map_or(&[], |entry| &entry.groups)
    }

    /// Keeps `group` in `folder`, in place of the one of the same name, and
    /// ahead of the others.
    pub(crate) fn save(&mut self, folder: &Path, group: SavedGroup) {
        let Some(folder) = folder.to_str() else {
            return;
        };
        let mut entry = match self
            .entries
            .iter()
            .position(|entry| same_path(&entry.folder, folder))
        {
            Some(at) => self.entries.remove(at),
            None => FolderGroups {
                folder: folder.to_owned(),
                groups: Vec::new(),
            },
        };
        entry
            .groups
            .retain(|kept| !kept.name.eq_ignore_ascii_case(&group.name));
        entry.groups.insert(0, group);
        entry.groups.truncate(MAX_PER_FOLDER);
        self.entries.insert(0, entry);
        self.entries.truncate(MAX_FOLDERS);
    }

    /// Keeps what a file edited by hand may have grown past the limits.
    pub(crate) fn truncate(&mut self) {
        self.entries.truncate(MAX_FOLDERS);
        for entry in &mut self.entries {
            entry.groups.truncate(MAX_PER_FOLDER);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(name: &str, files: &[&str]) -> SavedGroup {
        SavedGroup {
            name: name.to_owned(),
            color: TabGroupColor::Green,
            icon: Some(GroupIcon::Rocket),
            files: files.iter().map(PathBuf::from).collect(),
        }
    }

    #[test]
    fn groups_are_kept_by_folder_latest_first() {
        let mut saved = SavedGroups::default();
        saved.save(Path::new("/work/a"), group("api", &["a.rs"]));
        saved.save(Path::new("/work/a"), group("ui", &["b.rs"]));
        saved.save(Path::new("/work/b"), group("docs", &["c.md"]));
        let names = |folder: &str| -> Vec<String> {
            saved
                .get(Path::new(folder))
                .iter()
                .map(|group| group.name.clone())
                .collect()
        };
        assert_eq!(names("/work/a"), ["ui", "api"]);
        assert_eq!(names("/work/b"), ["docs"]);
        assert_eq!(names("/work/c"), Vec::<String>::new());
        assert_eq!(saved.entries[0].folder, "/work/b");
    }

    #[test]
    fn saving_a_name_again_replaces_the_group() {
        let mut saved = SavedGroups::default();
        let folder = Path::new("/work/a");
        saved.save(folder, group("api", &["a.rs"]));
        saved.save(folder, group("ui", &["b.rs"]));
        saved.save(folder, group("API", &["a.rs", "c.rs"]));
        let kept = saved.get(folder);
        assert_eq!(kept.len(), 2);
        assert_eq!((kept[0].name.as_str(), kept[0].files.len()), ("API", 2));
        assert_eq!(kept[1].name, "ui");
    }

    #[test]
    fn a_folder_keeps_a_few_groups_and_a_few_folders_are_kept() {
        let mut saved = SavedGroups::default();
        for n in 0..MAX_PER_FOLDER + 5 {
            saved.save(Path::new("/work/a"), group(&format!("g{n}"), &[]));
        }
        assert_eq!(saved.get(Path::new("/work/a")).len(), MAX_PER_FOLDER);
        assert_eq!(saved.get(Path::new("/work/a"))[0].name, "g34");
        for n in 0..MAX_FOLDERS + 5 {
            saved.save(Path::new(&format!("/work/{n}")), group("g", &[]));
        }
        assert_eq!(saved.entries.len(), MAX_FOLDERS);
        assert_eq!(saved.get(Path::new("/work/a")), &[] as &[SavedGroup]);
    }

    #[test]
    fn a_group_comes_back_as_it_was_written() {
        let mut saved = SavedGroups::default();
        saved.save(Path::new("/work/a"), group("api", &["a.rs", "b.rs"]));
        let text = serde_json::to_string(&saved).expect("serializes");
        assert!(text.contains(r#""icon":"rocket""#), "{text}");
        let back: SavedGroups = serde_json::from_str(&text).expect("parses");
        assert_eq!(back, saved);
        let kept = back.get(Path::new("/work/a"))[0].kept();
        assert_eq!(kept.look.name, "api");
        assert_eq!(kept.look.icon, Some(GroupIcon::Rocket));
        assert!(!kept.collapsed && !kept.locked);
    }

    #[test]
    fn a_group_written_before_icons_has_none() {
        let saved: SavedGroups = serde_json::from_str(
            r#"[{ "folder": "/work/a", "groups": [{ "name": "api", "color": "red", "files": ["a.rs"] }] }]"#,
        )
        .expect("an older file");
        let group = &saved.get(Path::new("/work/a"))[0];
        assert_eq!((group.icon, group.color), (None, TabGroupColor::Red));
        let plain = serde_json::to_string(&saved).expect("serializes");
        assert!(!plain.contains("icon"), "{plain}");
    }

    #[test]
    fn a_group_needs_only_a_name_and_its_files() {
        let group: SavedGroup =
            serde_json::from_str(r#"{ "name": "x", "files": [] }"#).expect("parses");
        assert_eq!(group.color, TabGroupColor::Blue);
    }
}
