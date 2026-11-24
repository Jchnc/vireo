//! The JSON format of an icon theme file.
//!
//! ```json
//! {
//!   "name": "My Icons",
//!   "extends": "Vireo",
//!   "icons": {
//!     "crab": { "svg": "crab.svg", "color": "orange" },
//!     "box": { "lucide": "package" }
//!   },
//!   "file_names": { "cargo.toml": "box" },
//!   "file_extensions": { "rs": "crab", "toml": { "icon": "file-cog", "color": "teal" } },
//!   "file_globs": [{ "pattern": "*.test.ts", "icon": "flask-conical", "color": "green" }],
//!   "folder_names": { "src": { "icon": "folder-code", "color": "blue" } }
//! }
//! ```
//!
//! Wherever an icon is wanted, a name is read as an entry of `icons` first
//! and otherwise as the name of a Lucide icon. A color is the name of a slot
//! of the color theme's palette, which follows the theme as it changes, or a
//! fixed `#rrggbb`.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Deserialize;

/// An icon theme as written in a file.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct IconThemeFile {
    /// The schema the file is written to, which editors validate it against.
    #[serde(rename = "$schema")]
    pub schema: Option<String>,
    /// Name shown in the picker and used in `workbench.icon_theme`.
    pub name: String,
    /// Name of a theme to start from; what this file sets replaces it.
    pub extends: Option<String>,
    /// Icons to refer to by name from the entries below.
    pub icons: BTreeMap<String, IconDef>,
    /// The icon of a file nothing else matches.
    pub file: Option<Entry>,
    /// The icon of a closed folder nothing else matches.
    pub folder: Option<Entry>,
    /// The icon of an open folder nothing else matches.
    pub folder_open: Option<Entry>,
    /// Icons by whole file name, ignoring case: `cargo.toml`.
    pub file_names: BTreeMap<String, Entry>,
    /// Icons by name pattern, tried in order: `*.test.ts`, `.env.*`,
    /// `license{,.*,-*}`.
    pub file_globs: Vec<GlobEntry>,
    /// Icons by extension without the dot, ignoring case. `d.ts` takes
    /// `types.d.ts` before `ts` takes it.
    pub file_extensions: BTreeMap<String, Entry>,
    /// Icons by language name, ignoring case: `rust`, `typescript`. They
    /// reach files whose language Vireo knows by other means, such as an
    /// extension's file associations.
    pub languages: BTreeMap<String, Entry>,
    /// Icons of folders by name, ignoring case: `src`, `.github`.
    pub folder_names: BTreeMap<String, Entry>,
    /// Icons of those folders while they are open; a folder with none keeps
    /// its closed icon.
    pub folder_names_open: BTreeMap<String, Entry>,
}

/// A named icon: a Lucide glyph or an SVG file, and the color to draw it in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct IconDef {
    /// The name of a Lucide icon, such as `file-code`. Only the icons Vireo
    /// carries can be drawn.
    pub lucide: Option<String>,
    /// The path of an SVG file relative to the theme file. Drawn in a single
    /// color, so the shapes of the file only need to say where to paint.
    pub svg: Option<String>,
    /// The color of the icon wherever an entry does not set one.
    pub color: Option<String>,
}

/// What an entry of a table says: an icon, alone or with a color.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Entry {
    /// The name of an icon, drawn in the color the icon has.
    Icon(String),
    /// An icon in a color of its own.
    Colored {
        /// The name of an icon.
        icon: String,
        /// A palette slot or `#rrggbb`.
        color: Option<String>,
    },
}

impl Entry {
    /// The name of the icon.
    pub fn icon(&self) -> &str {
        match self {
            Self::Icon(icon) | Self::Colored { icon, .. } => icon,
        }
    }

    /// The color the entry sets, if it does.
    pub fn color(&self) -> Option<&str> {
        match self {
            Self::Icon(_) => None,
            Self::Colored { color, .. } => color.as_deref(),
        }
    }
}

/// An entry of the list of patterns.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GlobEntry {
    /// The pattern a file name must fit.
    pub pattern: String,
    /// The name of an icon.
    pub icon: String,
    /// A palette slot or `#rrggbb`.
    #[serde(default)]
    pub color: Option<String>,
}

impl IconThemeFile {
    /// This file laid over `parent`: what it sets wins, and its patterns are
    /// tried before the parent's.
    pub(super) fn over(mut self, parent: Self) -> Self {
        fn merged<V>(
            mut own: BTreeMap<String, V>,
            parent: BTreeMap<String, V>,
        ) -> BTreeMap<String, V> {
            for (key, value) in parent {
                own.entry(key).or_insert(value);
            }
            own
        }
        self.icons = merged(self.icons, parent.icons);
        self.file_names = merged(self.file_names, parent.file_names);
        self.file_extensions = merged(self.file_extensions, parent.file_extensions);
        self.languages = merged(self.languages, parent.languages);
        self.folder_names = merged(self.folder_names, parent.folder_names);
        self.folder_names_open = merged(self.folder_names_open, parent.folder_names_open);
        self.file_globs.extend(parent.file_globs);
        self.file = self.file.or(parent.file);
        self.folder = self.folder.or(parent.folder);
        self.folder_open = self.folder_open.or(parent.folder_open);
        self.extends = None;
        self
    }
}
