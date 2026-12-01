//! What the user decided about extensions, kept between runs: which are
//! switched off and which folders are under development.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// File name of the preferences, next to the extensions folder.
pub const PREFERENCES_FILE: &str = "extensions.json";

/// The user's choices. A missing or damaged file means no choices.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Ids of the extensions that are installed but switched off.
    disabled: BTreeSet<String>,
    /// Folders loaded in place and reloaded when a file in them is saved.
    develop: Vec<PathBuf>,
    /// Ids of the extensions that update themselves when a registry has a newer
    /// version that asks for nothing more than the installed one.
    auto_update: BTreeSet<String>,
}

impl Preferences {
    /// Reads the preferences at `path`; anything unreadable is treated as
    /// "no choices", so a damaged file never keeps extensions from loading.
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
                tracing::warn!("{}: {error}", path.display());
                Self::default()
            }),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    tracing::warn!("{}: {error}", path.display());
                }
                Self::default()
            }
        }
    }

    /// Writes the preferences to `path`, replacing the file atomically.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        vireo_fs::write_atomic(path, text.as_bytes())
    }

    /// Whether the extension with this id runs.
    pub fn is_enabled(&self, id: &str) -> bool {
        !self.disabled.contains(id)
    }

    /// Switches the extension on or off; whether that changed anything.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> bool {
        if enabled {
            self.disabled.remove(id)
        } else {
            self.disabled.insert(id.to_owned())
        }
    }

    /// Whether the extension with this id updates itself.
    pub fn is_auto_update(&self, id: &str) -> bool {
        self.auto_update.contains(id)
    }

    /// Has the extension update itself, or not; whether that changed anything.
    pub fn set_auto_update(&mut self, id: &str, on: bool) -> bool {
        if on {
            self.auto_update.insert(id.to_owned())
        } else {
            self.auto_update.remove(id)
        }
    }

    /// The folders under development, in the order they were added.
    pub fn develop_folders(&self) -> &[PathBuf] {
        &self.develop
    }

    /// Starts developing `folder`; whether it was new.
    pub fn add_develop_folder(&mut self, folder: PathBuf) -> bool {
        if self.develop.contains(&folder) {
            return false;
        }
        self.develop.push(folder);
        true
    }

    /// Stops developing `folder`; whether it was listed.
    pub fn remove_develop_folder(&mut self, folder: &Path) -> bool {
        let before = self.develop.len();
        self.develop.retain(|listed| listed != folder);
        self.develop.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_are_enabled_until_switched_off() {
        let mut preferences = Preferences::default();
        assert!(preferences.is_enabled("acme.words"));
        assert!(preferences.set_enabled("acme.words", false));
        assert!(!preferences.is_enabled("acme.words"));
        assert!(!preferences.set_enabled("acme.words", false));
        assert!(preferences.set_enabled("acme.words", true));
        assert!(preferences.is_enabled("acme.words"));
        assert!(!preferences.set_enabled("acme.words", true));
    }

    #[test]
    fn extensions_update_themselves_only_when_asked() {
        let mut preferences = Preferences::default();
        assert!(!preferences.is_auto_update("acme.words"));
        assert!(preferences.set_auto_update("acme.words", true));
        assert!(!preferences.set_auto_update("acme.words", true));
        assert!(preferences.is_auto_update("acme.words"));
        assert!(preferences.set_auto_update("acme.words", false));
        assert!(!preferences.is_auto_update("acme.words"));
    }

    #[test]
    fn develop_folders_are_listed_once() {
        let mut preferences = Preferences::default();
        assert!(preferences.add_develop_folder(PathBuf::from("a")));
        assert!(!preferences.add_develop_folder(PathBuf::from("a")));
        assert!(preferences.add_develop_folder(PathBuf::from("b")));
        assert!(preferences.remove_develop_folder(Path::new("a")));
        assert!(!preferences.remove_develop_folder(Path::new("a")));
        assert_eq!(preferences.develop_folders(), [PathBuf::from("b")]);
    }

    #[test]
    fn choices_survive_a_round_trip_and_damage_is_forgiven() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("nested").join(PREFERENCES_FILE);
        let mut preferences = Preferences::default();
        preferences.set_enabled("acme.words", false);
        preferences.add_develop_folder(PathBuf::from("work"));
        preferences.save(&path).expect("saves");
        assert_eq!(Preferences::load(&path), preferences);

        std::fs::write(&path, "{ not json").expect("writes");
        assert_eq!(Preferences::load(&path), Preferences::default());
        assert_eq!(
            Preferences::load(&dir.path().join("missing.json")),
            Preferences::default()
        );
    }
}
