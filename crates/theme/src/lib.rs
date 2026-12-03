//! Headless theme model for Vireo: format, loading, inheritance and hot reload.

#![warn(missing_docs)]

mod color;
mod error;
mod icon_theme;
mod registry;
mod schema;
mod theme;
mod watcher;

pub use color::{Color, ParseColorError};
pub use error::{IconLoadError, IconThemeError, LoadError, ThemeError};
pub use icon_theme::{
    ASSET_DIR as ICON_ASSET_DIR, Entry as IconEntry, GlobEntry, Icon, IconColor, IconDef,
    IconTheme, IconThemeFile, IconThemeRegistry, Tone,
};
pub use registry::ThemeRegistry;
pub use schema::{icon_theme_json_schema, json_schema};
pub use theme::{
    Appearance, Backdrop, FileIconColors, Fonts, GraphColors, MergeColors, Radius, SYNTAX_CLASSES,
    SyntaxStyle, TerminalColors, Theme, UiColors, WindowStyle,
};
pub use watcher::ThemeWatcher;
