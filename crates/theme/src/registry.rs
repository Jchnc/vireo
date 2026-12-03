use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use toml::{Table, Value};

use crate::error::{LoadError, ThemeError};
use crate::theme::{Appearance, Theme};

const VIREO_DARK: &str = include_str!("../themes/vireo-dark.toml");
const VIREO_LIGHT: &str = include_str!("../themes/vireo-light.toml");
const GITHUB_DARK: &str = include_str!("../themes/github-dark.toml");
const GITHUB_LIGHT: &str = include_str!("../themes/github-light.toml");
const HIGH_CONTRAST_DARK: &str = include_str!("../themes/high-contrast-dark.toml");
const HIGH_CONTRAST_LIGHT: &str = include_str!("../themes/high-contrast-light.toml");
const CATPPUCCIN_FRAPPE: &str = include_str!("../themes/catppuccin-frappe.toml");
const CATPPUCCIN_LATTE: &str = include_str!("../themes/catppuccin-latte.toml");
const CATPPUCCIN_MACCHIATO: &str = include_str!("../themes/catppuccin-macchiato.toml");
const CATPPUCCIN_MOCHA: &str = include_str!("../themes/catppuccin-mocha.toml");
const ONE_DARK: &str = include_str!("../themes/one-dark.toml");
const ONE_LIGHT: &str = include_str!("../themes/one-light.toml");
const DRACULA: &str = include_str!("../themes/dracula.toml");

/// The bundled themes besides the defaults for the two appearances.
const OTHER_THEMES: [&str; 11] = [
    GITHUB_DARK,
    GITHUB_LIGHT,
    HIGH_CONTRAST_DARK,
    HIGH_CONTRAST_LIGHT,
    CATPPUCCIN_FRAPPE,
    CATPPUCCIN_LATTE,
    CATPPUCCIN_MACCHIATO,
    CATPPUCCIN_MOCHA,
    ONE_DARK,
    ONE_LIGHT,
    DRACULA,
];

#[derive(Clone)]
struct Entry {
    table: Table,
    theme: Arc<Theme>,
    /// File the theme was loaded from; `None` for built-ins.
    origin: Option<PathBuf>,
}

/// Built-in and user themes by name.
pub struct ThemeRegistry {
    entries: BTreeMap<String, Entry>,
    dark: Arc<Theme>,
    light: Arc<Theme>,
    /// Themes that are registered and left out of the list, because the extension that holds
    /// them is switched off. They stay in `entries`, so that a theme that extends one still
    /// loads.
    disabled: BTreeSet<String>,
}

impl ThemeRegistry {
    /// Registry holding only the bundled themes: "Vireo Dark" and "Vireo Light", which are the
    /// defaults for their appearance, and the others that come with Vireo.
    pub fn with_builtins() -> Self {
        let dark = builtin(VIREO_DARK);
        let light = builtin(VIREO_LIGHT);
        let entries = [dark.clone(), light.clone()]
            .into_iter()
            .chain(OTHER_THEMES.map(builtin))
            .map(|entry| (entry.theme.name.clone(), entry))
            .collect();
        Self {
            entries,
            dark: dark.theme,
            light: light.theme,
            disabled: BTreeSet::new(),
        }
    }

    /// Leaves the themes called `names` out of the list, in place of the ones left out before:
    /// [`get`](Self::get) does not find them and [`names`](Self::names) does not list them. The
    /// defaults for the two appearances cannot be left out, so there is always a theme to show.
    pub fn set_disabled(&mut self, names: &[&str]) {
        self.disabled = names
            .iter()
            .filter(|name| **name != self.dark.name && **name != self.light.name)
            .map(|name| (*name).to_owned())
            .collect();
    }

    /// Loads every `*.toml` file in `dir`, replacing themes previously loaded from it.
    ///
    /// A broken file is reported and skipped; the others still load.
    pub fn load_dir(&mut self, dir: &Path) -> Vec<LoadError> {
        self.remove_dir(dir);

        let mut errors = Vec::new();
        let paths = match toml_files(dir) {
            Ok(paths) => paths,
            Err(source) => {
                errors.push(LoadError {
                    path: dir.to_owned(),
                    source,
                });
                return errors;
            }
        };

        let mut tables: BTreeMap<String, Table> = self
            .entries
            .iter()
            .map(|(name, entry)| (name.clone(), entry.table.clone()))
            .collect();
        let mut pending = Vec::new();
        for path in paths {
            match read_theme_file(&path) {
                Ok(parsed) if tables.contains_key(&parsed.name) => errors.push(LoadError {
                    path,
                    source: ThemeError::DuplicateName(parsed.name),
                }),
                Ok(parsed) => {
                    tables.insert(parsed.name.clone(), parsed.table);
                    pending.push((parsed.name, path, parsed.text));
                }
                Err(source) => errors.push(LoadError { path, source }),
            }
        }

        for (name, path, text) in pending {
            match build(&name, &text, &tables) {
                Ok(theme) => {
                    self.entries.insert(
                        name.clone(),
                        Entry {
                            table: tables[&name].clone(),
                            theme: Arc::new(theme),
                            origin: Some(path),
                        },
                    );
                }
                Err(source) => errors.push(LoadError { path, source }),
            }
        }
        errors
    }

    /// Forgets the themes loaded from `dir`, such as those of an extension that was switched off.
    pub fn remove_dir(&mut self, dir: &Path) {
        self.entries
            .retain(|_, entry| entry.origin.as_deref().and_then(Path::parent) != Some(dir));
    }

    /// Theme with the given name.
    pub fn get(&self, name: &str) -> Option<&Arc<Theme>> {
        if self.disabled.contains(name) {
            return None;
        }
        self.entries.get(name).map(|entry| &entry.theme)
    }

    /// Name of the theme loaded from `path`.
    pub fn name_of(&self, path: &Path) -> Option<&str> {
        self.entries
            .iter()
            .find(|(_, entry)| entry.origin.as_deref() == Some(path))
            .map(|(name, _)| name.as_str())
    }

    /// Names of all registered themes in alphabetical order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries
            .keys()
            .filter(|name| !self.disabled.contains(*name))
            .map(String::as_str)
    }

    /// The theme to show in place of the one called `name` when `name` is not in the list, such
    /// as one that was showing when it was left out: the default for `appearance`. `None` when
    /// `name` is in the list and can go on showing.
    pub fn replacement_for(&self, name: &str, appearance: Appearance) -> Option<&Arc<Theme>> {
        self.get(name)
            .is_none()
            .then(|| self.default_for(appearance))
    }

    /// Built-in theme for the given appearance.
    pub fn default_for(&self, appearance: Appearance) -> &Arc<Theme> {
        match appearance {
            Appearance::Dark => &self.dark,
            Appearance::Light => &self.light,
        }
    }
}

fn builtin(source: &str) -> Entry {
    // Parsed once: the table is kept for themes that extend this one.
    let table: Table = source.parse().expect("built-in theme is valid TOML");
    Entry {
        theme: Arc::new(Theme::from_table(table.clone()).expect("built-in theme is valid")),
        table,
        origin: None,
    }
}

fn toml_files(dir: &Path) -> Result<Vec<PathBuf>, ThemeError> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "toml") && path.is_file() {
            paths.push(path);
        }
    }
    // Directory order is arbitrary; sorting makes duplicate-name errors deterministic.
    paths.sort();
    Ok(paths)
}

struct ParsedFile {
    name: String,
    table: Table,
    text: String,
}

fn read_theme_file(path: &Path) -> Result<ParsedFile, ThemeError> {
    let text = fs::read_to_string(path)?;
    let table: Table = text.parse()?;
    let name = match table.get("name") {
        Some(Value::String(name)) => name.clone(),
        _ => return Err(ThemeError::MissingName),
    };
    Ok(ParsedFile { name, table, text })
}

fn build(name: &str, text: &str, tables: &BTreeMap<String, Table>) -> Result<Theme, ThemeError> {
    if tables[name].contains_key("extends") {
        let resolved = resolve(name, tables, &mut Vec::new())?;
        Theme::from_table(resolved)
    } else {
        // Parsing the original text keeps line and column in error messages.
        Theme::from_toml(text)
    }
}

fn resolve(
    name: &str,
    tables: &BTreeMap<String, Table>,
    chain: &mut Vec<String>,
) -> Result<Table, ThemeError> {
    chain.push(name.to_owned());
    let mut table = tables[name].clone();
    let Some(parent) = table.remove("extends") else {
        return Ok(table);
    };
    let Value::String(parent) = parent else {
        return Err(ThemeError::ExtendsNotString);
    };
    if chain.contains(&parent) {
        chain.push(parent);
        return Err(ThemeError::Cycle(chain.join(" -> ")));
    }
    if !tables.contains_key(&parent) {
        return Err(ThemeError::UnknownParent {
            theme: name.to_owned(),
            parent,
        });
    }
    let mut merged = resolve(&parent, tables, chain)?;
    deep_merge(&mut merged, table);
    Ok(merged)
}

fn deep_merge(base: &mut Table, overlay: Table) {
    for (key, value) in overlay {
        match value {
            Value::Table(overlay) => match base.get_mut(&key) {
                Some(Value::Table(base)) => deep_merge(base, overlay),
                _ => {
                    base.insert(key, Value::Table(overlay));
                }
            },
            value => {
                base.insert(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests;
