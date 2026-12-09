//! Interface layer over GPUI: application bootstrap, theming, menus, the
//! form controls and the list rows and tabs every panel shares.
//!
//! The rest of Vireo reaches GPUI through [`gpui`], so a GPUI upgrade is
//! absorbed here.

#![warn(missing_docs)]

mod assets;
pub mod bytes;
pub mod columns;
pub mod confirm;
pub mod drag;
mod editor_font;
mod file_icon;
pub mod focus;
mod font_features;
pub mod form;
mod keys;
pub mod link;
pub mod list;
pub mod loading;
pub mod measure;
pub mod menu;
pub mod motion;
pub mod overlay;
pub mod placement;
pub mod popup;
mod resize_handle;
pub mod reveal;
mod scrollbar;
mod selectable_text;
pub mod sidebar;
pub mod surface;
pub mod swatch;
mod theme;
mod theme_state;
pub mod tip;
pub mod title_bar;
pub mod toast;
pub mod tool_strip;
pub mod top_bar;
pub mod unsaved;
pub mod zoom;

pub use assets::{Assets, lucide};
pub use editor_font::{
    EditorFont, editor_font, editor_font_offset, set_editor_font_offset, set_window_fonts,
};
pub use file_icon::{
    FileIcon, FileLanguage, INTENSITY as FILE_ICON_INTENSITY, active_icon_theme_name,
    icon_theme_names, icon_theme_samples, install_icon_themes, select_icon_theme,
    set_file_language, update_icon_themes,
};
pub use font_features::{ligatures, parse_features};
pub use gpui_kit as gpui;
pub use gpui_kit::base::occlusion;
pub use keys::{KeySize, PRIMARY_KEY, Shortcut, primary, primary_held};
pub use resize_handle::{Edge, Press, ResizeHandle, follow_pointer, follow_pointer_event};
pub use scrollbar::{
    SCROLLBAR_GUTTER, ScrollGutter, popup_gutter, popup_scrollbar, scrolled, show_scrollbars_always,
};
pub use selectable_text::{LinkHover, OnLink, OnLinkHover, SelectableText};
pub use theme::{
    ActiveVireoTheme, FontOverrides, MIN_WINDOW_WIDTH, apply_theme, color, window_background,
};
pub use theme_state::{
    active_theme_name, install_themes, replace_missing_theme, save_theme, saved_theme,
    select_default_theme, select_theme, set_font_overrides, set_zoom, theme_named, theme_names,
    update_themes,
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
    // The cards of a toast and of a dialog cast the shadow of every other popup, which their
    // library hard-codes.
    cx.set_global(gpui_kit::base::ToastShadow(popover_shadow));
    cx.set_global(gpui_kit::component::dialog::DialogShadow(popover_shadow));
}

/// The shadow of a floating surface at `strength` of its ink, on the theme of the window.
fn popover_shadow(strength: f32, cx: &App) -> Vec<gpui_kit::BoxShadow> {
    surface::shadow_at(
        gpui_kit::component::ActiveTheme::theme(cx).is_dark(),
        strength,
    )
}

/// The handle of the operating system's window behind `window`, as the
/// number the platform names it by: the `HWND` on Windows. `None` where
/// the window has no such handle.
#[cfg(windows)]
pub fn native_window(window: &gpui_kit::Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// The handle of the operating system's window behind `window`: only Windows has one that is
/// a number.
#[cfg(not(windows))]
pub fn native_window(_window: &gpui_kit::Window) -> Option<isize> {
    None
}

/// What a web view is made a child of, as the number its platform names it by: the `HWND` of the
/// window on Windows, the `NSView` that holds the window's content on macOS. On Linux there is an
/// X11 window under X11 and none under Wayland, which cannot hold another window; the web view
/// there is not a window and has no use for either.
pub fn web_view_parent(window: &gpui_kit::Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        RawWindowHandle::AppKit(handle) => isize::try_from(handle.ns_view.as_ptr().addr()).ok(),
        RawWindowHandle::Xcb(handle) => isize::try_from(handle.window.get()).ok(),
        RawWindowHandle::Xlib(handle) => isize::try_from(handle.window).ok(),
        _ => None,
    }
}
