//! Headless theme model for Vireo: format, loading, inheritance and hot reload.

#![warn(missing_docs)]

mod color;
mod error;
mod registry;
mod schema;
mod theme;
mod watcher;

pub use color::{Color, ParseColorError};
pub use error::{LoadError, ThemeError};
pub use registry::ThemeRegistry;
pub use schema::json_schema;
pub use theme::{
    Appearance, Backdrop, FileIconColors, Fonts, GraphColors, MergeColors, Radius, SyntaxStyle,
    TerminalColors, Theme, UiColors, WindowStyle,
};
pub use watcher::ThemeWatcher;
