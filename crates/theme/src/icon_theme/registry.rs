use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::bundled::{self, Bundled};
use super::format::IconThemeFile;
use super::svg::{self, Files, Folder};
use super::{IconTheme, compile};
use crate::error::{IconLoadError, IconThemeError};

type Svgs = BTreeMap<Arc<str>, Arc<[u8]>>;

/// A theme as written, kept so that others can extend it.
#[derive(Clone)]
struct Source {
    file: IconThemeFile,
    svgs: Svgs,
}

#[derive(Clone)]
struct Entry {
    source: Source,
    theme: Arc<IconTheme>,
    /// File the theme was loaded from; `None` for built-ins.
    origin: Option<PathBuf>,
}

/// Built-in and user icon themes by name.
pub struct IconThemeRegistry {
    entries: BTreeMap<String, Entry>,
    /// Themes that are registered and left out of the list, because the extension that holds
    /// them is switched off. They stay in `entries`, so that a theme that extends one still
    /// loads.
    disabled: BTreeSet<String>,
}

impl IconThemeRegistry {
    /// The theme chosen until the user chooses another.
    pub const DEFAULT: &'static str = bundled::DEFAULT;

    /// Registry holding only the built-in themes.
    ///
    /// # Panics
    ///
    /// Never in a build that passes its tests, which load every built-in
    /// theme.
    pub fn with_builtins() -> Self {
        let mut registry = Self {
            entries: BTreeMap::new(),
            disabled: BTreeSet::new(),
        };
        for theme in bundled::THEMES {
            let source = read_source(theme.json, &Bundled(theme.svgs))
                .unwrap_or_else(|err| panic!("built-in icon theme is valid: {err}"));
            let sources = registry.sources();
            let name = source.file.name.clone();
            let compiled = build(&source, &sources)
                .unwrap_or_else(|err| panic!("built-in icon theme is valid: {err}"));
            registry.entries.insert(
                name,
                Entry {
                    source,
                    theme: Arc::new(compiled),
                    origin: None,
                },
            );
        }
        registry
    }

    /// Loads every `*.json` file in `dir`, replacing the themes previously
    /// loaded from it. A broken file is reported and skipped; the others
    /// still load.
    pub fn load_dir(&mut self, dir: &Path) -> Vec<IconLoadError> {
        self.entries
            .retain(|_, entry| entry.origin.as_deref().and_then(Path::parent) != Some(dir));
        let paths = match json_files(dir) {
            Ok(paths) => paths,
            Err(source) => {
                return vec![IconLoadError {
                    path: dir.to_owned(),
                    source,
                }];
            }
        };
        self.add_files(paths)
    }

    /// Loads the theme in `path`, replacing the one loaded from it before.
    pub fn load_file(&mut self, path: &Path) -> Vec<IconLoadError> {
        self.remove_file(path);
        self.add_files(vec![path.to_owned()])
    }

    /// Forgets the theme loaded from `path`, such as one of an extension that was switched off.
    pub fn remove_file(&mut self, path: &Path) {
        self.entries
            .retain(|_, entry| entry.origin.as_deref() != Some(path));
    }

    fn add_files(&mut self, paths: Vec<PathBuf>) -> Vec<IconLoadError> {
        let mut errors = Vec::new();
        let mut sources = self.sources();
        let mut pending = Vec::new();
        for path in paths {
            match read_file(&path) {
                Ok(source) if sources.contains_key(&source.file.name) => {
                    errors.push(IconLoadError {
                        source: IconThemeError::DuplicateName(source.file.name),
                        path,
                    });
                }
                Ok(source) => {
                    sources.insert(source.file.name.clone(), source.clone());
                    pending.push((path, source));
                }
                Err(source) => errors.push(IconLoadError { path, source }),
            }
        }
        for (path, source) in pending {
            match build(&source, &sources) {
                Ok(theme) => {
                    self.entries.insert(
                        source.file.name.clone(),
                        Entry {
                            source,
                            theme: Arc::new(theme),
                            origin: Some(path),
                        },
                    );
                }
                Err(source) => errors.push(IconLoadError { path, source }),
            }
        }
        errors
    }

    fn sources(&self) -> BTreeMap<String, Source> {
        self.entries
            .iter()
            .map(|(name, entry)| (name.clone(), entry.source.clone()))
            .collect()
    }

    /// The theme chosen until the user chooses another, which is always
    /// there.
    ///
    /// # Panics
    ///
    /// Never: the built-in themes cannot be replaced or removed.
    pub fn fallback(&self) -> &Arc<IconTheme> {
        self.get(Self::DEFAULT)
            .expect("the default icon theme is built in and cannot be replaced")
    }

    /// The theme called `name`.
    pub fn get(&self, name: &str) -> Option<&Arc<IconTheme>> {
        if self.disabled.contains(name) {
            return None;
        }
        self.entries.get(name).map(|entry| &entry.theme)
    }

    /// Names of all registered themes in alphabetical order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries
            .keys()
            .filter(|name| !self.disabled.contains(*name))
            .map(String::as_str)
    }

    /// Leaves the themes called `names` out of the list, in place of the ones left out before:
    /// [`get`](Self::get) does not find them and [`names`](Self::names) does not list them. The
    /// [default](Self::DEFAULT) cannot be left out, so there is always a theme to show.
    pub fn set_disabled(&mut self, names: &[&str]) {
        self.disabled = names
            .iter()
            .filter(|name| **name != Self::DEFAULT)
            .map(|name| (*name).to_owned())
            .collect();
    }
}

fn json_files(dir: &Path) -> Result<Vec<PathBuf>, IconThemeError> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
            && path.is_file()
        {
            paths.push(path);
        }
    }
    // Directory order is arbitrary; sorting makes duplicate-name errors deterministic.
    paths.sort();
    Ok(paths)
}

fn read_file(path: &Path) -> Result<Source, IconThemeError> {
    let text = fs::read_to_string(path)?;
    let folder = path.parent().unwrap_or_else(|| Path::new(""));
    read_source(&text, &Folder(folder))
}

fn read_source(text: &str, files: &dyn Files) -> Result<Source, IconThemeError> {
    let mut file: IconThemeFile = serde_json::from_str(text)?;
    if file.name.trim().is_empty() {
        return Err(IconThemeError::MissingName);
    }
    let svgs = svg::load(&mut file, files)?;
    Ok(Source { file, svgs })
}

/// The theme `source` describes once the themes it extends are laid under it.
fn build(source: &Source, sources: &BTreeMap<String, Source>) -> Result<IconTheme, IconThemeError> {
    let merged = resolve(source, sources, &mut vec![source.file.name.clone()])?;
    compile(&merged.file, merged.svgs)
}

fn resolve(
    source: &Source,
    sources: &BTreeMap<String, Source>,
    chain: &mut Vec<String>,
) -> Result<Source, IconThemeError> {
    let Some(parent) = &source.file.extends else {
        return Ok(source.clone());
    };
    if chain.contains(parent) {
        chain.push(parent.clone());
        return Err(IconThemeError::Cycle(chain.join(" -> ")));
    }
    let Some(base) = sources.get(parent) else {
        return Err(IconThemeError::UnknownParent {
            theme: source.file.name.clone(),
            parent: parent.clone(),
        });
    };
    chain.push(parent.clone());
    let base = resolve(base, sources, chain)?;
    let mut svgs = base.svgs;
    svgs.extend(source.svgs.clone());
    Ok(Source {
        file: source.file.clone().over(base.file),
        svgs,
    })
}
