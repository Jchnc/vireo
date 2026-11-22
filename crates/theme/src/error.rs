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
