//! The extensions as the interface lists them: the ones that loaded, the
//! ones that did not and why, and how each stands.

use std::path::{Path, PathBuf};

use vireo_extensions::{Extension, ExtensionError, MANIFEST_FILE, Preferences};

/// Where an extension was loaded from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    /// The extensions folder: it can be uninstalled.
    Installed,
    /// A folder of the user's own, loaded in place and reloaded when it changes.
    Develop,
    /// Part of Vireo, listed as an extension: it is not a folder and cannot be removed.
    Builtin,
}

/// How an extension stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum State {
    /// Its script is running.
    Active,
    /// Loaded, and waiting for the event that starts it.
    Idle,
    /// Switched off by the user.
    Disabled,
    /// It could not load, or its script failed, for the reason given.
    Failed(String),
}

/// One extension folder.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub dir: PathBuf,
    pub origin: Origin,
    /// The extension, or what is wrong with its folder.
    pub loaded: Result<Extension, String>,
    pub enabled: bool,
}

impl Entry {
    /// The id, or the folder's name when the manifest could not be read.
    pub fn id(&self) -> String {
        match &self.loaded {
            Ok(extension) => extension.manifest.id.clone(),
            Err(_) => self.folder_name(),
        }
    }

    /// The name shown in the list.
    pub fn name(&self) -> String {
        match &self.loaded {
            Ok(extension) => extension.manifest.name.clone(),
            Err(_) => self.folder_name(),
        }
    }

    pub fn version(&self) -> Option<&str> {
        self.extension()
            .map(|extension| extension.manifest.version.as_str())
    }

    pub fn description(&self) -> Option<&str> {
        self.extension()
            .and_then(|extension| extension.manifest.description.as_deref())
    }

    pub fn extension(&self) -> Option<&Extension> {
        self.loaded.as_ref().ok()
    }

    /// How it stands, given whether its script runs and the last failure it reported.
    pub fn state(&self, running: bool, failure: Option<&str>) -> State {
        if let Err(reason) = &self.loaded {
            return State::Failed(reason.clone());
        }
        if !self.enabled {
            return State::Disabled;
        }
        match (failure, running) {
            (Some(reason), _) => State::Failed(reason.to_owned()),
            (None, true) => State::Active,
            (None, false) => State::Idle,
        }
    }

    /// The words a search looks in, lowercase: name, id, description and authors.
    pub fn search_text(&self) -> String {
        match &self.loaded {
            Ok(extension) => {
                let manifest = &extension.manifest;
                format!(
                    "{} {} {} {}",
                    manifest.name,
                    manifest.id,
                    manifest.description.as_deref().unwrap_or_default(),
                    manifest.authors.join(" ")
                )
            }
            Err(_) => self.folder_name(),
        }
        .to_lowercase()
    }

    fn folder_name(&self) -> String {
        self.dir
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    }
}

/// Whether every word of `query` is found in `haystack`, which is lowercase.
pub(crate) fn matches(haystack: &str, query: &str) -> bool {
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| haystack.contains(word))
}

/// What was found on disk, read away from the interface thread.
#[derive(Debug, Default)]
pub(crate) struct Scan {
    pub installed: Vec<Result<Extension, ExtensionError>>,
    pub develop: Vec<Result<Extension, ExtensionError>>,
}

/// Reads the extensions folder and the folders under development.
pub(crate) fn scan(extensions_dir: Option<&Path>, preferences: &Preferences) -> Scan {
    let mut found = Scan::default();
    if let Some(dir) = extensions_dir.filter(|dir| dir.is_dir()) {
        let (loaded, errors) = vireo_extensions::load_dir(dir);
        found.installed = loaded
            .into_iter()
            .map(Ok)
            .chain(errors.into_iter().map(Err))
            .collect();
    }
    found.develop = preferences
        .develop_folders()
        .iter()
        .map(|folder| Extension::load(folder))
        .collect();
    found
}

/// The entries of a scan, in the order they are listed: by name, the broken ones among them.
/// An extension of the extensions folder whose id a folder under development also uses gives
/// way to it, so that the version being worked on is the one that runs.
pub(crate) fn entries(
    extensions_dir: Option<&Path>,
    scan: Scan,
    preferences: &Preferences,
) -> Vec<Entry> {
    let develop_ids: Vec<String> = scan
        .develop
        .iter()
        .filter_map(|loaded| loaded.as_ref().ok())
        .map(|extension| extension.manifest.id.clone())
        .collect();
    let mut entries = Vec::new();
    for (origin, results) in [
        (Origin::Installed, scan.installed),
        (Origin::Develop, scan.develop),
    ] {
        for result in results {
            let entry = match result {
                Ok(extension) => {
                    if origin == Origin::Installed && develop_ids.contains(&extension.manifest.id) {
                        continue;
                    }
                    Entry {
                        enabled: preferences.is_enabled(&extension.manifest.id),
                        dir: extension.dir.clone(),
                        loaded: Ok(extension),
                        origin,
                    }
                }
                Err(error) => {
                    let dir = error_folder(&error, extensions_dir);
                    Entry {
                        loaded: Err(readable(&error, &dir)),
                        dir,
                        origin,
                        enabled: true,
                    }
                }
            };
            entries.push(entry);
        }
    }
    entries.sort_by_key(|entry| (entry.origin as u8, entry.name().to_lowercase()));
    entries
}

/// The folder an error is about.
fn error_folder(error: &ExtensionError, extensions_dir: Option<&Path>) -> PathBuf {
    let path = match error {
        ExtensionError::Manifest { path, .. }
        | ExtensionError::Io { path, .. }
        | ExtensionError::Duplicate { path, .. } => path.clone(),
        _ => extensions_dir.map(Path::to_path_buf).unwrap_or_default(),
    };
    if path.file_name().is_some_and(|name| name == MANIFEST_FILE) {
        path.parent().map(Path::to_path_buf).unwrap_or(path)
    } else {
        path
    }
}

/// An error in a sentence, with paths relative to the extension's folder.
pub(crate) fn readable(error: &ExtensionError, dir: &Path) -> String {
    let relative = |path: &Path| {
        path.strip_prefix(dir)
            .map_or_else(
                |_| path.display().to_string(),
                |rest| rest.display().to_string(),
            )
            .replace('\\', "/")
    };
    match error {
        ExtensionError::Manifest {
            path,
            line,
            message,
        } => match line {
            Some(line) => format!("{}:{line}: {message}", relative(path)),
            None => format!("{}: {message}", relative(path)),
        },
        ExtensionError::Duplicate { id, first, .. } => format!(
            "The id `{id}` is already used by the extension in {}.",
            first.parent().unwrap_or(first).display()
        ),
        ExtensionError::Io { path, source } => format!("{}: {source}", relative(path)),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) {
        std::fs::create_dir_all(dir).expect("creates");
        std::fs::write(dir.join(name), text).expect("writes");
    }

    fn manifest(id: &str, name: &str) -> String {
        format!(
            "id = \"{id}\"\nname = \"{name}\"\nversion = \"1.0.0\"\ndescription = \"Does {name}\"\n"
        )
    }

    #[test]
    fn broken_folders_are_listed_with_a_readable_reason() {
        let root = tempfile::tempdir().expect("temp dir");
        write(
            &root.path().join("good"),
            MANIFEST_FILE,
            &manifest("a.good", "Good"),
        );
        write(
            &root.path().join("bad"),
            MANIFEST_FILE,
            "id = \"a.bad\"\nname = 3\n",
        );
        let preferences = Preferences::default();
        let found = scan(Some(root.path()), &preferences);
        let listed = entries(Some(root.path()), found, &preferences);
        let names: Vec<String> = listed.iter().map(Entry::name).collect();
        assert_eq!(names, ["bad", "Good"]);
        let Err(reason) = &listed[0].loaded else {
            panic!("expected a failure");
        };
        assert!(reason.starts_with("extension.toml:2: "), "{reason}");
        assert_eq!(listed[0].state(false, None), State::Failed(reason.clone()));
    }

    #[test]
    fn state_follows_the_switch_the_script_and_its_failures() {
        let root = tempfile::tempdir().expect("temp dir");
        write(&root.path().join("x"), MANIFEST_FILE, &manifest("a.x", "X"));
        let mut preferences = Preferences::default();
        let found = scan(Some(root.path()), &preferences);
        let mut entry = entries(Some(root.path()), found, &preferences).remove(0);
        assert_eq!(entry.state(false, None), State::Idle);
        assert_eq!(entry.state(true, None), State::Active);
        assert_eq!(
            entry.state(true, Some("boom")),
            State::Failed("boom".into())
        );
        preferences.set_enabled("a.x", false);
        entry.enabled = preferences.is_enabled("a.x");
        assert_eq!(entry.state(true, Some("boom")), State::Disabled);
    }

    #[test]
    fn a_folder_under_development_replaces_the_installed_copy() {
        let root = tempfile::tempdir().expect("temp dir");
        let installed = root.path().join("extensions");
        write(&installed.join("x"), MANIFEST_FILE, &manifest("a.x", "X"));
        let mine = root.path().join("mine");
        write(&mine, MANIFEST_FILE, &manifest("a.x", "X dev"));
        let mut preferences = Preferences::default();
        preferences.add_develop_folder(mine.clone());
        let found = scan(Some(&installed), &preferences);
        let listed = entries(Some(&installed), found, &preferences);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].origin, Origin::Develop);
        assert_eq!(listed[0].dir, mine);
    }

    #[test]
    fn search_words_all_have_to_match() {
        let root = tempfile::tempdir().expect("temp dir");
        write(
            &root.path().join("x"),
            MANIFEST_FILE,
            &manifest("acme.words", "Word Count"),
        );
        let preferences = Preferences::default();
        let found = scan(Some(root.path()), &preferences);
        let entry = entries(Some(root.path()), found, &preferences).remove(0);
        let text = entry.search_text();
        assert!(matches(&text, ""));
        assert!(matches(&text, "word"));
        assert!(matches(&text, "ACME count"));
        assert!(!matches(&text, "word theme"));
    }
}
