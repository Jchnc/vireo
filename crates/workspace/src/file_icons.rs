//! The icon each surface draws for a file, which follows the
//! `workbench.file_icons` setting: the icon of its language, or the generic
//! icon the surface drew before there were any.

use vireo_ui::FileIcon;
use vireo_ui::gpui::App;
use vireo_ui::gpui::assets::IconName;

use crate::settings;

/// `icon` when file icons are on, otherwise `generic` with no hue.
pub(crate) fn shown(icon: FileIcon, generic: IconName, cx: &App) -> FileIcon {
    if settings::file_icons(cx) {
        icon
    } else {
        FileIcon::plain(generic)
    }
}

/// The icon of the file called `name`.
pub(crate) fn of_name(name: &str, generic: IconName, cx: &App) -> FileIcon {
    shown(FileIcon::of_name(name), generic, cx)
}
