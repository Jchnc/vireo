use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::error::ExtensionError;
use crate::manifest::{MANIFEST_FILE, Manifest, line_of};

/// A validated extension folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extension {
    /// The parsed manifest.
    pub manifest: Manifest,
    /// Folder that holds `extension.toml`.
    pub dir: PathBuf,
}

impl Extension {
    /// Reads the manifest in `dir` and checks that every file it names exists
    /// inside `dir`.
    pub fn load(dir: &Path) -> Result<Self, ExtensionError> {
        let path = dir.join(MANIFEST_FILE);
        let source = fs::read_to_string(&path).map_err(|source| ExtensionError::Io {
            path: path.clone(),
            source,
        })?;
        let manifest = Manifest::parse(&source, &path)?;
        let extension = Self {
            manifest,
            dir: dir.to_owned(),
        };
        extension.check_files(&source, &path)?;
        Ok(extension)
    }

    /// Absolute-or-relative paths of the contributed theme files, in manifest order.
    pub fn theme_paths(&self) -> Vec<PathBuf> {
        self.manifest
            .themes
            .iter()
            .map(|theme| self.dir.join(&theme.path))
            .collect()
    }

    /// Absolute-or-relative paths of the contributed icon theme files, in manifest order.
    pub fn icon_theme_paths(&self) -> Vec<PathBuf> {
        self.manifest
            .icon_themes
            .iter()
            .map(|theme| self.dir.join(&theme.path))
            .collect()
    }

    /// Path of the entry script, if the extension has one.
    pub fn main_path(&self) -> Option<PathBuf> {
        self.manifest.main.as_ref().map(|main| self.dir.join(main))
    }

    fn check_files(&self, source: &str, manifest_path: &Path) -> Result<(), ExtensionError> {
        let root = fs::canonicalize(&self.dir).map_err(|source| ExtensionError::Io {
            path: self.dir.clone(),
            source,
        })?;
        let themes = self
            .manifest
            .themes
            .iter()
            .map(|theme| ("theme", &theme.path))
            .chain(
                self.manifest
                    .icon_themes
                    .iter()
                    .map(|theme| ("icon theme", &theme.path)),
            );
        let main = self.manifest.main.iter().map(|main| ("main script", main));
        for (what, relative) in main.chain(themes) {
            let fail = |message: String| ExtensionError::Manifest {
                path: manifest_path.to_owned(),
                line: line_of(source, relative),
                message,
            };
            let resolved = fs::canonicalize(self.dir.join(relative)).map_err(|error| {
                fail(if error.kind() == io::ErrorKind::NotFound {
                    format!("{what} `{relative}` does not exist")
                } else {
                    format!("{what} `{relative}` cannot be read: {error}")
                })
            })?;
            // A symlink inside the folder must not lead out of it.
            if !resolved.starts_with(&root) {
                return Err(fail(format!(
                    "{what} `{relative}` resolves outside the extension folder"
                )));
            }
            if !resolved.is_file() {
                return Err(fail(format!("{what} `{relative}` is not a file")));
            }
        }
        Ok(())
    }
}

/// Loads every extension found in the immediate subfolders of `dir`.
///
/// Folders without an `extension.toml` are ignored and a missing `dir` is
/// not an error. Subfolders are visited sorted by name; when two extensions
/// share an id the later folder is rejected. One broken extension never hides
/// the others.
pub fn load_dir(dir: &Path) -> (Vec<Extension>, Vec<ExtensionError>) {
    let mut loaded = Vec::new();
    let mut errors = Vec::new();

    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return (loaded, errors),
        Err(source) => {
            errors.push(ExtensionError::Io {
                path: dir.to_owned(),
                source,
            });
            return (loaded, errors);
        }
    };

    let mut folders: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && path.join(MANIFEST_FILE).is_file())
        .collect();
    folders.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

    let mut ids: HashMap<String, PathBuf> = HashMap::new();
    for folder in folders {
        match Extension::load(&folder) {
            Ok(extension) => {
                let manifest_path = folder.join(MANIFEST_FILE);
                if let Some(first) = ids.get(&extension.manifest.id) {
                    errors.push(ExtensionError::Duplicate {
                        id: extension.manifest.id,
                        path: manifest_path,
                        first: first.clone(),
                    });
                } else {
                    ids.insert(extension.manifest.id.clone(), manifest_path);
                    loaded.push(extension);
                }
            }
            Err(error) => errors.push(error),
        }
    }
    (loaded, errors)
}
