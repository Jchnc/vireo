//! The breakpoints of each folder, and the kinds of exceptions it stops on, kept between runs
//! in `state.json`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vireo_dap::{Breakpoint, Breakpoints};

use crate::view_state::same_path;

/// How many folders keep their breakpoints; the least recently used go first.
pub(crate) const MAX_FOLDERS: usize = 50;

/// How many breakpoints a folder keeps, across its files.
pub(crate) const MAX_BREAKPOINTS: usize = 500;

/// The breakpoints of one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FileBreakpoints {
    path: String,
    breakpoints: Vec<Breakpoint>,
}

/// The breakpoints of one folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FolderBreakpoints {
    folder: String,
    files: Vec<FileBreakpoints>,
}

impl FolderBreakpoints {
    fn of(folder: &str, breakpoints: &Breakpoints) -> Self {
        Self {
            folder: folder.to_owned(),
            files: breakpoints
                .files()
                .filter_map(|path| {
                    Some(FileBreakpoints {
                        path: path.to_str()?.to_owned(),
                        breakpoints: breakpoints.saved(path),
                    })
                })
                .collect(),
        }
    }
}

/// The breakpoints of the folders used lately, the latest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct SavedBreakpoints {
    entries: Vec<FolderBreakpoints>,
}

impl SavedBreakpoints {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The breakpoints kept for `folder`.
    pub(crate) fn get(&self, folder: &Path) -> Breakpoints {
        let mut breakpoints = Breakpoints::default();
        let Some(folder) = folder.to_str() else {
            return breakpoints;
        };
        let Some(entry) = self
            .entries
            .iter()
            .find(|entry| same_path(&entry.folder, folder))
        else {
            return breakpoints;
        };
        for file in &entry.files {
            breakpoints.replace_file(&PathBuf::from(&file.path), file.breakpoints.clone());
        }
        breakpoints
    }

    /// Keeps `breakpoints` as those of `folder`, which then leads the folders; whether that
    /// differs from what was kept.
    pub(crate) fn record(&mut self, folder: &Path, breakpoints: &Breakpoints) -> bool {
        let Some(folder) = folder.to_str() else {
            return false;
        };
        let position = self
            .entries
            .iter()
            .position(|entry| same_path(&entry.folder, folder));
        let entry = FolderBreakpoints::of(folder, breakpoints);
        if entry.files.is_empty() && position.is_none() {
            return false;
        }
        if position.is_some_and(|at| self.entries[at] == entry) && position == Some(0) {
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
            let mut left = MAX_BREAKPOINTS;
            for file in &mut entry.files {
                file.breakpoints.truncate(left);
                left -= file.breakpoints.len();
            }
            entry.files.retain(|file| !file.breakpoints.is_empty());
        }
        self.entries.retain(|entry| !entry.files.is_empty());
    }
}

/// The kinds of exceptions a folder's programs are stopped on, as each adapter names them: the
/// choice made in the list of breakpoints, which the adapters' own defaults do not decide.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FolderFilters {
    folder: String,
    /// The `filter` of each kind that is on, by adapter.
    adapters: BTreeMap<String, Vec<String>>,
}

/// The exceptions to stop on in the folders used lately, the latest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct SavedExceptionFilters {
    entries: Vec<FolderFilters>,
}

impl SavedExceptionFilters {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The kinds of exceptions chosen for `adapter` in `folder`, if any were.
    pub(crate) fn get(&self, folder: &Path, adapter: &str) -> Option<Vec<String>> {
        let folder = folder.to_str()?;
        self.entries
            .iter()
            .find(|entry| same_path(&entry.folder, folder))
            .and_then(|entry| entry.adapters.get(adapter))
            .cloned()
    }

    /// Keeps `filters` as the choice for `adapter` in `folder`, which then leads the folders;
    /// whether that differs from what was kept.
    pub(crate) fn record(&mut self, folder: &Path, adapter: &str, filters: &[String]) -> bool {
        let Some(folder) = folder.to_str() else {
            return false;
        };
        let position = self
            .entries
            .iter()
            .position(|entry| same_path(&entry.folder, folder));
        let known = position.and_then(|at| self.entries[at].adapters.get(adapter));
        if known.is_some_and(|known| known == filters) && position == Some(0) {
            return false;
        }
        let mut entry = position.map_or_else(
            || FolderFilters {
                folder: folder.to_owned(),
                adapters: BTreeMap::new(),
            },
            |at| self.entries.remove(at),
        );
        entry.adapters.insert(adapter.to_owned(), filters.to_vec());
        self.entries.insert(0, entry);
        self.entries.truncate(MAX_FOLDERS);
        true
    }

    /// Keeps what a file edited by hand may have grown past the limits.
    pub(crate) fn truncate(&mut self) {
        self.entries.truncate(MAX_FOLDERS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filters(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_exceptions_chosen_come_back_by_folder_and_adapter() {
        let mut saved = SavedExceptionFilters::default();

        assert!(saved.record(
            Path::new("/work/a"),
            "js-debug",
            &filters(&["all", "uncaught"])
        ));
        assert!(saved.record(Path::new("/work/a"), "debugpy", &filters(&[])));
        assert!(saved.record(Path::new("/work/b"), "js-debug", &filters(&["uncaught"])));

        let folder = Path::new("/work/a");
        assert_eq!(
            saved.get(folder, "js-debug"),
            Some(filters(&["all", "uncaught"]))
        );
        // Choosing none at all is a choice, which differs from never having chosen.
        assert_eq!(saved.get(folder, "debugpy"), Some(Vec::new()));
        assert_eq!(saved.get(folder, "codelldb"), None);
        assert_eq!(saved.get(Path::new("/work/c"), "js-debug"), None);
        assert_eq!(saved.entries[0].folder, "/work/b");
    }

    #[test]
    fn choosing_what_is_chosen_changes_nothing() {
        let mut saved = SavedExceptionFilters::default();
        saved.record(Path::new("/work/a"), "js-debug", &filters(&["uncaught"]));

        assert!(!saved.record(Path::new("/work/a"), "js-debug", &filters(&["uncaught"])));
        assert!(saved.record(Path::new("/work/a"), "js-debug", &filters(&["all"])));
    }

    #[test]
    fn the_file_holds_the_choices_by_adapter() {
        let mut saved = SavedExceptionFilters::default();
        saved.record(Path::new("/work/a"), "js-debug", &filters(&["uncaught"]));

        let json = serde_json::to_string(&saved).unwrap_or_default();

        assert_eq!(
            json,
            r#"[{"folder":"/work/a","adapters":{"js-debug":["uncaught"]}}]"#
        );
        assert_eq!(serde_json::from_str(&json).ok(), Some(saved));
    }

    fn breakpoints(lines: &[usize]) -> Breakpoints {
        let mut breakpoints = Breakpoints::default();
        for line in lines {
            breakpoints.set(Path::new("/work/a/src/main.rs"), Breakpoint::new(*line));
        }
        breakpoints
    }

    #[test]
    fn breakpoints_come_back_by_folder() {
        let mut saved = SavedBreakpoints::default();
        let mut conditional = breakpoints(&[4, 9]);
        conditional.set(
            Path::new("/work/a/src/lib.rs"),
            Breakpoint {
                condition: Some("n > 2".to_owned()),
                ..Breakpoint::new(1)
            },
        );

        assert!(saved.record(Path::new("/work/a"), &conditional));
        assert!(saved.record(Path::new("/work/b"), &breakpoints(&[2])));

        assert_eq!(saved.get(Path::new("/work/a")), conditional);
        assert_eq!(saved.get(Path::new("/work/b")), breakpoints(&[2]));
        assert!(saved.get(Path::new("/work/c")).is_empty());
        assert_eq!(saved.entries[0].folder, "/work/b");
    }

    #[test]
    fn saving_what_is_kept_already_changes_nothing() {
        let mut saved = SavedBreakpoints::default();
        assert!(!saved.record(Path::new("/work/a"), &Breakpoints::default()));
        assert!(saved.record(Path::new("/work/a"), &breakpoints(&[4])));

        assert!(!saved.record(Path::new("/work/a"), &breakpoints(&[4])));
        assert!(saved.record(Path::new("/work/a"), &breakpoints(&[4, 5])));
    }

    #[test]
    fn a_folder_without_breakpoints_is_forgotten() {
        let mut saved = SavedBreakpoints::default();
        saved.record(Path::new("/work/a"), &breakpoints(&[4]));

        assert!(saved.record(Path::new("/work/a"), &Breakpoints::default()));

        assert!(saved.is_empty());
    }

    #[test]
    fn written_by_hand_it_is_cut_to_the_limits() {
        let lines: Vec<usize> = (1..=MAX_BREAKPOINTS + 20).collect();
        let mut saved = SavedBreakpoints::default();
        saved.record(Path::new("/work/a"), &breakpoints(&lines));

        saved.truncate();

        assert_eq!(
            saved.get(Path::new("/work/a")).all().count(),
            MAX_BREAKPOINTS
        );
    }

    #[test]
    fn the_file_holds_only_what_differs_from_the_default() {
        let mut saved = SavedBreakpoints::default();
        saved.record(Path::new("/work/a"), &breakpoints(&[7]));

        let json = serde_json::to_string(&saved).unwrap_or_default();

        assert_eq!(
            json,
            r#"[{"folder":"/work/a","files":[{"path":"/work/a/src/main.rs","breakpoints":[{"line":7}]}]}]"#
        );
    }
}
