use std::path::PathBuf;

use thiserror::Error;

use crate::color::ParseColorError;

/// Failure to build a theme from TOML.
#[derive(Debug, Error)]
pub enum ThemeError {
    /// The source is not valid TOML or does not match the theme format.
    #[error("{0}")]
    Toml(#[from] toml::de::Error),
    /// The theme has no string `name` key.
    #[error("missing string key `name`")]
    MissingName,
    /// `extends` is present but is not a string.
    #[error("`extends` must be a string")]
    ExtendsNotString,
    /// `extends` names a theme that is not registered.
    #[error("theme `{theme}` extends unknown theme `{parent}`")]
    UnknownParent {
        /// Theme that declares `extends`.
        theme: String,
        /// Requested parent name.
        parent: String,
    },
    /// The `extends` chain loops back on itself.
    #[error("cyclic `extends`: {0}")]
    Cycle(String),
    /// Another theme already uses this name.
    #[error("theme name `{0}` is already defined")]
    DuplicateName(String),
    /// `window.opacity` is outside `0.0..=1.0`.
    #[error("window.opacity must be within 0.0..=1.0, got {0}")]
    InvalidOpacity(f32),
    /// A size, a line height or a radius is not a number within the range it is kept to.
    #[error("{name} must be within {min}..={max}, got {value}")]
    OutOfRange {
        /// The key of the number, such as `fonts.ui_size`.
        name: &'static str,
        /// What the theme says.
        value: f32,
        /// The least it may be.
        min: f32,
        /// The most it may be.
        max: f32,
    },
    /// A color string is malformed.
    #[error(transparent)]
    Color(#[from] ParseColorError),
    /// The file or directory could not be read.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The file system watcher could not be started.
    #[error("cannot watch theme directory: {0}")]
    Watch(#[from] notify::Error),
}

/// A theme file that failed to load.
#[derive(Debug, Error)]
#[error("{}: {source}", path.display())]
pub struct LoadError {
    /// File (or directory) that failed.
    pub path: PathBuf,
    /// Underlying cause.
    #[source]
    pub source: ThemeError,
}

/// Failure to build an icon theme from JSON.
#[derive(Debug, Error)]
pub enum IconThemeError {
    /// The source is not valid JSON or does not match the icon theme format.
    #[error("{0}")]
    Json(#[from] serde_json::Error),
    /// The theme has no name.
    #[error("missing key `name`")]
    MissingName,
    /// `extends` names a theme that is not registered.
    #[error("icon theme `{theme}` extends unknown icon theme `{parent}`")]
    UnknownParent {
        /// Theme that declares `extends`.
        theme: String,
        /// Requested parent name.
        parent: String,
    },
    /// The `extends` chain loops back on itself.
    #[error("cyclic `extends`: {0}")]
    Cycle(String),
    /// Another icon theme already uses this name.
    #[error("icon theme name `{0}` is already defined")]
    DuplicateName(String),
    /// An icon is neither listed in `icons` nor a Lucide icon name.
    #[error("`{0}` is not a Lucide icon name or an entry of `icons`")]
    UnknownIcon(String),
    /// An entry of `icons` names both a Lucide icon and an SVG file, or neither.
    #[error("icon `{0}` must set exactly one of `lucide` and `svg`")]
    AmbiguousIcon(String),
    /// A color is neither a palette slot nor `#rrggbb`.
    #[error("`{0}` is not a color: use a palette slot such as `blue`, or `#rrggbb`")]
    BadColor(String),
    /// A pattern of `file_globs` is empty or has unbalanced braces.
    #[error("`{0}` is not a valid file name pattern")]
    BadPattern(String),
    /// An SVG path leaves the theme's folder or is not an `.svg` file.
    #[error("`{0}` is not a path of an `.svg` file inside the theme's folder")]
    BadSvgPath(String),
    /// An SVG file is not an SVG or is too large to be an icon.
    #[error("`{0}` is not a usable icon: it must be an SVG of at most 64 KiB")]
    BadSvg(String),
    /// The file or directory could not be read.
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

/// An icon theme file that failed to load.
#[derive(Debug, Error)]
#[error("{}: {source}", path.display())]
pub struct IconLoadError {
    /// File (or directory) that failed.
    pub path: PathBuf,
    /// Underlying cause.
    #[source]
    pub source: IconThemeError,
}
