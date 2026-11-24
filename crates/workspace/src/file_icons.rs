//! The icon each surface draws for a file or a folder: the one the active
//! icon theme gives it, or, when `workbench.file_icons` is off, the generic
//! icon the surface drew before there were any.
//!
//! Every surface asks here, so they agree.

use std::path::{Path, PathBuf};

use vireo_language::LanguageRegistry;
use vireo_theme::IconThemeRegistry;
use vireo_ui::FileIcon;
use vireo_ui::gpui::App;
use vireo_ui::gpui::assets::IconName;

use crate::settings;

const SCHEMA_FILE: &str = "icon-theme.schema.json";

/// Where the user's icon themes are: `icon-themes` in the configuration
/// folder.
pub(crate) fn user_dir() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join("icon-themes"))
}

/// Makes the icon themes available: the built-in ones, then the user's, with
/// `chosen` showing. Lets themes give icons to languages, which are found as
/// the editor finds them, including the file associations of extensions.
pub(crate) fn install(chosen: &str, cx: &mut App) {
    vireo_ui::set_file_language(|name| {
        LanguageRegistry::new()
            .for_path(Path::new(name), None)
            .map(|language| language.name().to_owned())
    });
    let mut registry = IconThemeRegistry::with_builtins();
    load_user_themes(&mut registry);
    vireo_ui::install_icon_themes(registry, Some(chosen), cx);
}

fn load_user_themes(registry: &mut IconThemeRegistry) {
    if let Some(dir) = user_dir().filter(|dir| dir.is_dir()) {
        write_schema(&dir);
        for err in registry.load_dir(&dir) {
            tracing::warn!("{err}");
        }
    }
}

/// Puts the schema of icon themes next to them, which theme files point to
/// with `"$schema": "./icon-theme.schema.json"`; rewritten only when it
/// changed.
fn write_schema(dir: &Path) {
    let path = dir.join(SCHEMA_FILE);
    let schema = vireo_theme::icon_theme_json_schema();
    if std::fs::read_to_string(&path).is_ok_and(|current| current == schema) {
        return;
    }
    if let Err(err) = std::fs::write(&path, schema) {
        tracing::warn!("cannot write {}: {err}", path.display());
    }
}

/// Reads the user's icon themes again, so that one edited or added since
/// startup shows up.
pub(crate) fn reload_user_themes(cx: &mut App) {
    vireo_ui::update_icon_themes(cx, load_user_themes);
}

/// Shows the icon theme called `name`, or the default when there is none of
/// that name.
pub(crate) fn choose_theme(name: &str, cx: &mut App) {
    if !vireo_ui::select_icon_theme(name, cx) {
        vireo_ui::select_icon_theme(IconThemeRegistry::DEFAULT, cx);
    }
}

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
    shown(FileIcon::of_name(name, cx), generic, cx)
}

/// The icon of the folder called `name`, open or closed.
pub(crate) fn folder(name: &str, open: bool, cx: &App) -> FileIcon {
    if settings::file_icons(cx) {
        FileIcon::folder(name, open, cx)
    } else {
        FileIcon::plain(if open {
            IconName::FolderOpen
        } else {
            IconName::Folder
        })
    }
}
