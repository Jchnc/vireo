//! Interface layer over GPUI: application bootstrap, theming, menus, the
//! form controls and the list rows and tabs every panel shares.
//!
//! The rest of Vireo reaches GPUI through [`gpui`], so a GPUI upgrade is
//! absorbed here.

#![warn(missing_docs)]

mod assets;
pub mod columns;
pub mod confirm;
mod editor_font;
mod file_icon;
pub mod focus;
pub mod form;
mod keys;
pub mod list;
pub mod loading;
pub mod menu;
pub mod motion;
pub mod popup;
mod resize_handle;
mod scrollbar;
mod selectable_text;
pub mod swatch;
mod theme;
mod theme_state;
pub mod tip;
pub mod title_bar;
pub mod toast;
pub mod tool_strip;
pub mod zoom;

pub use assets::Assets;
pub use editor_font::{
    EditorFont, editor_font, editor_font_offset, set_editor_font_offset, set_window_fonts,
};
pub use file_icon::{
    FileIcon, FileLanguage, INTENSITY as FILE_ICON_INTENSITY, active_icon_theme_name,
    icon_theme_names, icon_theme_samples, install_icon_themes, select_icon_theme,
    set_file_language, update_icon_themes,
};
pub use gpui_kit as gpui;
pub use keys::{KeySize, Shortcut};
pub use resize_handle::{Edge, Press, ResizeHandle, follow_pointer};
pub use scrollbar::{popup_scrollbar, scrolled, show_scrollbars_always};
pub use selectable_text::{LinkHover, OnLink, OnLinkHover, SelectableText};
pub use theme::{ActiveVireoTheme, FontOverrides, apply_theme, color, window_background};
pub use theme_state::{
    active_theme_name, install_themes, save_theme, saved_theme, select_default_theme, select_theme,
    set_font_overrides, set_zoom, theme_named, theme_names, update_themes,
};

use gpui_kit::{App, Application};

/// Creates the platform application with the bundled icon assets.
pub fn application() -> Application {
    gpui_kit::platform::application().with_assets(Assets)
}

/// Registers the component library. Call once before opening windows.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    menu::init(cx);
}
