//! The installed icon themes and which one is showing, shared by the whole
//! application: startup installs the built-in and user themes, the settings
//! and the picker switch between them, extensions add more.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::{App, AssetSource as _, Global};
use vireo_theme::{Icon, IconTheme, IconThemeRegistry};

use super::FileIcon;
use crate::assets::{Assets, register_theme_svgs};

/// How the language of a file is told from its name, for themes that give
/// languages icons.
pub type FileLanguage = fn(&str) -> Option<String>;

static LANGUAGE: OnceLock<FileLanguage> = OnceLock::new();

/// Sets how the language of a file is found; the first call wins. Themes may
/// give an icon to a language, which reaches files that no name or extension
/// of the theme does.
pub fn set_file_language(language: FileLanguage) {
    let _ = LANGUAGE.set(language);
}

/// The most names remembered per kind of lookup; a project with more
/// distinct names starts over, which costs only time.
const REMEMBERED: usize = 4096;

/// The files shown to preview a theme: a folder, then files of kinds that
/// differ in glyph and hue.
const SAMPLES: [&str; 6] = [
    "src/",
    "main.rs",
    "index.ts",
    "package.json",
    "styles.css",
    "README.md",
];

/// What the active theme answered, by name.
#[derive(Default)]
struct Remembered {
    files: HashMap<Box<str>, FileIcon>,
    /// Closed and open folders.
    folders: [HashMap<Box<str>, FileIcon>; 2],
}

struct IconThemes {
    registry: IconThemeRegistry,
    active: Arc<IconTheme>,
    remembered: RefCell<Remembered>,
}

impl Global for IconThemes {}

impl IconThemes {
    fn new(registry: IconThemeRegistry, preferred: Option<&str>) -> Self {
        register_all(&registry);
        let active = preferred
            .and_then(|name| registry.get(name))
            .map_or_else(|| Arc::clone(registry.fallback()), Arc::clone);
        Self {
            registry,
            active,
            remembered: RefCell::default(),
        }
    }

    fn file(&self, name: &str) -> FileIcon {
        let mut remembered = self.remembered.borrow_mut();
        if let Some(icon) = remembered.files.get(name) {
            return icon.clone();
        }
        let icon = resolve(
            self.active
                .file(name, || LANGUAGE.get().and_then(|language| language(name))),
            self.active.default_file(),
        );
        remember(&mut remembered.files, name, &icon);
        icon
    }

    fn folder(&self, name: &str, open: bool) -> FileIcon {
        let mut remembered = self.remembered.borrow_mut();
        let folders = &mut remembered.folders[usize::from(open)];
        if let Some(icon) = folders.get(name) {
            return icon.clone();
        }
        let icon = resolve(
            self.active.folder(name, open),
            self.active.default_folder(open),
        );
        remember(folders, name, &icon);
        icon
    }
}

fn remember(into: &mut HashMap<Box<str>, FileIcon>, name: &str, icon: &FileIcon) {
    if into.len() >= REMEMBERED {
        into.clear();
    }
    into.insert(name.into(), icon.clone());
}

/// The icon to draw for `icon`: `fallback` when `icon` is a Lucide icon that
/// Vireo does not carry, which would draw as nothing.
fn resolve(icon: &Icon, fallback: &Icon) -> FileIcon {
    let drawable = |icon: &Icon| {
        !icon.path.starts_with("icons/") || matches!(Assets.load(&icon.path), Ok(Some(_)))
    };
    let icon = if drawable(icon) { icon } else { fallback };
    if drawable(icon) {
        FileIcon::new(icon.path.clone().into(), icon.color)
    } else {
        FileIcon::plain(Lucide::File)
    }
}

/// Serves the SVG files of every installed theme, so a theme previewed
/// before it is chosen draws.
fn register_all(registry: &IconThemeRegistry) {
    for name in registry.names() {
        if let Some(theme) = registry.get(name) {
            register_theme_svgs(theme.svgs());
        }
    }
}

/// Installs `registry` and shows `preferred` when it exists, otherwise the
/// default theme.
pub fn install_icon_themes(registry: IconThemeRegistry, preferred: Option<&str>, cx: &mut App) {
    cx.set_global(IconThemes::new(registry, preferred));
}

/// Names of every installed icon theme, sorted.
pub fn icon_theme_names(cx: &App) -> Vec<String> {
    cx.try_global::<IconThemes>()
        .map(|themes| themes.registry.names().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// The icon theme showing now.
pub fn active_icon_theme_name(cx: &App) -> Option<String> {
    cx.try_global::<IconThemes>()
        .map(|themes| themes.active.name.clone())
}

/// Shows the icon theme called `name`; returns whether it exists.
pub fn select_icon_theme(name: &str, cx: &mut App) -> bool {
    let Some(themes) = cx.try_global::<IconThemes>() else {
        return false;
    };
    let Some(theme) = themes.registry.get(name).map(Arc::clone) else {
        return false;
    };
    if !Arc::ptr_eq(&themes.active, &theme) {
        let themes = cx.global_mut::<IconThemes>();
        themes.active = theme;
        themes.remembered.take();
        cx.refresh_windows();
    }
    true
}

/// Changes the installed icon themes, then shows the active one again so
/// edits to it take effect; if it is gone, the default shows.
pub fn update_icon_themes(cx: &mut App, update: impl FnOnce(&mut IconThemeRegistry)) {
    let Some(themes) = cx.try_global::<IconThemes>() else {
        return;
    };
    let active = themes.active.name.clone();
    let mut registry = std::mem::replace(
        &mut cx.global_mut::<IconThemes>().registry,
        IconThemeRegistry::with_builtins(),
    );
    update(&mut registry);
    cx.set_global(IconThemes::new(registry, Some(&active)));
    cx.refresh_windows();
}

/// A few icons of the theme called `name`, to show what it looks like
/// without choosing it: a folder and files of different kinds.
pub fn icon_theme_samples(name: &str, cx: &App) -> Vec<FileIcon> {
    let Some(theme) = cx
        .try_global::<IconThemes>()
        .and_then(|themes| themes.registry.get(name))
    else {
        return Vec::new();
    };
    SAMPLES
        .iter()
        .map(|sample| match sample.strip_suffix('/') {
            Some(folder) => resolve(theme.folder(folder, false), theme.default_folder(false)),
            None => resolve(
                theme.file(sample, || {
                    LANGUAGE.get().and_then(|language| language(sample))
                }),
                theme.default_file(),
            ),
        })
        .collect()
}

/// The icon of the file called `name` on the active theme.
pub(super) fn file(name: &str, cx: &App) -> FileIcon {
    cx.try_global::<IconThemes>()
        .map_or_else(FileIcon::generic, |themes| themes.file(name))
}

/// The icon of the folder called `name` on the active theme.
pub(super) fn folder(name: &str, open: bool, cx: &App) -> FileIcon {
    cx.try_global::<IconThemes>().map_or_else(
        || {
            FileIcon::plain(if open {
                Lucide::FolderOpen
            } else {
                Lucide::Folder
            })
        },
        |themes| themes.folder(name, open),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn themes(preferred: &str) -> IconThemes {
        IconThemes::new(IconThemeRegistry::with_builtins(), Some(preferred))
    }

    #[test]
    fn the_active_theme_answers() {
        let themes = themes("Vireo");
        assert_eq!(themes.file("main.rs").path(), "icons/file-code.svg");
        assert_eq!(themes.folder("src", false).path(), "icons/folder-code.svg");
        assert_eq!(themes.folder("src", true).path(), "icons/folder-open.svg");
        assert_eq!(themes.file("unknown.xyz"), FileIcon::plain(Lucide::File));
    }

    #[test]
    fn an_unknown_theme_name_shows_the_default() {
        assert_eq!(
            themes("Nothing Like It").active.name,
            IconThemeRegistry::DEFAULT
        );
    }

    #[test]
    fn answers_are_remembered_by_name_and_stay_the_same() {
        let themes = themes("Vireo");
        let first = themes.file("Main.RS");
        assert_eq!(themes.remembered.borrow().files.len(), 1);
        assert_eq!(themes.file("Main.RS"), first);
        assert_eq!(themes.remembered.borrow().files.len(), 1);
        // A closed and an open folder of one name are two answers.
        themes.folder("src", false);
        themes.folder("src", true);
        let remembered = themes.remembered.borrow();
        assert_eq!(
            remembered.folders.iter().map(HashMap::len).sum::<usize>(),
            2
        );
    }

    #[test]
    fn what_is_remembered_has_a_limit() {
        let themes = themes("Vireo");
        for at in 0..REMEMBERED + 10 {
            themes.file(&format!("file-{at}.rs"));
        }
        assert!(themes.remembered.borrow().files.len() <= REMEMBERED);
    }

    #[test]
    fn a_lucide_icon_vireo_does_not_carry_is_not_drawn_as_nothing() {
        let missing = Icon {
            path: "icons/this-icon-does-not-exist.svg".into(),
            color: vireo_theme::IconColor::NEUTRAL,
        };
        let fallback = Icon {
            path: "icons/folder.svg".into(),
            color: vireo_theme::IconColor::NEUTRAL,
        };
        assert_eq!(resolve(&missing, &fallback).path(), "icons/folder.svg");
        let nowhere = Icon {
            path: "icons/neither-is-this.svg".into(),
            color: vireo_theme::IconColor::NEUTRAL,
        };
        assert_eq!(resolve(&missing, &nowhere), FileIcon::plain(Lucide::File));
    }

    #[test]
    fn every_bundled_theme_draws_only_icons_that_are_embedded() {
        let registry = IconThemeRegistry::with_builtins();
        register_all(&registry);
        for name in registry.names() {
            let theme = registry.get(name).expect("listed");
            for icon in theme.icons() {
                assert!(
                    matches!(Assets.load(&icon.path), Ok(Some(_))),
                    "{name} draws {}, which is not embedded: add it to crates/ui/src/assets.rs",
                    icon.path
                );
            }
        }
    }
}
