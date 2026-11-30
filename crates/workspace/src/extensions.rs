//! Extensions installed in the user's extension folder: their themes,
//! language associations and servers, and the Luau host that runs their
//! scripts.
//!
//! Scripts run on their own threads; what they ask of the interface comes
//! back here as [`Request`]s and is carried out in the most recently used
//! window.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc;
use serde_json::Value;
use vireo_extensions::{
    CommandContext, EditorSnapshot, Event, Extension, Host, MenuPlace, Profile, Request,
    ServerContribution, Token, When, load_dir,
};
// The derive of `Action` expands to `gpui::...` paths.
use vireo_ui::gpui;
use vireo_ui::gpui::{Action, App, AssetSource as _, Global, SharedString};
use vireo_ui::menu::{Menu, MenuItem};

use crate::Workspace;

/// Runs the extension command `id`. The key bindings, menu items and status
/// items of extensions carry it.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = extensions, no_json)]
pub(crate) struct RunExtensionCommand {
    pub id: String,
    /// The file or folder the command is about, when a menu on it ran it.
    pub path: Option<String>,
}

/// A status bar item an extension declares in its manifest.
#[derive(Clone)]
pub(crate) struct StatusSpec {
    pub extension: String,
    pub id: String,
    pub text: String,
    /// The path of the icon, when Vireo has it.
    pub icon: Option<SharedString>,
    pub tooltip: Option<String>,
    pub command: Option<String>,
    pub when: Option<When>,
}

/// A command an extension adds to a context menu.
#[derive(Clone)]
pub(crate) struct MenuSpec {
    pub place: MenuPlace,
    pub command: String,
    pub title: String,
    pub when: Option<When>,
}

/// Everything loaded from the extension folder.
pub(crate) struct Extensions {
    host: Arc<Host>,
    pub(crate) list: Vec<Extension>,
    /// Command palette entries as title and command id.
    pub(crate) commands: Vec<(String, String)>,
    pub(crate) servers: Vec<ServerContribution>,
    pub(crate) status_items: Vec<StatusSpec>,
    pub(crate) menus: Vec<MenuSpec>,
}

impl Global for Extensions {}

impl Extensions {
    /// The commands to list in the menu of `place` for a file in `language`.
    pub(crate) fn menu_commands(
        &self,
        place: MenuPlace,
        language: Option<&str>,
    ) -> impl Iterator<Item = &MenuSpec> {
        self.menus
            .iter()
            .filter(move |spec| spec.place == place)
            .filter(move |spec| {
                spec.when
                    .as_ref()
                    .is_none_or(|when| when.holds(true, language))
            })
    }
}

/// The items extensions contribute to the menu of `place` about `path`.
pub(crate) fn menu_items(place: MenuPlace, path: Option<&Path>, cx: &App) -> Vec<MenuItem> {
    let Some(extensions) = cx.try_global::<Extensions>() else {
        return Vec::new();
    };
    let language = path
        .and_then(|path| vireo_editor_view::languages(cx).for_path(path, None))
        .map(|language| language.name().to_owned());
    extensions
        .menu_commands(place, language.as_deref())
        .map(|spec| {
            let action = RunExtensionCommand {
                id: spec.command.clone(),
                path: path.map(|path| path.display().to_string()),
            };
            MenuItem::action(spec.title.clone(), action)
        })
        .collect()
}

/// Adds the items extensions contribute to the menu of `place` about `path`,
/// after a separator. A menu none contribute to stays as it is.
pub(crate) fn add_menu_items(menu: Menu, place: MenuPlace, path: Option<&Path>, cx: &App) -> Menu {
    let items = menu_items(place, path, cx);
    if items.is_empty() {
        return menu;
    }
    items.into_iter().fold(menu.separator(), Menu::item)
}

/// Where extensions are installed.
pub fn extensions_dir() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join("extensions"))
}

/// The path of the Lucide icon `name` when Vireo has it.
pub(crate) fn icon_path(name: &str) -> Option<SharedString> {
    let path = format!("icons/{name}.svg");
    vireo_ui::Assets
        .load(&path)
        .ok()
        .flatten()
        .map(|_| path.into())
}

/// Loads the installed extensions and starts those that run at startup.
/// Call after the first frame; calling again reloads them.
pub fn load_extensions(cx: &mut App) {
    if let Some(old) = cx.try_global::<Extensions>() {
        old.host.deactivate_all();
    }
    let Some(dir) = extensions_dir() else {
        return;
    };
    let (list, errors) = if dir.is_dir() {
        load_dir(&dir)
    } else {
        (Vec::new(), Vec::new())
    };
    for err in &errors {
        tracing::warn!("{err}");
    }

    // Themes live in the extensions' own folders.
    let theme_dirs: Vec<PathBuf> = list
        .iter()
        .flat_map(Extension::theme_paths)
        .filter_map(|path| path.parent().map(Path::to_path_buf))
        .collect();
    if !theme_dirs.is_empty() {
        vireo_ui::update_themes(cx, |registry| {
            for dir in &theme_dirs {
                for err in registry.load_dir(dir) {
                    tracing::warn!("{err}");
                }
            }
        });
    }

    let languages = vireo_editor_view::languages(cx);
    languages.clear_associations();
    for extension in &list {
        for language in &extension.manifest.languages {
            if !languages.associate(&language.name, &language.extensions, &language.file_names) {
                tracing::warn!(
                    extension = %extension.manifest.id,
                    "unknown language {:?} in a file association",
                    language.name
                );
            }
        }
    }

    // After the associations, which the icons of languages follow: asking
    // again for every icon is how a changed association shows.
    let icon_themes: Vec<PathBuf> = list.iter().flat_map(Extension::icon_theme_paths).collect();
    vireo_ui::update_icon_themes(cx, |registry| {
        for path in &icon_themes {
            for err in registry.load_file(path) {
                tracing::warn!("{err}");
            }
        }
    });

    let (sender, mut requests) = mpsc::unbounded();
    let host = Arc::new(Host::new(move |request| {
        let _ = sender.unbounded_send(request);
    }));
    host.register(&list);
    host.activate_on_startup();

    let commands = list
        .iter()
        .flat_map(|extension| {
            extension.manifest.commands.iter().map(|command| {
                (
                    extension.manifest.palette_title(command),
                    command.id.clone(),
                )
            })
        })
        .collect();
    let servers = list
        .iter()
        .flat_map(|extension| extension.manifest.language_servers.clone())
        .collect();
    crate::settings::extension::register(&list);
    let status_items = list.iter().flat_map(status_specs).collect();
    let menus = list.iter().flat_map(menu_specs).collect();
    let bindings = list
        .iter()
        .flat_map(|extension| crate::extension_keys::bindings(extension, cx))
        .collect();
    crate::keybindings::set_extension_bindings(bindings, cx);
    cx.set_global(Extensions {
        host,
        list,
        commands,
        servers,
        status_items,
        menus,
    });

    cx.spawn(async move |cx| {
        while let Some(request) = requests.next().await {
            cx.update(|cx| carry_out(request, cx));
        }
    })
    .detach();

    // Files opened before this finished, such as the ones of the last
    // session, found no server an extension contributes. Windows cannot be
    // updated while one of them runs the frame that called this.
    cx.defer(|cx| {
        for target in crate::windows::all(cx) {
            target.update(cx, Workspace::extension_servers_loaded);
            target.update(cx, |workspace, _, cx| workspace.push_extension_settings(cx));
        }
    });
}

fn status_specs(extension: &Extension) -> impl Iterator<Item = StatusSpec> + '_ {
    extension
        .manifest
        .status_items
        .iter()
        .map(|item| StatusSpec {
            extension: extension.manifest.id.clone(),
            id: item.id.clone(),
            text: item.text.clone(),
            icon: item.icon.as_deref().and_then(icon_path),
            tooltip: item.tooltip.clone(),
            command: item.command.clone(),
            when: item.when.clone(),
        })
}

fn menu_specs(extension: &Extension) -> impl Iterator<Item = MenuSpec> + '_ {
    extension.manifest.menus.iter().filter_map(|menu| {
        let command = extension
            .manifest
            .commands
            .iter()
            .find(|command| command.id == menu.command)?;
        Some(MenuSpec {
            place: menu.place,
            command: menu.command.clone(),
            title: command.title.clone(),
            when: menu.when.clone(),
        })
    })
}

pub(crate) fn run_command(id: &str, context: CommandContext, cx: &App) -> Result<(), String> {
    let extensions = cx
        .try_global::<Extensions>()
        .ok_or_else(|| "Extensions are not loaded.".to_owned())?;
    extensions
        .host
        .run_command(id, context)
        .map_err(|err| err.to_string())
}

/// Whether any extension is installed. Without one there is nothing to tell.
pub(crate) fn any_loaded(cx: &App) -> bool {
    cx.try_global::<Extensions>()
        .is_some_and(|extensions| !extensions.list.is_empty())
}

pub(crate) fn emit(event: Event, cx: &App) {
    if let Some(extensions) = cx.try_global::<Extensions>() {
        extensions.host.emit(event);
    }
}

/// Tells extensions what the active editor and the open folders are. Call
/// before the event that reports a change, so handlers read the new state.
pub(crate) fn publish(editor: Option<EditorSnapshot>, folders: Vec<PathBuf>, cx: &App) {
    if let Some(extensions) = cx.try_global::<Extensions>() {
        extensions.host.set_editor(editor);
        extensions.host.set_folders(folders);
    }
}

/// Gives an extension the values people set for its settings.
pub(crate) fn set_settings(extension: &str, values: serde_json::Map<String, Value>, cx: &App) {
    if let Some(extensions) = cx.try_global::<Extensions>() {
        extensions.host.set_settings(extension, values);
    }
}

/// Gives the script the answer to a question it asked.
pub(crate) fn answer(token: &Token, answer: Result<Value, String>, cx: &App) {
    if let Some(extensions) = cx.try_global::<Extensions>() {
        extensions.host.answer(token, answer);
    }
}

/// What each running extension has cost so far, by extension id.
pub fn profiles(cx: &App) -> Vec<(String, Profile)> {
    cx.try_global::<Extensions>()
        .map(|extensions| extensions.host.profiles())
        .unwrap_or_default()
}

/// Runs an extension command in the window used last, as a click on a
/// status bar item or a key binding without a window around it asks.
pub(crate) fn run_in_window(id: String, cx: &mut App) {
    cx.defer(move |cx| {
        if let Some(target) = crate::windows::last_used(cx) {
            target.update(cx, |workspace, window, cx| {
                workspace.run_extension_command(&id, window, cx);
            });
        }
    });
}

/// Does what a script asked, in the window used last.
fn carry_out(request: Request, cx: &mut App) {
    let Some(target) = crate::windows::last_used(cx) else {
        return;
    };
    target.update(cx, |workspace, window, cx| {
        workspace.extension_request(request, window, cx);
    });
}
