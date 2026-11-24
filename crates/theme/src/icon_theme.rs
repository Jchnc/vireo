//! Icon themes: which icon, in which color, each file and folder gets.
//!
//! A theme is a JSON file ([`IconThemeFile`]) that maps names, patterns,
//! extensions, languages and folder names to icons. Loading it compiles the
//! tables into an [`IconTheme`] that answers [`IconTheme::file`] and
//! [`IconTheme::folder`], and gathers the SVG files it draws so they can be
//! served as assets under paths that name their content.
//!
//! A file takes the first icon that says so, in this order: its whole name,
//! a pattern of names, its extension, its language, the theme's icon for
//! files. A folder takes the icon of its name, or the theme's folder icon.

mod bundled;
mod format;
mod glob;
mod registry;
mod svg;

use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;
use std::sync::Arc;

use crate::color::Color;
use crate::error::IconThemeError;
use crate::theme::FileIconColors;

use self::glob::Glob;

pub use self::format::{Entry, GlobEntry, IconDef, IconThemeFile};
pub use self::registry::IconThemeRegistry;
pub use self::svg::ASSET_DIR;

/// A slot of the color theme's palette, or no hue at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tone {
    /// The muted color of an ordinary icon.
    Neutral,
    /// The theme's red.
    Red,
    /// The theme's orange.
    Orange,
    /// The theme's yellow.
    Yellow,
    /// The theme's green.
    Green,
    /// The theme's teal.
    Teal,
    /// The theme's cyan.
    Cyan,
    /// The theme's blue.
    Blue,
    /// The theme's violet.
    Violet,
    /// The theme's pink.
    Pink,
}

impl Tone {
    /// The slots a theme file may name, with the names.
    pub const ALL: [(&'static str, Self); 10] = [
        ("neutral", Self::Neutral),
        ("red", Self::Red),
        ("orange", Self::Orange),
        ("yellow", Self::Yellow),
        ("green", Self::Green),
        ("teal", Self::Teal),
        ("cyan", Self::Cyan),
        ("blue", Self::Blue),
        ("violet", Self::Violet),
        ("pink", Self::Pink),
    ];

    /// The color of the slot in `palette`; `None` for [`Tone::Neutral`].
    pub fn in_palette(self, palette: &FileIconColors) -> Option<Color> {
        match self {
            Self::Neutral => None,
            Self::Red => Some(palette.red),
            Self::Orange => Some(palette.orange),
            Self::Yellow => Some(palette.yellow),
            Self::Green => Some(palette.green),
            Self::Teal => Some(palette.teal),
            Self::Cyan => Some(palette.cyan),
            Self::Blue => Some(palette.blue),
            Self::Violet => Some(palette.violet),
            Self::Pink => Some(palette.pink),
        }
    }
}

/// The color an icon is drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IconColor {
    /// A slot of the color theme's palette, so the icon follows the theme.
    Tone(Tone),
    /// A color that stays as written.
    Fixed(Color),
}

impl IconColor {
    /// The color of an ordinary icon.
    pub const NEUTRAL: Self = Self::Tone(Tone::Neutral);

    /// The color in `palette`; `None` to keep the muted color of any icon.
    pub fn in_palette(self, palette: &FileIconColors) -> Option<Color> {
        match self {
            Self::Tone(tone) => tone.in_palette(palette),
            Self::Fixed(color) => Some(color),
        }
    }
}

impl FromStr for IconColor {
    type Err = IconThemeError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if let Some((_, tone)) = Tone::ALL
            .iter()
            .find(|(name, _)| text.eq_ignore_ascii_case(name))
        {
            return Ok(Self::Tone(*tone));
        }
        text.parse()
            .map(Self::Fixed)
            .map_err(|_| IconThemeError::BadColor(text.to_owned()))
    }
}

/// What to draw for a file or a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    /// Where the glyph is served from: `icons/file-code.svg` for a Lucide
    /// icon, `file-icons/<hash>.svg` for a file of the theme.
    pub path: Arc<str>,
    /// The color to draw it in.
    pub color: IconColor,
}

/// A compiled icon theme.
#[derive(Debug)]
pub struct IconTheme {
    /// The name the theme is listed and chosen by.
    pub name: String,
    file: Icon,
    folder: Icon,
    folder_open: Icon,
    names: HashMap<String, Icon>,
    globs: Vec<(Glob, Icon)>,
    extensions: HashMap<String, Icon>,
    languages: HashMap<String, Icon>,
    folders: HashMap<String, Icon>,
    folders_open: HashMap<String, Icon>,
    /// The SVG files the theme draws, by the asset path they are served at.
    svgs: BTreeMap<Arc<str>, Arc<[u8]>>,
}

impl IconTheme {
    /// The icon of the file called `name`. `language` is asked for the name
    /// of the file's language only when nothing matched before it.
    pub fn file(&self, name: &str, language: impl FnOnce() -> Option<String>) -> &Icon {
        let lower = name.to_lowercase();
        if let Some(icon) = self.names.get(&lower) {
            return icon;
        }
        let characters: Vec<char> = lower.chars().collect();
        if let Some((_, icon)) = self
            .globs
            .iter()
            .find(|(glob, _)| glob.matches(&characters))
        {
            return icon;
        }
        // Every dot but a leading one starts a candidate, longest first.
        let dots = lower
            .match_indices('.')
            .map(|(at, _)| at)
            .filter(|at| *at > 0);
        for at in dots {
            if let Some(icon) = self.extensions.get(&lower[at + 1..]) {
                return icon;
            }
        }
        language()
            .and_then(|language| self.languages.get(&language.to_lowercase()))
            .unwrap_or(&self.file)
    }

    /// The icon of the folder called `name`, open or closed.
    pub fn folder(&self, name: &str, open: bool) -> &Icon {
        let lower = name.to_lowercase();
        let closed = self.folders.get(&lower);
        if open {
            self.folders_open
                .get(&lower)
                .or(closed)
                .unwrap_or(&self.folder_open)
        } else {
            closed.unwrap_or(&self.folder)
        }
    }

    /// The icon of a file nothing is known about.
    pub fn default_file(&self) -> &Icon {
        &self.file
    }

    /// The icon of a folder nothing is known about.
    pub fn default_folder(&self, open: bool) -> &Icon {
        if open {
            &self.folder_open
        } else {
            &self.folder
        }
    }

    /// The SVG files the theme draws, by the asset path they are served at.
    pub fn svgs(&self) -> impl Iterator<Item = (&Arc<str>, &Arc<[u8]>)> {
        self.svgs.iter()
    }

    /// Every icon the theme can answer with.
    pub fn icons(&self) -> impl Iterator<Item = &Icon> {
        [&self.file, &self.folder, &self.folder_open]
            .into_iter()
            .chain(self.names.values())
            .chain(self.globs.iter().map(|(_, icon)| icon))
            .chain(self.extensions.values())
            .chain(self.languages.values())
            .chain(self.folders.values())
            .chain(self.folders_open.values())
    }
}

/// Builds the theme a file describes, with `extends` already applied.
fn compile(
    file: &IconThemeFile,
    svgs: BTreeMap<Arc<str>, Arc<[u8]>>,
) -> Result<IconTheme, IconThemeError> {
    let mut compiler = Compiler {
        defs: &file.icons,
        paths: HashMap::new(),
    };
    let mut globs = Vec::new();
    for entry in &file.file_globs {
        let glob = Glob::new(&entry.pattern)
            .ok_or_else(|| IconThemeError::BadPattern(entry.pattern.clone()))?;
        globs.push((glob, compiler.icon(&entry.icon, entry.color.as_deref())?));
    }
    Ok(IconTheme {
        name: file.name.clone(),
        file: compiler.fallback(file.file.as_ref(), "file")?,
        folder: compiler.fallback(file.folder.as_ref(), "folder")?,
        folder_open: compiler.fallback(file.folder_open.as_ref(), "folder-open")?,
        names: compiler.table(&file.file_names)?,
        globs,
        extensions: compiler.table(&file.file_extensions)?,
        languages: compiler.table(&file.languages)?,
        folders: compiler.table(&file.folder_names)?,
        folders_open: compiler.table(&file.folder_names_open)?,
        svgs,
    })
}

/// Turns the entries of a file into icons, handing out one path per glyph
/// however often a theme uses it.
struct Compiler<'a> {
    defs: &'a BTreeMap<String, IconDef>,
    paths: HashMap<String, Arc<str>>,
}

impl Compiler<'_> {
    /// The icon an entry names, in the entry's color or else the icon's own.
    fn icon(&mut self, name: &str, color: Option<&str>) -> Result<Icon, IconThemeError> {
        let (path, own_color) = match self.defs.get(name) {
            Some(def) => (self.defined(name, def)?, def.color.as_deref()),
            None => (self.lucide(name)?, None),
        };
        let color = color.or(own_color).map(str::parse).transpose()?;
        Ok(Icon {
            path,
            color: color.unwrap_or(IconColor::NEUTRAL),
        })
    }

    /// The icon of `entry`, or the plain Lucide icon `fallback` when the
    /// theme sets none.
    fn fallback(&mut self, entry: Option<&Entry>, fallback: &str) -> Result<Icon, IconThemeError> {
        match entry {
            Some(entry) => self.icon(entry.icon(), entry.color()),
            None => self.icon(fallback, None),
        }
    }

    /// The icons of a table, under the lowercase form of their keys.
    fn table(
        &mut self,
        entries: &BTreeMap<String, Entry>,
    ) -> Result<HashMap<String, Icon>, IconThemeError> {
        entries
            .iter()
            .map(|(key, entry)| Ok((key.to_lowercase(), self.icon(entry.icon(), entry.color())?)))
            .collect()
    }

    fn defined(&mut self, name: &str, def: &IconDef) -> Result<Arc<str>, IconThemeError> {
        match (&def.lucide, &def.svg) {
            (Some(lucide), None) => self.lucide(lucide),
            // The loader has turned the file name into its asset path.
            (None, Some(svg)) => Ok(self.intern(svg.clone())),
            _ => Err(IconThemeError::AmbiguousIcon(name.to_owned())),
        }
    }

    fn lucide(&mut self, name: &str) -> Result<Arc<str>, IconThemeError> {
        let valid = !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if !valid {
            return Err(IconThemeError::UnknownIcon(name.to_owned()));
        }
        Ok(self.intern(format!("icons/{name}.svg")))
    }

    fn intern(&mut self, path: String) -> Arc<str> {
        Arc::clone(
            self.paths
                .entry(path)
                .or_insert_with_key(|path| Arc::from(path.as_str())),
        )
    }
}

#[cfg(test)]
mod tests;
