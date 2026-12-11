//! The file a workspace of several folders is saved in: `<name>.vireo-workspace`.
//!
//! It is JSON with the folders of the window, each with an optional name to
//! show instead of the folder's own, and settings that hold for all of them:
//!
//! ```json
//! {
//!   "folders": [
//!     { "path": "api", "name": "Backend" },
//!     { "path": "../web" },
//!     "/work/shared"
//!   ],
//!   "settings": { "editor": { "tab_size": 2 } }
//! }
//! ```
//!
//! A folder is a path, relative to the file's own folder or absolute, or an
//! object with the path and the name. Folders are written relative when they
//! are inside the file's folder or near it, so that a workspace can be moved
//! along with its folders.

use std::path::{Component, Path, PathBuf};

use serde_json::{Map, Value, json};

/// The extension of workspace files, without the dot.
pub(crate) const EXTENSION: &str = "vireo-workspace";

/// One folder of a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FolderEntry {
    /// Where the folder is, absolute.
    pub path: PathBuf,
    /// What to call the folder in the interface, instead of its own name.
    pub name: Option<String>,
}

impl FolderEntry {
    /// A folder with the name it has on disk.
    #[cfg(test)]
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path, name: None }
    }
}

/// What a workspace file holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct WorkspaceFile {
    /// The folders, in the order the explorer shows them.
    pub folders: Vec<FolderEntry>,
    /// Settings that hold for every folder, nested as in `settings.json`.
    pub settings: Map<String, Value>,
}

impl WorkspaceFile {
    /// Reads the text of a workspace file that lives in `dir`, which the
    /// relative paths in it are relative to. Folders that are written twice
    /// count once.
    ///
    /// # Errors
    /// A sentence naming what is wrong with the text.
    pub(crate) fn parse(text: &str, dir: &Path) -> Result<Self, String> {
        let value: Value =
            serde_json::from_str(text).map_err(|err| format!("It is not valid JSON: {err}"))?;
        let Some(object) = value.as_object() else {
            return Err("It should hold an object with a \"folders\" list.".to_owned());
        };
        let listed = match object.get("folders") {
            None => &[][..],
            Some(Value::Array(folders)) => folders.as_slice(),
            Some(_) => return Err("\"folders\" should be a list.".to_owned()),
        };
        let mut folders: Vec<FolderEntry> = Vec::new();
        for (index, folder) in listed.iter().enumerate() {
            let entry = Self::folder(folder, dir)
                .map_err(|problem| format!("Folder {} {problem}", index + 1))?;
            if !folders.iter().any(|known| known.path == entry.path) {
                folders.push(entry);
            }
        }
        let settings = match object.get("settings") {
            None => Map::new(),
            Some(Value::Object(settings)) => settings.clone(),
            Some(_) => return Err("\"settings\" should be an object.".to_owned()),
        };
        Ok(Self { folders, settings })
    }

    fn folder(value: &Value, dir: &Path) -> Result<FolderEntry, &'static str> {
        let (path, name) = match value {
            Value::String(path) => (path.as_str(), None),
            Value::Object(object) => {
                let path = object
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or("has no \"path\".")?;
                let name = object
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned);
                (path, name)
            }
            _ => return Err("should be a path or an object with a \"path\"."),
        };
        if path.trim().is_empty() {
            return Err("has an empty path.");
        }
        let path = normalize(&dir.join(path));
        // Looking at a folder on another computer connects to it and offers Windows
        // credentials to whoever wrote its name here, before the user has seen the folder. A
        // file kept on a share may list the folders of that same share.
        if vireo_fs::is_network_path(&path) && path.components().next() != dir.components().next() {
            return Err("is on another computer, which a workspace file cannot list.");
        }
        Ok(FolderEntry { path, name })
    }

    /// The text of the file when it is saved in `dir`.
    pub(crate) fn to_text(&self, dir: &Path) -> String {
        let folders: Vec<Value> = self
            .folders
            .iter()
            .map(|folder| {
                let path = written_path(&folder.path, dir);
                match &folder.name {
                    Some(name) => json!({ "path": path, "name": name }),
                    None => json!({ "path": path }),
                }
            })
            .collect();
        let mut object = Map::new();
        object.insert("folders".to_owned(), Value::Array(folders));
        if !self.settings.is_empty() {
            object.insert("settings".to_owned(), Value::Object(self.settings.clone()));
        }
        let mut text = serde_json::to_string_pretty(&Value::Object(object)).unwrap_or_default();
        text.push('\n');
        text
    }
}

/// Whether `path` names a workspace file.
pub(crate) fn is_workspace_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(EXTENSION))
}

/// The name of a workspace shown in the interface: its file's name without
/// the extension.
pub(crate) fn name_of(file: &Path) -> String {
    file.file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned())
}

/// `path` with `.` and `..` taken out where that is possible without looking
/// at the disk.
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => match parts.last() {
                Some(Component::Normal(_)) => {
                    parts.pop();
                }
                // Nothing is above a root.
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => parts.push(part),
            },
            _ => parts.push(part),
        }
    }
    parts.iter().collect()
}

/// How `path` is written in a file kept in `dir`: relative with `/`
/// separators when the two share a drive, absolute otherwise.
fn written_path(path: &Path, dir: &Path) -> String {
    match relative_to(path, dir) {
        Some(relative) => relative,
        None => path.to_string_lossy().into_owned(),
    }
}

/// `path` from `base`, as `a/b` or `../c`; `None` when they have nothing in
/// common to go through (other drives) or `path` is `base` itself.
fn relative_to(path: &Path, base: &Path) -> Option<String> {
    let path: Vec<_> = path.components().collect();
    let base: Vec<_> = base.components().collect();
    let shared = path.iter().zip(&base).take_while(|(a, b)| a == b).count();
    // A different drive, or a different root, shares not even its start.
    if shared == 0 || (shared == 1 && matches!(path.first(), Some(Component::Prefix(_)))) {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    parts.extend(base[shared..].iter().map(|_| "..".to_owned()));
    parts.extend(
        path[shared..]
            .iter()
            .map(|part| part.as_os_str().to_string_lossy().into_owned()),
    );
    // Too far above the file to be a good way to name it.
    if parts.iter().take_while(|part| *part == "..").count() > 1 {
        return None;
    }
    if parts.is_empty() {
        return Some(".".to_owned());
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\work\space")
        } else {
            PathBuf::from("/work/space")
        }
    }

    fn at(rest: &str) -> PathBuf {
        let mut path = dir();
        for part in rest.split('/') {
            match part {
                ".." => {
                    path.pop();
                }
                "." | "" => {}
                part => path.push(part),
            }
        }
        path
    }

    #[test]
    fn folders_are_paths_or_objects_with_a_name() {
        let text = r#"{ "folders": [ "api", { "path": "../web", "name": "Site" } ] }"#;

        let file = WorkspaceFile::parse(text, &dir()).expect("a good file");

        assert_eq!(
            file.folders,
            [
                FolderEntry::new(at("api")),
                FolderEntry {
                    path: at("../web"),
                    name: Some("Site".to_owned())
                },
            ]
        );
        assert!(file.settings.is_empty());
    }

    #[test]
    fn a_folder_listed_twice_counts_once_and_blank_names_are_dropped() {
        let text = r#"{ "folders": [ "api", { "path": "./api/", "name": "  " }, "api/../api" ] }"#;

        let file = WorkspaceFile::parse(text, &dir()).expect("a good file");

        assert_eq!(file.folders, [FolderEntry::new(at("api"))]);
    }

    #[test]
    fn settings_are_kept_as_written() {
        let text = r#"{ "folders": [], "settings": { "editor": { "tab_size": 2 } } }"#;

        let file = WorkspaceFile::parse(text, &dir()).expect("a good file");

        assert_eq!(file.settings["editor"]["tab_size"], 2);
    }

    #[test]
    fn mistakes_are_named() {
        let parse = |text| WorkspaceFile::parse(text, &dir()).expect_err("a bad file");

        assert!(parse("{").contains("not valid JSON"));
        assert!(parse("[]").contains("object"));
        assert!(parse(r#"{ "folders": 3 }"#).contains("\"folders\" should be a list"));
        assert_eq!(
            parse(r#"{ "folders": ["a", {}] }"#),
            "Folder 2 has no \"path\"."
        );
        assert_eq!(
            parse(r#"{ "folders": [""] }"#),
            "Folder 1 has an empty path."
        );
        assert_eq!(
            parse(r#"{ "folders": [4] }"#),
            "Folder 1 should be a path or an object with a \"path\"."
        );
        assert!(parse(r#"{ "settings": [] }"#).contains("\"settings\" should be an object"));
    }

    #[test]
    fn a_file_without_folders_is_an_empty_workspace() {
        let file = WorkspaceFile::parse("{}", &dir()).expect("a good file");

        assert_eq!(file.folders, []);
    }

    #[test]
    fn folders_are_written_relative_to_the_file() {
        let file = WorkspaceFile {
            folders: vec![
                FolderEntry::new(at("api")),
                FolderEntry {
                    path: at("../web"),
                    name: Some("Site".to_owned()),
                },
                FolderEntry::new(dir()),
            ],
            settings: Map::new(),
        };

        let text = file.to_text(&dir());

        assert!(text.contains(r#""path": "api""#), "{text}");
        assert!(text.contains(r#""path": "../web""#), "{text}");
        assert!(text.contains(r#""path": ".""#), "{text}");
        assert!(text.contains(r#""name": "Site""#), "{text}");
        assert!(!text.contains("settings"), "{text}");
        assert_eq!(WorkspaceFile::parse(&text, &dir()), Ok(file));
    }

    #[test]
    fn a_folder_far_away_is_written_in_full() {
        let far = if cfg!(windows) {
            PathBuf::from(r"D:\data\project")
        } else {
            PathBuf::from("/data/project")
        };
        let file = WorkspaceFile {
            folders: vec![FolderEntry::new(far.clone())],
            settings: Map::new(),
        };

        let text = file.to_text(&dir());
        let read = WorkspaceFile::parse(&text, &dir()).expect("what was written reads");

        assert_eq!(read.folders[0].path, far);
        assert!(!text.contains("../.."), "{text}");
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_on_another_computer_is_refused() {
        for path in [
            r"\\\\host\\share\\x",
            "//host/share",
            r"\\\\?\\UNC\\host\\share",
        ] {
            let text = format!(r#"{{ "folders": [{{ "path": "{path}" }}] }}"#);

            assert_eq!(
                WorkspaceFile::parse(&text, &dir()),
                Err(
                    "Folder 1 is on another computer, which a workspace file cannot list."
                        .to_owned()
                ),
                "{path}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_file_on_a_share_may_list_that_shares_folders() {
        let share = Path::new(r"\\host\share\work");
        let same = r#"{ "folders": ["api", "../web", "\\\\host\\share\\other"] }"#;
        let other = r#"{ "folders": ["\\\\elsewhere\\share\\x"] }"#;

        let file = WorkspaceFile::parse(same, share).expect("folders of the same share");

        assert_eq!(file.folders.len(), 3);
        assert!(WorkspaceFile::parse(other, share).is_err());
    }

    #[test]
    fn dots_are_taken_out_of_paths() {
        assert_eq!(normalize(&at("a/./b/../c")), at("a/c"));
        assert_eq!(normalize(&at("../x")), at("../x"));
    }

    #[test]
    fn workspace_files_are_known_by_their_extension() {
        assert!(is_workspace_file(Path::new("a/b.vireo-workspace")));
        assert!(is_workspace_file(Path::new("B.VIREO-WORKSPACE")));
        assert!(!is_workspace_file(Path::new("workspace.json")));
        assert_eq!(name_of(Path::new("a/my app.vireo-workspace")), "my app");
    }
}
