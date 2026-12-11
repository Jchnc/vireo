//! Extensions installed in the user's extension folder: their themes,
//! language associations and servers, and the Luau host that runs their
//! scripts.
//!
//! Scripts run on their own threads; what they ask of the interface comes
//! back here as [`Request`]s and is carried out in the most recently used
//! window. The folders are read on a background thread, so that neither
//! startup nor a reload waits for the disk.

pub(crate) mod builtin;
pub(crate) mod catalog;
pub(crate) mod details;
mod develop;
pub(crate) mod gallery;
mod language_problems;
pub(crate) mod system;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use futures::StreamExt as _;
use futures::channel::mpsc;
use serde_json::Value;
use vireo_extensions::{
    Activity, BUILTIN_COMMANDS, BuiltinCommand, CommandContext, DebugEvent, DebuggerContribution,
    EditorSnapshot, Event, Extension, Folder, FunctionCost, Host, MenuPlace, PREFERENCES_FILE,
    Preferences, Profile, ProviderInfo, ProviderKind, ProviderRequest, Provision, Request,
    ServerContribution, Severity, Snippet, SwitchedOff, Token, ToolAction, ViewEvent, ViewLocation,
    ViewState, ViewTool, ViewUpdate, When, builtin_command, check, script_site,
};
// The derive of `Action` expands to `gpui::...` paths.
use vireo_language::Contribution;
use vireo_ui::gpui;
use vireo_ui::gpui::{Action, App, AppContext as _, AssetSource as _, Global, SharedString, Task};
use vireo_ui::menu::{Menu, MenuItem};

use catalog::{Entry, Origin, State};

use crate::extension_views::ViewId;

/// The number of the latest event sent to a view, which the extension's updates echo back.
static VIEW_EVENTS: AtomicU64 = AtomicU64::new(0);

/// A view an extension contributes.
pub(crate) struct ViewDecl {
    pub extension: String,
    pub id: ViewId,
    pub title: String,
    pub location: ViewLocation,
    /// The Lucide name of its icon.
    pub icon: Option<String>,
    /// The buttons its header has until the script sets others.
    pub tools: Vec<ViewTool>,
}

/// Shows the view `id` of an extension as a tab of the bottom panel. The tabs carry it.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = extensions, no_json)]
pub(crate) struct ShowPanelView {
    pub id: String,
}

/// Opens the file at `path` in a tab. A link in a text of an extension carries it.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = extensions, no_json)]
pub(crate) struct OpenExtensionFile {
    pub path: String,
}

/// Runs the extension command `id`. The key bindings, menu items and status
/// items of extensions carry it.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = extensions, no_json)]
pub(crate) struct RunExtensionCommand {
    pub id: String,
    /// The file or folder the command is about, when a menu on it ran it.
    pub path: Option<String>,
}

/// A page an extension declares: a tab it can open.
#[derive(Clone)]
pub(crate) struct PageDecl {
    pub extension: String,
    pub id: String,
    pub title: String,
    /// The Lucide name of its icon.
    pub icon: Option<String>,
    /// The HTML file of the extension folder a web page shows.
    pub webview: Option<String>,
}

/// A file type an extension opens in one of its pages.
#[derive(Clone)]
pub(crate) struct EditorDecl {
    pub extension: String,
    pub title: String,
    pub page: String,
    /// Whether opening a file of the type shows it here rather than in the text editor.
    pub default: bool,
    contribution: vireo_extensions::EditorContribution,
}

impl EditorDecl {
    /// Whether the editor opens a file with this name.
    pub(crate) fn opens(&self, file_name: &str) -> bool {
        self.contribution.matches(file_name)
    }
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
    /// The extensions that are switched on, which the host knows.
    pub(crate) list: Vec<Extension>,
    /// Command palette entries as title and command id.
    pub(crate) commands: Vec<(String, String)>,
    pub(crate) servers: Vec<ServerContribution>,
    pub(crate) status_items: Vec<StatusSpec>,
    pub(crate) menus: Vec<MenuSpec>,
    /// The views of the extensions that are switched on.
    pub(crate) views: Vec<ViewDecl>,
    /// Their pages.
    pub(crate) pages: Vec<PageDecl>,
    /// The file types they open in those pages.
    pub(crate) editors: Vec<EditorDecl>,
    /// The counts on the icons of views, by view.
    pub(crate) badges: HashMap<ViewId, u32>,
    /// The buttons scripts put in the headers of their views, by view, in place of the declared.
    pub(crate) tools: HashMap<ViewId, Vec<ViewTool>>,
    /// Every folder found, including those that did not load and those switched off.
    entries: Vec<Entry>,
    preferences: Preferences,
    /// What each extension's script last failed with, by id.
    failures: HashMap<String, String>,
    /// The marks extensions draw on files in the explorer, and what each path is marked with.
    pub(crate) file_marks: system::FileMarks,
    /// Folders whose themes and icon themes the registries hold.
    contributed: Contributed,
    /// What is wrong in the folders under development, by key of the extension.
    problems: HashMap<String, Vec<Problem>>,
    /// The extensions that keep taking long, by id, with how many slow calls the last minute
    /// held when they were reported, and whether the monitor was opened since. They stay until
    /// the extension starts over or is switched off.
    slow: HashMap<String, (u32, bool)>,
}

/// A mistake in a file of an extension under development.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Problem {
    /// The file, as a path.
    pub file: PathBuf,
    /// The 1-based line, when it is known.
    pub line: Option<usize>,
    pub error: bool,
    pub message: String,
}

impl Global for Extensions {}

/// Where the registries got the themes of extensions from, to take them out again.
#[derive(Default, PartialEq, Eq)]
struct Contributed {
    theme_dirs: Vec<PathBuf>,
    icon_themes: Vec<PathBuf>,
    /// Whether the language registry holds languages of extensions, to take out again.
    languages: bool,
    /// What the registries were told to leave out because an extension that comes with Vireo is
    /// switched off.
    switched_off: SwitchedOff,
}

/// An extension as the interface lists it.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    /// What names it in events: its folder.
    pub key: String,
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub description: Option<String>,
    pub origin: Origin,
    pub state: State,
    pub enabled: bool,
    /// Whether it cannot be switched off: the defaults of Vireo are what it falls back to.
    pub locked: bool,
    /// What a row says besides the description when something changed what the extension does:
    /// that an installed extension replaced a built-in language.
    pub note: Option<String>,
    pub dir: PathBuf,
    loaded: bool,
    search: String,
}

impl Item {
    /// Whether the manifest could be read, so the extension can be switched and reloaded.
    pub(crate) fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// Whether every word of `query` is found in its name, id, description or authors.
    pub(crate) fn matches(&self, query: &str) -> bool {
        catalog::matches(&self.search, query)
    }
}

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

/// Where the user's choices about extensions are kept.
fn preferences_path() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join(PREFERENCES_FILE))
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
/// Call after the first frame.
pub fn load_extensions(cx: &mut App) {
    reload(cx).detach();
    gallery::schedule_checks(cx);
}

/// Reads the folders again, off the interface thread, and starts over with what they hold: every
/// script is stopped, and those that run at startup are started.
pub(crate) fn reload(cx: &mut App) -> Task<()> {
    let (dir, preferences_file) = (extensions_dir(), preferences_path());
    cx.spawn(async move |cx| {
        let scanned = cx
            .background_spawn({
                let dir = dir.clone();
                async move {
                    let started = Instant::now();
                    let preferences = preferences_file
                        .as_deref()
                        .map(Preferences::load)
                        .unwrap_or_default();
                    let scan = catalog::scan(dir.as_deref(), &preferences);
                    let entries = catalog::entries(dir.as_deref(), scan, &preferences);
                    tracing::debug!(
                        took_ms = started.elapsed().as_secs_f64() * 1000.0,
                        count = entries.len(),
                        "extensions scanned"
                    );
                    (preferences, entries)
                }
            })
            .await;
        cx.update(|cx| start(scanned.0, scanned.1, cx));
    })
}

/// Replaces what is loaded with `entries`.
fn start(preferences: Preferences, entries: Vec<Entry>, cx: &mut App) {
    let old = cx.try_global::<Extensions>();
    if let Some(old) = old {
        old.host.deactivate_all();
    }
    let contributed = if cx.has_global::<Extensions>() {
        cx.remove_global::<Extensions>().contributed
    } else {
        Contributed::default()
    };

    let (sender, requests) = mpsc::unbounded();
    let host = Arc::new(Host::new(move |request| {
        let _ = sender.unbounded_send(request);
    }));
    if let Some(config) = vireo_platform::config_dir() {
        host.set_storage_dir(config.join("extension-data"));
    }
    cx.set_global(Extensions {
        host,
        list: Vec::new(),
        commands: Vec::new(),
        servers: Vec::new(),
        status_items: Vec::new(),
        menus: Vec::new(),
        views: Vec::new(),
        pages: Vec::new(),
        editors: Vec::new(),
        badges: HashMap::new(),
        tools: HashMap::new(),
        entries,
        preferences,
        failures: HashMap::new(),
        file_marks: system::FileMarks::default(),
        contributed,
        problems: HashMap::new(),
        slow: HashMap::new(),
    });
    language_problems::watch(cx);
    apply(true, cx);
    // Every script started over, so every view is drawn anew.
    announce(
        Changes {
            fresh: true,
            ..Changes::default()
        },
        cx,
    );
    check_develop_folders(cx);
    develop::watch(cx);
    forward_requests(requests, cx);
}

/// Brings the host, the registries and the windows in line with the entries: what is switched on
/// is registered and what runs at startup is started. `reread` reads the files of themes again.
fn apply(reread: bool, cx: &mut App) {
    let mut contributed = std::mem::take(&mut cx.global_mut::<Extensions>().contributed);
    let (list, refused, servers_before, debuggers_before) = {
        let state = cx.global_mut::<Extensions>();
        let list: Vec<Extension> = state
            .entries
            .iter()
            .filter(|entry| entry.enabled)
            .filter_map(|entry| entry.extension().cloned())
            .collect();
        // What an extension declares under another one's name is not registered anywhere.
        let (list, refused) = vireo_extensions::settle_claims(&list);
        let debuggers_before = debuggers_of(&state.list);
        (
            list,
            refused,
            std::mem::take(&mut state.servers),
            debuggers_before,
        )
    };
    let applied = contribute(&list, &mut contributed, reread, cx);
    // What extensions add to windows goes with them: key bindings, the settings page, status bar
    // items and menu entries are rebuilt from the extensions that are switched on.
    let bindings = list
        .iter()
        .flat_map(|extension| crate::extension_keys::bindings(extension, cx))
        .collect();
    crate::keybindings::set_extension_bindings(bindings, cx);
    let settings_changed = crate::settings::extension::register(&list);

    let state = cx.global_mut::<Extensions>();
    state.host.register(&list);
    state.host.activate_on_startup();
    // A folder under development runs as soon as it loads, so that its mistakes show.
    for entry in &state.entries {
        let Some(extension) = entry.extension().filter(|_| entry.enabled) else {
            continue;
        };
        if entry.origin == Origin::Develop
            && extension.manifest.main.is_some()
            && !state.host.is_active(&extension.manifest.id)
            && let Err(error) = state.host.activate(extension)
        {
            state
                .failures
                .insert(extension.manifest.id.clone(), error.to_string());
        }
    }
    state.commands = list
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
    state.servers = list
        .iter()
        .flat_map(|extension| extension.manifest.language_servers.clone())
        .collect();
    let debuggers_now = debuggers_of(&list);
    let changes = Changes {
        servers: state.servers != servers_before,
        settings: settings_changed,
        languages: applied.languages,
        builtin_languages: applied.builtin_languages,
        debuggers: debuggers_before != debuggers_now,
        theme_fallback: applied.theme_fallback,
        ..Changes::default()
    };
    state.status_items = list.iter().flat_map(status_specs).collect();
    state.menus = list.iter().flat_map(menu_specs).collect();
    state.views = view_decls(&list);
    state.pages = page_decls(&list);
    state.editors = editor_decls(&list);
    state.commands.extend(state.pages.iter().map(|page| {
        let name = list
            .iter()
            .find(|extension| extension.manifest.id == page.extension)
            .map_or_else(
                || page.extension.clone(),
                |extension| extension.manifest.name.clone(),
            );
        (format!("{name}: {}", page.title), page.id.clone())
    }));
    let declared: HashSet<ViewId> = state.views.iter().map(|view| view.id).collect();
    state.badges.retain(|id, _| declared.contains(id));
    state.tools.retain(|id, _| declared.contains(id));
    state.list = list;
    state.contributed = contributed;
    announce(changes, cx);
    for claim in refused {
        tracing::warn!(extension = claim.extension, "{}", claim.message);
        record_failure(&claim.extension, &claim.message, cx);
    }
}

/// The debuggers the extensions of `list` declare.
fn debuggers_of(list: &[Extension]) -> Vec<DebuggerContribution> {
    list.iter()
        .flat_map(|extension| extension.manifest.debuggers.clone())
        .collect()
}

/// A color theme that was showing and is not any more, and the one that shows instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThemeFallback {
    pub from: String,
    pub to: String,
}

/// Puts what the extensions of `list` contribute to the registries, and takes out what extensions
/// that are gone contributed. What comes with Vireo and is switched off is left out of the
/// registries in the same pass.
fn contribute(
    list: &[Extension],
    contributed: &mut Contributed,
    reread: bool,
    cx: &mut App,
) -> Applied {
    let off = SwitchedOff::of(&cx.global::<Extensions>().preferences);

    // Themes live in the extensions' own folders.
    let mut theme_dirs: Vec<PathBuf> = list
        .iter()
        .flat_map(Extension::theme_paths)
        .filter_map(|path| path.parent().map(Path::to_path_buf))
        .collect();
    theme_dirs.dedup();
    if reread || theme_dirs != contributed.theme_dirs {
        let gone: Vec<PathBuf> = contributed
            .theme_dirs
            .iter()
            .filter(|dir| !theme_dirs.contains(dir))
            .cloned()
            .collect();
        if !theme_dirs.is_empty() || !gone.is_empty() {
            vireo_ui::update_themes(cx, |registry| {
                for dir in &gone {
                    registry.remove_dir(dir);
                }
                for dir in &theme_dirs {
                    for err in registry.load_dir(dir) {
                        tracing::warn!("{err}");
                    }
                }
            });
        }
        contributed.theme_dirs = theme_dirs;
    }
    if off.themes != contributed.switched_off.themes {
        vireo_ui::update_themes(cx, |registry| registry.set_disabled(&off.themes));
    }
    // A theme that is gone from the list cannot go on showing: the default for the appearance
    // of the system does.
    let theme_fallback = keep_a_theme(cx);

    // Languages go through the registry that Vireo's own do. Nothing is read or compiled here:
    // grammars and queries load the first time a file of the language is parsed.
    let languages: Vec<Contribution> = list
        .iter()
        .flat_map(|extension| {
            extension
                .manifest
                .languages
                .iter()
                .map(|language| Contribution {
                    owner: extension.manifest.id.clone(),
                    spec: language.spec(&extension.dir),
                })
        })
        .collect();
    let language_change = !languages.is_empty()
        || contributed.languages
        || off.languages != contributed.switched_off.languages;
    if language_change {
        contributed.languages = !languages.is_empty();
        vireo_editor_view::languages(cx).configure(&off.languages, languages);
    }

    // After the associations, which the icons of languages follow: asking
    // again for every icon is how a changed association shows.
    let icon_themes: Vec<PathBuf> = list.iter().flat_map(Extension::icon_theme_paths).collect();
    let gone: Vec<PathBuf> = contributed
        .icon_themes
        .iter()
        .filter(|path| !icon_themes.contains(path))
        .cloned()
        .collect();
    if !icon_themes.is_empty() || !gone.is_empty() {
        vireo_ui::update_icon_themes(cx, |registry| {
            for path in &gone {
                registry.remove_file(path);
            }
            for path in &icon_themes {
                for err in registry.load_file(path) {
                    tracing::warn!("{err}");
                }
            }
        });
    }
    contributed.icon_themes = icon_themes;
    if off.icon_themes != contributed.switched_off.icon_themes {
        vireo_ui::update_icon_themes(cx, |registry| registry.set_disabled(&off.icon_themes));
        // The one the settings name shows again when it is back, and the default shows while it
        // is not.
        if let Some(chosen) = cx
            .try_global::<crate::settings::Settings>()
            .map(|settings| settings.workbench.icon_theme.clone())
        {
            crate::file_icons::choose_theme(&chosen, cx);
        }
    }
    let builtin_languages = off.languages != contributed.switched_off.languages;
    contributed.switched_off = off;
    Applied {
        languages: language_change,
        builtin_languages,
        theme_fallback,
    }
}

/// What putting the contributions to the registries changed.
struct Applied {
    /// Whether the languages may have changed.
    languages: bool,
    /// Whether the languages that come with Vireo and are switched off are other than before.
    builtin_languages: bool,
    /// The theme that went and the one that took its place, if one went.
    theme_fallback: Option<ThemeFallback>,
}

/// Shows the default theme for the appearance of the system when the theme showing is no longer
/// in the list, and remembers it as the choice, so that the next start shows it too. Returns what
/// was done.
fn keep_a_theme(cx: &mut App) -> Option<ThemeFallback> {
    let appearance = match cx.window_appearance() {
        gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight => {
            vireo_theme::Appearance::Light
        }
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => {
            vireo_theme::Appearance::Dark
        }
    };
    let (from, to) = vireo_ui::replace_missing_theme(appearance, cx)?;
    if let Some(dir) = vireo_platform::config_dir()
        && let Err(error) = vireo_ui::save_theme(&dir, &to)
    {
        tracing::debug!("cannot save the theme choice: {error}");
    }
    Some(ThemeFallback { from, to })
}

/// What changed besides the list of extensions, for the windows to follow.
#[derive(Debug, Clone, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts of one change"
)]
pub(crate) struct Changes {
    /// The extensions whose scripts started over, whose marks and status items are stale.
    pub restarted: Vec<String>,
    /// The language servers extensions contribute.
    pub servers: bool,
    /// The settings extensions declare.
    pub settings: bool,
    /// The languages extensions contribute.
    pub languages: bool,
    /// The languages that come with Vireo were switched on or off, so the documents of those
    /// languages have, or no longer have, a language server.
    pub builtin_languages: bool,
    /// The debuggers extensions declare, which launch files are checked by.
    pub debuggers: bool,
    /// Every script started over, as when the folders are read again.
    pub fresh: bool,
    /// The color theme that went because the extension that holds it was switched off, and the
    /// one that shows now.
    pub theme_fallback: Option<ThemeFallback>,
}

/// Tells every window that the extensions changed. Windows cannot be updated while one of them
/// runs the frame that called this.
fn announce(changes: Changes, cx: &mut App) {
    cx.defer(move |cx| {
        for target in crate::windows::all(cx) {
            let changes = changes.clone();
            target.update(cx, move |workspace, window, cx| {
                workspace.extensions_changed(&changes, window, cx);
            });
        }
    });
}

/// The extensions as the interface lists them, the ones under development first.
pub(crate) fn items(cx: &App) -> Vec<Item> {
    let Some(state) = cx.try_global::<Extensions>() else {
        return Vec::new();
    };
    state
        .entries
        .iter()
        .map(|entry| {
            let id = entry.id();
            Item {
                key: key_of(entry),
                state: entry.state(
                    state.host.is_active(&id),
                    state.failures.get(&id).map(String::as_str),
                ),
                name: entry.name(),
                version: entry.version().map(str::to_owned),
                description: entry.description().map(str::to_owned),
                origin: entry.origin,
                enabled: entry.enabled,
                locked: false,
                note: None,
                dir: entry.dir.clone(),
                loaded: entry.extension().is_some(),
                search: entry.search_text(),
                id,
            }
        })
        .collect()
}

/// The extensions that come with Vireo, as the interface lists them: the languages first, then
/// the themes. Empty until the extensions are loaded, which is when the choices of the user about
/// them are known.
pub(crate) fn builtin_items(cx: &App) -> Vec<Item> {
    let Some(state) = cx.try_global::<Extensions>() else {
        return Vec::new();
    };
    let overrides = builtin::overrides(&state.list);
    vireo_extensions::BUILTIN_EXTENSIONS
        .iter()
        .map(|extension| builtin::item(extension, extension.is_on(&state.preferences), &overrides))
        .collect()
}

/// Every extension the interface lists: the ones that come with Vireo and the ones that are
/// installed or under development.
pub(crate) fn all_items(cx: &App) -> Vec<Item> {
    let mut items = items(cx);
    items.extend(builtin_items(cx));
    items
}

/// What an extension is named by in events and on its page.
fn key_of(entry: &Entry) -> String {
    entry.dir.display().to_string()
}

fn state_mut(cx: &mut App) -> Option<&mut Extensions> {
    cx.has_global::<Extensions>()
        .then(|| cx.global_mut::<Extensions>())
}

fn entry_mut<'a>(state: &'a mut Extensions, key: &str) -> Option<&'a mut Entry> {
    state.entries.iter_mut().find(|entry| key_of(entry) == key)
}

/// What the extension's page shows.
pub(crate) fn page_data(key: &str, cx: &App) -> Option<crate::extension_page::PageData> {
    if let Some(extension) = builtin::extension_of(key) {
        return builtin_page_data(extension, cx);
    }
    let item = items(cx).into_iter().find(|item| item.key == key)?;
    let state = cx.try_global::<Extensions>()?;
    let entry = state.entries.iter().find(|entry| key_of(entry) == key)?;
    let manifest = entry.extension().map(|extension| &extension.manifest);
    Some(crate::extension_page::PageData {
        dir: item.dir.clone(),
        authors: manifest.map(|m| m.authors.clone()).unwrap_or_default(),
        activation: manifest
            .map(|m| m.activation.iter().map(ToString::to_string).collect())
            .unwrap_or_default(),
        groups: manifest
            .map(details::contributions)
            .unwrap_or_default()
            .into_iter()
            .chain(details::language_features(
                &state.host.provided_by(&item.id),
            ))
            .collect(),
        permissions: manifest.map(details::permissions).unwrap_or_default(),
        cost: state.host.profile(&item.id),
        gallery: item
            .version
            .as_deref()
            .filter(|_| item.origin == Origin::Installed)
            .and_then(|version| gallery::installed_page(&item.id, version, cx)),
        about: None,
        item,
    })
}

/// What the page of an extension that comes with Vireo shows.
fn builtin_page_data(
    extension: &'static vireo_extensions::BuiltinExtension,
    cx: &App,
) -> Option<crate::extension_page::PageData> {
    let state = cx.try_global::<Extensions>()?;
    let overrides = builtin::overrides(&state.list);
    let enabled = extension.is_on(&state.preferences);
    Some(crate::extension_page::PageData {
        item: builtin::item(extension, enabled, &overrides),
        dir: PathBuf::new(),
        authors: vec!["Vireo".to_owned()],
        activation: Vec::new(),
        groups: builtin::groups(extension, enabled, &overrides),
        permissions: Vec::new(),
        cost: None,
        gallery: None,
        about: Some(builtin::readme(extension)),
    })
}

/// What the page of the extension named by `key` shows: an installed extension by its folder, or
/// one a registry lists by its id behind [`gallery::PAGE_PREFIX`].
pub(crate) fn any_page_data(key: &str, cx: &App) -> Option<crate::extension_page::PageData> {
    match key.strip_prefix(gallery::PAGE_PREFIX) {
        Some(id) => gallery::page_data(id, cx),
        None => page_data(key, cx),
    }
}

/// The installed extension with this id.
pub(crate) fn installed_extension(id: &str, cx: &App) -> Option<Extension> {
    cx.try_global::<Extensions>()?
        .entries
        .iter()
        .filter(|entry| entry.origin == Origin::Installed)
        .find(|entry| entry.id() == id)
        .and_then(|entry| entry.extension().cloned())
}

/// Whether the extension with this id updates itself when a registry has a newer version.
pub(crate) fn auto_update_enabled(id: &str, cx: &App) -> bool {
    cx.try_global::<Extensions>()
        .is_some_and(|state| state.preferences.is_auto_update(id))
}

/// Has the extension with this id update itself, or not.
pub(crate) fn set_auto_update(id: &str, on: bool, cx: &mut App) {
    let Some(state) = state_mut(cx) else {
        return;
    };
    if state.preferences.set_auto_update(id, on) {
        save_preferences(state.preferences.clone(), cx);
    }
}

/// Switches an extension on or off and applies it at once.
pub(crate) fn set_enabled(key: &str, enabled: bool, cx: &mut App) {
    let Some(state) = state_mut(cx) else {
        return;
    };
    if let Some(extension) = builtin::extension_of(key) {
        // What cannot be switched off is not, whatever asks.
        if !extension.always_on && state.preferences.set_enabled(extension.id, enabled) {
            save_preferences(state.preferences.clone(), cx);
            apply(false, cx);
        }
        return;
    }
    let Some(entry) = entry_mut(state, key) else {
        return;
    };
    let id = entry.id();
    entry.enabled = enabled;
    state.preferences.set_enabled(&id, enabled);
    state.failures.remove(&id);
    state.slow.remove(&id);
    save_preferences(state.preferences.clone(), cx);
    if !enabled {
        cx.global::<Extensions>().host.deactivate(&id);
    }
    apply(false, cx);
    // What the extension showed, such as hints and diagnostics, goes when it is switched off.
    if !enabled {
        announce(
            Changes {
                restarted: vec![id],
                ..Changes::default()
            },
            cx,
        );
    }
}

/// Reads one extension's folder again and starts it over.
pub(crate) fn reload_extension(key: &str, cx: &mut App) -> Task<()> {
    let key = key.to_owned();
    let Some(dir) = cx
        .try_global::<Extensions>()
        .and_then(|state| state.entries.iter().find(|entry| key_of(entry) == key))
        .map(|entry| entry.dir.clone())
    else {
        return Task::ready(());
    };
    cx.spawn(async move |cx| {
        let loaded = cx
            .background_spawn({
                let dir = dir.clone();
                async move { Extension::load(&dir) }
            })
            .await;
        cx.update(|cx| {
            let Some(state) = state_mut(cx) else {
                return;
            };
            let Some(entry) = entry_mut(state, &key) else {
                return;
            };
            let old_id = entry.id();
            let develop = entry.origin == Origin::Develop;
            entry.loaded = loaded.map_err(|error| catalog::readable(&error, &dir));
            state.failures.remove(&old_id);
            state.slow.remove(&old_id);
            state.problems.remove(&key);
            state.host.deactivate(&old_id);
            apply(true, cx);
            announce(
                Changes {
                    restarted: vec![old_id],
                    ..Changes::default()
                },
                cx,
            );
            if develop {
                check_develop_folders(cx);
            }
        });
    })
}

/// Puts an extension in the list, in place of the one with the same id.
pub(crate) fn add(extension: Extension, origin: Origin, cx: &mut App) {
    let Some(state) = state_mut(cx) else {
        return;
    };
    let id = extension.manifest.id.clone();
    state.entries.retain(|entry| entry.id() != id);
    state.host.deactivate(&id);
    state.failures.remove(&id);
    state.entries.push(Entry {
        enabled: state.preferences.is_enabled(&id),
        dir: extension.dir.clone(),
        loaded: Ok(extension),
        origin,
    });
    state
        .entries
        .sort_by_key(|entry| (entry.origin as u8, entry.name().to_lowercase()));
    apply(true, cx);
}

/// Takes an extension out of the list and stops it.
pub(crate) fn remove(key: &str, cx: &mut App) {
    let Some(state) = state_mut(cx) else {
        return;
    };
    if let Some(at) = state.entries.iter().position(|entry| key_of(entry) == key) {
        let entry = state.entries.remove(at);
        state.host.deactivate(&entry.id());
        state.failures.remove(&entry.id());
        apply(false, cx);
        announce(
            Changes {
                restarted: vec![entry.id()],
                ..Changes::default()
            },
            cx,
        );
        return;
    }
    apply(false, cx);
}

/// Deletes what the extension `id` stored with `vireo.storage`, which goes with it when it is
/// uninstalled.
pub(crate) fn forget_data(id: &str, cx: &App) {
    if let Some(state) = cx.try_global::<Extensions>() {
        state.host.forget_storage(id);
    }
}

/// Starts or stops developing a folder; whether the list of folders changed.
pub(crate) fn set_develop_folder(folder: &Path, develop: bool, cx: &mut App) -> bool {
    let Some(state) = state_mut(cx) else {
        return false;
    };
    let changed = if develop {
        state.preferences.add_develop_folder(folder.to_owned())
    } else {
        state.preferences.remove_develop_folder(folder)
    };
    if changed {
        save_preferences(state.preferences.clone(), cx);
    }
    changed
}

/// Writes the preferences away from the interface thread.
fn save_preferences(preferences: Preferences, cx: &mut App) {
    let Some(path) = preferences_path() else {
        return;
    };
    cx.background_spawn(async move {
        if let Err(error) = preferences.save(&path) {
            tracing::warn!("{}: {error}", path.display());
        }
    })
    .detach();
}

/// Notes that an extension's script failed, which its row and page show. A failure of an
/// extension under development is also a problem at its line.
pub(crate) fn record_failure(id: &str, message: &str, cx: &mut App) {
    if let Some(state) = state_mut(cx) {
        state.failures.insert(id.to_owned(), tidy(message, id));
        let develop = state
            .entries
            .iter()
            .find(|entry| entry.id() == id && entry.origin == Origin::Develop)
            .map(|entry| (key_of(entry), entry.dir.clone()));
        if let Some((key, dir)) = develop {
            let site = script_site(message, id);
            let problem = Problem {
                file: dir.join(
                    site.as_ref()
                        .map_or_else(PathBuf::new, |site| site.file.clone()),
                ),
                line: site.map(|site| site.line),
                error: true,
                message: tidy(message, id),
            };
            let problems = state.problems.entry(key).or_default();
            if !problems.contains(&problem) {
                problems.push(problem);
            }
        }
    }
    announce(Changes::default(), cx);
}

/// The file and line an error of an extension under development points at.
pub(crate) fn develop_site(id: &str, message: &str, cx: &App) -> Option<(PathBuf, usize)> {
    let state = cx.try_global::<Extensions>()?;
    let entry = state
        .entries
        .iter()
        .find(|entry| entry.id() == id && entry.origin == Origin::Develop)?;
    let site = script_site(message, id)?;
    Some((entry.dir.join(site.file), site.line))
}

/// Whether the extension `id` is one the person is developing, loaded from a folder they chose
/// rather than installed.
pub(crate) fn is_developing(id: &str, cx: &App) -> bool {
    cx.try_global::<Extensions>().is_some_and(|extensions| {
        extensions
            .entries
            .iter()
            .any(|entry| entry.id() == id && entry.origin == Origin::Develop)
    })
}

/// A script error as people read it: without the id that scripts are named under.
pub(crate) fn tidy(message: &str, id: &str) -> String {
    message.replace(&format!("{id}/"), "")
}

/// What is wrong in the folders under development, by file.
pub(crate) fn problems(cx: &App) -> Vec<(PathBuf, Vec<Problem>)> {
    let Some(state) = cx.try_global::<Extensions>() else {
        return Vec::new();
    };
    let mut files: Vec<(PathBuf, Vec<Problem>)> = Vec::new();
    for problem in state.problems.values().flatten() {
        match files.iter_mut().find(|(file, _)| *file == problem.file) {
            Some((_, list)) => list.push(problem.clone()),
            None => files.push((problem.file.clone(), vec![problem.clone()])),
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

/// Checks the folders under development off the interface thread and keeps what they find as
/// problems, replacing what was found before.
fn check_develop_folders(cx: &mut App) {
    let folders: Vec<(String, PathBuf)> = cx
        .try_global::<Extensions>()
        .map(|state| {
            state
                .entries
                .iter()
                .filter(|entry| entry.origin == Origin::Develop)
                .map(|entry| (key_of(entry), entry.dir.clone()))
                .collect()
        })
        .unwrap_or_default();
    for (key, dir) in folders {
        check_folder(key, dir, cx);
    }
}

/// Checks the extension folder `dir` off the interface thread, as `vireo ext check` does, and
/// keeps what it finds under `key` as problems, replacing what was found before.
fn check_folder(key: String, dir: PathBuf, cx: &mut App) {
    cx.spawn(async move |cx| {
        let report = cx
            .background_spawn({
                let dir = dir.clone();
                async move { check(&dir) }
            })
            .await;
        let found: Vec<Problem> = report
            .findings
            .into_iter()
            .map(|finding| Problem {
                file: dir.join(&finding.file),
                line: finding.line,
                error: finding.severity == Severity::Error,
                message: finding.message,
            })
            .collect();
        cx.update(|cx| {
            if let Some(state) = state_mut(cx) {
                state.problems.insert(key, found);
            }
            announce(Changes::default(), cx);
        });
    })
    .detach();
}

/// The folder of the extension that the file `path` belongs to: the closest folder above it
/// with an `extension.toml`, for the files of an extension a person edits.
pub(crate) fn extension_folder_of(path: &Path) -> Option<PathBuf> {
    let edited = path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("toml") || extension.eq_ignore_ascii_case("luau")
    });
    if !edited {
        return None;
    }
    path.ancestors()
        .skip(1)
        .take(MAX_EXTENSION_DEPTH)
        .find(|folder| folder.join(vireo_extensions::MANIFEST_FILE).is_file())
        .map(Path::to_path_buf)
}

/// How far above a file its extension's folder is looked for.
const MAX_EXTENSION_DEPTH: usize = 6;

/// Checks the extension a file that was opened or saved belongs to, whether or not it is one
/// under development, so that its mistakes show in its files. Does nothing for other files.
pub(crate) fn check_extension_of(path: &Path, cx: &mut App) {
    let Some(dir) = extension_folder_of(path) else {
        return;
    };
    let key = dir.display().to_string();
    // The folders under development are checked as they reload.
    let developing = cx.try_global::<Extensions>().is_some_and(|state| {
        state
            .entries
            .iter()
            .any(|entry| entry.origin == Origin::Develop && key_of(entry) == key)
    });
    if !developing {
        check_folder(key, dir, cx);
    }
}

/// Loads the folder in place, and reloads it whenever one of its files is saved.
pub(crate) fn begin_develop(folder: PathBuf, cx: &mut App) -> Task<()> {
    cx.spawn(async move |cx| {
        let loaded = cx
            .background_spawn({
                let folder = folder.clone();
                async move { Extension::load(&folder) }
            })
            .await;
        cx.update(|cx| {
            if !set_develop_folder(&folder, true, cx) {
                // Already developed: what is on disk is read again.
                reload_extension(&folder.display().to_string(), cx).detach();
                return;
            }
            let Some(state) = state_mut(cx) else {
                return;
            };
            let entry = match loaded {
                Ok(extension) => {
                    let id = extension.manifest.id.clone();
                    // The version being worked on is the one that runs.
                    state.entries.retain(|entry| entry.id() != id);
                    state.host.deactivate(&id);
                    Entry {
                        enabled: state.preferences.is_enabled(&id),
                        dir: folder.clone(),
                        loaded: Ok(extension),
                        origin: Origin::Develop,
                    }
                }
                Err(error) => Entry {
                    loaded: Err(catalog::readable(&error, &folder)),
                    dir: folder.clone(),
                    origin: Origin::Develop,
                    enabled: true,
                },
            };
            state.entries.push(entry);
            state
                .entries
                .sort_by_key(|entry| (entry.origin as u8, entry.name().to_lowercase()));
            apply(true, cx);
            check_develop_folders(cx);
            develop::watch(cx);
        });
    })
}

/// Stops developing the folder, which stays where it is. An installed extension it replaced
/// comes back.
pub(crate) fn end_develop(key: &str, cx: &mut App) -> Task<()> {
    let Some(dir) = cx
        .try_global::<Extensions>()
        .and_then(|state| state.entries.iter().find(|entry| key_of(entry) == key))
        .map(|entry| entry.dir.clone())
    else {
        return Task::ready(());
    };
    if let Some(state) = state_mut(cx) {
        state.problems.remove(key);
    }
    set_develop_folder(&dir, false, cx);
    reload(cx)
}

/// The keys of the folders under development that lie inside `root`.
pub(crate) fn developed_inside(root: &Path, cx: &App) -> Vec<String> {
    cx.try_global::<Extensions>()
        .map(|state| develop_keys_inside(&state.entries, root))
        .unwrap_or_default()
}

fn develop_keys_inside(entries: &[Entry], root: &Path) -> Vec<String> {
    entries
        .iter()
        .filter(|entry| entry.origin == Origin::Develop && entry.dir.starts_with(root))
        .map(key_of)
        .collect()
}

/// Reloads the extension loaded from `folder`, as when one of its files is saved.
fn reload_by_folder(folder: &Path, cx: &mut App) -> Task<()> {
    reload_extension(&folder.display().to_string(), cx)
}

/// Carries out what the scripts ask, as it comes. Whatever arrived together is dealt with
/// together: a script that draws a view again while the window is busy costs it one update of
/// that view, the latest.
fn forward_requests(mut requests: mpsc::UnboundedReceiver<Request>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Some(first) = requests.next().await {
            let mut batch = vec![first];
            while let Ok(next) = requests.try_recv() {
                batch.push(next);
            }
            let batch = coalesce(batch);
            cx.update(|cx| {
                for request in batch {
                    carry_out(request, cx);
                }
            });
        }
    })
    .detach();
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
        let title = extension
            .manifest
            .commands
            .iter()
            .find(|command| command.id == menu.command)
            .map(|command| command.title.clone())
            .or_else(|| builtin_command(&menu.command).map(|builtin| builtin.title.to_owned()))?;
        Some(MenuSpec {
            place: menu.place,
            command: menu.command.clone(),
            title,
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

/// What a script, or a link in the text of one of its views, may run.
pub(crate) enum Runnable {
    /// A command, page or view of an extension, by its id.
    Extension(String),
    /// A command of Vireo's.
    Builtin(&'static BuiltinCommand),
}

/// What `name` runs when the script of the extension `extension` names it
/// (`vireo.commands.run`), or, when `own_only` is set, a link in the text of one of its views
/// (`command:<id>`). A script may run any extension's command, which is how extensions work
/// together, and a link only the extension's own, since the text of a link can come from anyone.
/// Both may run the commands of Vireo that extensions are given, by id or by title, but one that
/// runs programs or writes files only when the extension asked for what that takes; nothing else
/// of the palette, such as trusting a folder, is theirs to run.
pub(crate) fn runnable(
    extension: &str,
    name: &str,
    own_only: bool,
    cx: &App,
) -> Result<Runnable, String> {
    let (list, palette) = cx
        .try_global::<Extensions>()
        .map_or((&[][..], &[][..]), |state| {
            (state.list.as_slice(), state.commands.as_slice())
        });
    runnable_among(list, palette, (extension, name), own_only)
}

/// [`runnable`] over the extensions that are switched on and the commands they put in the
/// palette, as `(title, id)`.
fn runnable_among(
    list: &[Extension],
    palette: &[(String, String)],
    (extension, name): (&str, &str),
    own_only: bool,
) -> Result<Runnable, String> {
    let requester = list.iter().find(|loaded| loaded.manifest.id == extension);
    let declared = if own_only {
        requester.is_some_and(|loaded| {
            let manifest = &loaded.manifest;
            manifest.commands.iter().any(|command| command.id == name)
                || manifest.pages.iter().any(|page| page.id == name)
                || manifest.views.iter().any(|view| view.id == name)
        })
    } else {
        palette.iter().any(|(_, id)| id == name)
    };
    if declared {
        return Ok(Runnable::Extension(name.to_owned()));
    }
    let Some(builtin) = BUILTIN_COMMANDS
        .iter()
        .find(|command| command.id == name || command.title == name)
    else {
        return Err(format!(
            "There is no command called \u{201c}{name}\u{201d}."
        ));
    };
    match builtin.permission() {
        Some(permission)
            if !requester.is_some_and(|loaded| loaded.manifest.has_permission(permission)) =>
        {
            Err(format!(
                "\u{201c}{}\u{201d} needs the `{}` permission, which {} did not ask for.",
                builtin.title,
                permission.name(),
                requester.map_or(extension, |loaded| loaded.manifest.name.as_str()),
            ))
        }
        _ => Ok(Runnable::Builtin(builtin)),
    }
}

/// Runs `command` for a lens or a row that `extension` drew. The arguments are the extension's
/// own, so the command has to be one of its own: another extension would take them for what its
/// own lenses sent.
pub(crate) fn run_own_command(
    extension: &str,
    command: &str,
    args: Option<Value>,
    context: CommandContext,
    cx: &App,
) -> Result<(), String> {
    match runnable(extension, command, true, cx)? {
        Runnable::Extension(id) => run_command_with(&id, args, context, cx),
        Runnable::Builtin(_) => Err(format!(
            "“{command}” is not a command of {}.",
            extension_name_of(extension, cx)
        )),
    }
}

/// The tasks the extensions that are switched on declare, for the project at `root`.
pub(crate) fn tasks_for(root: Option<&(String, PathBuf)>, cx: &App) -> Vec<crate::tasks::Task> {
    let (Some((_, root)), Some(state)) = (root, cx.try_global::<Extensions>()) else {
        return Vec::new();
    };
    state
        .list
        .iter()
        .flat_map(|extension| {
            extension
                .manifest
                .tasks
                .iter()
                .map(|task| crate::tasks::extension::task_of(&extension.manifest.name, task, root))
        })
        .collect()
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

/// The views the extensions declare, in the order of their manifests.
fn view_decls(list: &[Extension]) -> Vec<ViewDecl> {
    list.iter()
        .flat_map(|extension| {
            extension.manifest.views.iter().map(|view| ViewDecl {
                extension: extension.manifest.id.clone(),
                id: ViewId::new(&view.id),
                title: view.title.clone(),
                location: view.location,
                icon: view.icon.clone(),
                tools: view
                    .tools
                    .iter()
                    .map(|tool| ViewTool {
                        icon: tool.icon.clone(),
                        tooltip: tool.tooltip.clone(),
                        disabled: false,
                        action: ToolAction::Command(tool.command.clone()),
                    })
                    .collect(),
            })
        })
        .collect()
}

/// The pages the extensions declare, in the order of their manifests.
fn page_decls(list: &[Extension]) -> Vec<PageDecl> {
    list.iter()
        .flat_map(|extension| {
            extension.manifest.pages.iter().map(|page| PageDecl {
                extension: extension.manifest.id.clone(),
                id: page.id.clone(),
                title: page.title.clone(),
                icon: page.icon.clone(),
                webview: page.webview.clone(),
            })
        })
        .collect()
}

/// The editors the extensions declare, in the order of their manifests.
fn editor_decls(list: &[Extension]) -> Vec<EditorDecl> {
    list.iter()
        .flat_map(|extension| {
            extension.manifest.editors.iter().map(|editor| EditorDecl {
                extension: extension.manifest.id.clone(),
                title: editor.title.clone(),
                page: editor.page.clone(),
                default: editor.default,
                contribution: editor.clone(),
            })
        })
        .collect()
}

/// The extension that a page or a view `id` belongs to: the one that is switched on and whose
/// id, followed by a dot, is the longest that `id` starts with.
pub(crate) fn owner_of_id<'a>(id: &str, cx: &'a App) -> Option<&'a str> {
    let extensions = cx.try_global::<Extensions>()?;
    vireo_extensions::owner_of_id(
        extensions
            .list
            .iter()
            .map(|extension| extension.manifest.id.as_str()),
        id,
    )
}

/// The page `id`, if an extension that is switched on declares it.
pub(crate) fn page_decl<'a>(id: &str, cx: &'a App) -> Option<&'a PageDecl> {
    cx.try_global::<Extensions>()?
        .pages
        .iter()
        .find(|page| page.id == id)
}

/// The editors that open a file called `file_name`, the ones that open it by default first.
pub(crate) fn editors_for<'a>(file_name: &str, cx: &'a App) -> Vec<&'a EditorDecl> {
    let mut found: Vec<&EditorDecl> = cx
        .try_global::<Extensions>()
        .into_iter()
        .flat_map(|extensions| &extensions.editors)
        .filter(|editor| editor.opens(file_name))
        .collect();
    found.sort_by_key(|editor| !editor.default);
    found
}

/// The views the extensions contribute to `location`, in the order of their manifests.
fn views_in(location: ViewLocation, cx: &App) -> Vec<ViewId> {
    cx.try_global::<Extensions>()
        .into_iter()
        .flat_map(|extensions| &extensions.views)
        .filter(|view| view.location == location)
        .map(|view| view.id)
        .collect()
}

/// The views the extensions contribute to the sidebar, in the order of their manifests.
pub(crate) fn sidebar_views(cx: &App) -> Vec<ViewId> {
    views_in(ViewLocation::Sidebar, cx)
}

/// The views the extensions contribute to the bottom panel, in the order of their manifests.
pub(crate) fn panel_views(cx: &App) -> Vec<ViewId> {
    views_in(ViewLocation::Panel, cx)
}

/// The view `id`, if an extension contributes it.
pub(crate) fn view_decl(id: ViewId, cx: &App) -> Option<&ViewDecl> {
    cx.try_global::<Extensions>()?
        .views
        .iter()
        .find(|view| view.id == id)
}

/// The view that has the id `id`, spelled as in a manifest, and where it is shown.
pub(crate) fn view_named(id: &str, cx: &App) -> Option<(ViewId, ViewLocation)> {
    cx.try_global::<Extensions>()?
        .views
        .iter()
        .find(|view| view.id.as_str() == id)
        .map(|view| (view.id, view.location))
}

/// Whether the extension `id`, which is switched on, asked for `permission`.
pub(crate) fn permits(id: &str, permission: vireo_extensions::Permission, cx: &App) -> bool {
    cx.try_global::<Extensions>().is_some_and(|extensions| {
        extensions.list.iter().any(|extension| {
            extension.manifest.id == id && extension.manifest.has_permission(permission)
        })
    })
}

/// The folder of the extension `id`, if it is switched on.
pub(crate) fn extension_dir(id: &str, cx: &App) -> Option<PathBuf> {
    cx.try_global::<Extensions>()?
        .list
        .iter()
        .find(|extension| extension.manifest.id == id)
        .map(|extension| extension.dir.clone())
}

/// The count on the icon of the view `id`, if it has one.
pub(crate) fn view_badge(id: ViewId, cx: &App) -> Option<u32> {
    cx.try_global::<Extensions>()?.badges.get(&id).copied()
}

/// The buttons in the header of the view `id`: those its script set, or those it declares.
pub(crate) fn view_tools(id: ViewId, cx: &App) -> Vec<ViewTool> {
    let Some(extensions) = cx.try_global::<Extensions>() else {
        return Vec::new();
    };
    extensions
        .tools
        .get(&id)
        .cloned()
        .unwrap_or_else(|| view_decl(id, cx).map_or_else(Vec::new, |view| view.tools.clone()))
}

/// The title of the view `id`.
pub(crate) fn view_title(id: ViewId, cx: &App) -> SharedString {
    view_decl(id, cx).map_or_else(SharedString::default, |view| view.title.clone().into())
}

/// Sends an event to a view's extension, starting the extension if the event is the first
/// time the view is shown. The extension's thread does the work, and so does a thread of the
/// window for the little that is left to the host, so that starting an extension never holds
/// the window up. Returns the number the extension's answer to it will carry.
pub(crate) fn send_view_event(
    id: ViewId,
    extension: Option<String>,
    event: ViewEvent,
    cx: &mut App,
) -> u64 {
    let seq = VIEW_EVENTS.fetch_add(1, Ordering::Relaxed) + 1;
    let Some(extensions) = cx.try_global::<Extensions>() else {
        return seq;
    };
    let host = Arc::clone(&extensions.host);
    let extension = extension.or_else(|| view_decl(id, cx).map(|view| view.extension.clone()));
    cx.spawn(async move |cx| {
        let sent = cx
            .background_executor()
            .spawn(async move { host.view_event(id.as_str(), event, seq) })
            .await;
        if let (Err(error), Some(extension)) = (sent, extension) {
            let failed = Request::ViewUpdate(ViewUpdate {
                extension,
                view: id.as_str().to_owned(),
                handled: seq,
                state: ViewState::Failed(error.to_string()),
            });
            cx.update(|cx| carry_out(failed, cx));
        }
    })
    .detach();
    seq
}

/// The requests of `batch` without the updates of a view that a later update of it replaces.
fn coalesce(batch: Vec<Request>) -> Vec<Request> {
    let mut seen = HashSet::new();
    let mut kept: Vec<Request> = batch
        .into_iter()
        .rev()
        .filter(|request| match request {
            Request::ViewUpdate(update) => {
                seen.insert((update.extension.clone(), update.view.clone()))
            }
            Request::ProvidersChanged { extension } => {
                seen.insert((extension.clone(), String::new()))
            }
            _ => true,
        })
        .collect();
    kept.reverse();
    kept
}

/// Tells extensions what the active editor, the open folders and the file the workspace is
/// saved in are. Call before the event that reports a change, so handlers read the new state.
pub(crate) fn publish(
    editor: Option<EditorSnapshot>,
    folders: Vec<Folder>,
    workspace_file: Option<PathBuf>,
    cx: &App,
) {
    if let Some(extensions) = cx.try_global::<Extensions>() {
        extensions.host.set_editor(editor);
        extensions.host.set_folders(folders);
        extensions.host.set_workspace_file(workspace_file);
    }
}

/// Gives an extension the values people set for its settings.
pub(crate) fn set_settings(extension: &str, values: serde_json::Map<String, Value>, cx: &App) {
    if let Some(extensions) = cx.try_global::<Extensions>() {
        extensions.host.set_settings(extension, values);
    }
}

/// Tells extensions what the page `key` edits: the file, as the interface has it.
pub(crate) fn set_document(
    key: &str,
    document: Option<vireo_extensions::DocumentSnapshot>,
    cx: &App,
) {
    if let Some(extensions) = cx.try_global::<Extensions>() {
        extensions.host.set_document(key, document);
    }
}

/// Tells the page `key` that its document changed under it.
pub(crate) fn document_changed(key: &str, cx: &App) {
    if let Some(extensions) = cx.try_global::<Extensions>() {
        let _ = extensions.host.document_changed(key);
    }
}

/// Tells the extension of the page `key` that its tab was closed.
pub(crate) fn page_closed(key: &str, cx: &App) {
    if let Some(extensions) = cx.try_global::<Extensions>() {
        let _ = extensions.host.page_closed(key);
    }
}

/// Hands what a web page posted to its extension.
pub(crate) fn web_message(key: &str, message: Value, cx: &App) {
    if let Some(extensions) = cx.try_global::<Extensions>()
        && let Err(error) = extensions.host.webview_message(key, message)
    {
        tracing::warn!("a message of the web page `{key}` was not delivered: {error}");
    }
}

/// The language providers of `kind` for a document in `language` at `path`. Reading them runs
/// no script, so it is cheap to ask on every request.
pub(crate) fn language_providers(
    kind: ProviderKind,
    language: Option<&str>,
    path: Option<&str>,
    cx: &App,
) -> Vec<ProviderInfo> {
    cx.try_global::<Extensions>()
        .map_or_else(Vec::new, |extensions| {
            extensions.host.providers(kind, language, path)
        })
}

/// Whether any extension provides `kind` for some document.
pub(crate) fn has_providers(kind: ProviderKind, cx: &App) -> bool {
    cx.try_global::<Extensions>()
        .is_some_and(|extensions| extensions.host.has_providers(kind))
}

/// Asks a provider; `None` when extensions are not loaded.
pub(crate) fn ask_provider(
    provider: &ProviderInfo,
    request: ProviderRequest,
    cx: &App,
) -> Option<Provision> {
    let extensions = cx.try_global::<Extensions>()?;
    Some(extensions.host.provide(provider, request))
}

/// What the providers of an extension said was wrong with them, shown with its other failures
/// but not as a notice: a provider is asked all the time, and would flood the screen.
pub(crate) fn provider_failed(id: &str, message: &str, cx: &mut App) {
    let message = tidy(message, id);
    let known = cx
        .try_global::<Extensions>()
        .is_some_and(|extensions| extensions.failures.get(id) == Some(&message));
    if !known {
        tracing::warn!(extension = id, "{message}");
        record_failure(id, &message, cx);
    }
}

/// The snippets extensions ship for `language`, with the name of the extension that ships each.
pub(crate) fn extension_snippets(language: Option<&str>, cx: &App) -> Vec<(String, Snippet)> {
    let (Some(language), Some(extensions)) = (language, cx.try_global::<Extensions>()) else {
        return Vec::new();
    };
    extensions
        .list
        .iter()
        .flat_map(|extension| {
            extension
                .snippets
                .iter()
                .filter(|set| set.language.eq_ignore_ascii_case(language))
                .flat_map(|set| set.snippets.iter())
                .map(|snippet| (extension.manifest.name.clone(), snippet.clone()))
        })
        .collect()
}

/// Runs a command of an extension with `args`, which it reads as `ctx.args`.
pub(crate) fn run_command_with(
    id: &str,
    args: Option<Value>,
    mut context: CommandContext,
    cx: &App,
) -> Result<(), String> {
    context.args = args;
    run_command(id, context, cx)
}

/// Whether the extension `id` asked for `permission`.
pub(crate) fn has_permission(id: &str, permission: vireo_extensions::Permission, cx: &App) -> bool {
    cx.try_global::<Extensions>().is_some_and(|extensions| {
        extensions.list.iter().any(|extension| {
            extension.manifest.id == id && extension.manifest.has_permission(permission)
        })
    })
}

/// The name of the extension `id` as people read it; its id when it is not loaded.
pub(crate) fn extension_name_of(id: &str, cx: &App) -> String {
    cx.try_global::<Extensions>()
        .and_then(|extensions| {
            extensions
                .list
                .iter()
                .find(|extension| extension.manifest.id == id)
                .map(|extension| extension.manifest.name.clone())
        })
        .unwrap_or_else(|| id.to_owned())
}

/// Gives the script the answer to a question it asked.
pub(crate) fn answer(token: &Token, answer: Result<Value, String>, cx: &App) {
    if let Some(extensions) = cx.try_global::<Extensions>() {
        extensions.host.answer(token, answer);
    }
}

/// An extension and what it does while it runs, as the monitor lists it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MonitorRow {
    pub key: String,
    pub id: String,
    pub name: String,
    pub state: State,
    pub enabled: bool,
    /// Whether the manifest could be read, so the extension can be switched and restarted.
    pub loaded: bool,
    pub activity: Option<Activity>,
    /// Whether it was reported for taking long since it started.
    pub slow: bool,
}

/// Every extension with what it does, for the monitor. Cheap: it reads counters the scripts'
/// threads keep, and runs nothing.
pub(crate) fn monitor_rows(cx: &App) -> Vec<MonitorRow> {
    let Some(state) = cx.try_global::<Extensions>() else {
        return Vec::new();
    };
    let mut activities: HashMap<String, Activity> = state.host.activities().into_iter().collect();
    items(cx)
        .into_iter()
        .map(|item| MonitorRow {
            activity: activities.remove(&item.id),
            slow: state.slow.contains_key(&item.id),
            loaded: item.is_loaded(),
            key: item.key,
            name: item.name,
            state: item.state,
            enabled: item.enabled,
            id: item.id,
        })
        .collect()
}

/// A debug adapter an extension declares, and the extension it comes from.
#[derive(Debug, Clone)]
pub(crate) struct DebuggerSpec {
    /// The id of the extension.
    pub extension: String,
    /// The name of the extension, for what is said to people.
    pub name: String,
    /// The folder of the extension, which the adapter's program may be in.
    pub dir: PathBuf,
    pub debugger: DebuggerContribution,
}

/// The debuggers of the extensions that are switched on, in the order they are listed.
pub(crate) fn debuggers(cx: &App) -> Vec<DebuggerSpec> {
    let Some(state) = cx.try_global::<Extensions>() else {
        return Vec::new();
    };
    state
        .list
        .iter()
        .flat_map(|extension| {
            extension
                .manifest
                .debuggers
                .iter()
                .map(|debugger| DebuggerSpec {
                    extension: extension.manifest.id.clone(),
                    name: extension.manifest.name.clone(),
                    dir: extension.dir.clone(),
                    debugger: debugger.clone(),
                })
        })
        .collect()
}

/// The debugger of type `kind`, if an extension that is switched on declares one.
pub(crate) fn debugger(kind: &str, cx: &App) -> Option<DebuggerSpec> {
    debuggers(cx)
        .into_iter()
        .find(|spec| spec.debugger.kind == kind)
}

/// The id of the extension that declares the debugger `kind`.
pub(crate) fn debugger_owner(kind: &str, cx: &App) -> Option<String> {
    cx.try_global::<Extensions>()?.host.debugger_owner(kind)
}

/// Lets the script of the extension that declares `kind` fill in a configuration; see
/// [`Host::resolve_debug_config`].
pub(crate) fn resolve_debug_config(
    kind: &str,
    config: Value,
    cx: &App,
) -> Result<futures::channel::oneshot::Receiver<Result<Option<Value>, String>>, String> {
    let state = cx
        .try_global::<Extensions>()
        .ok_or_else(|| "Extensions are not loaded yet.".to_owned())?;
    state
        .host
        .resolve_debug_config(kind, config)
        .map_err(|error| error.to_string())
}

/// Tells an extension what happened in a session of one of its debuggers.
pub(crate) fn debug_event(extension: &str, event: DebugEvent, cx: &App) {
    if let Some(state) = cx.try_global::<Extensions>() {
        state.host.debug_event(extension, event);
    }
}

/// Starts counting the calls of the running extension `id` by function, for a profile.
pub(crate) fn begin_capture(id: &str, cx: &App) {
    if let Some(state) = cx.try_global::<Extensions>() {
        state.host.begin_capture(id);
    }
}

/// Ends the count of [`begin_capture`] and returns it.
pub(crate) fn end_capture(id: &str, cx: &App) -> Vec<FunctionCost> {
    cx.try_global::<Extensions>()
        .map(|state| state.host.end_capture(id))
        .unwrap_or_default()
}

/// The extensions that were reported as slow and not looked at since, by name, with the number
/// of slow calls in the last minute.
pub(crate) fn slow_extensions(cx: &App) -> Vec<(String, u32)> {
    let Some(state) = cx.try_global::<Extensions>() else {
        return Vec::new();
    };
    let mut slow: Vec<(String, u32)> = state
        .slow
        .iter()
        .filter(|(_, (_, seen))| !seen)
        .map(|(id, (calls, _))| (extension_name_of(id, cx), *calls))
        .collect();
    slow.sort();
    slow
}

/// The monitor was looked at: what it was warned about is no longer news.
pub(crate) fn acknowledge_slow(cx: &mut App) {
    if let Some(state) = state_mut(cx).filter(|state| state.slow.values().any(|(_, seen)| !seen)) {
        for (_, seen) in state.slow.values_mut() {
            *seen = true;
        }
        for target in crate::windows::all(cx) {
            target.update(cx, |_, _, cx| cx.notify());
        }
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

/// Does what a script asked, in the window used last. What a view draws goes to every window,
/// which each show it.
fn carry_out(request: Request, cx: &mut App) {
    if let Request::SlowExtension { extension, calls } = &request {
        if let Some(state) = state_mut(cx) {
            state.slow.insert(extension.clone(), (*calls, false));
        }
        for target in crate::windows::all(cx) {
            target.update(cx, |_, _, cx| cx.notify());
        }
        return;
    }
    if let Request::ViewBadge { .. } | Request::ViewTools { .. } = &request {
        if cx.has_global::<Extensions>() {
            let extensions = cx.global_mut::<Extensions>();
            match &request {
                Request::ViewBadge { view, count, .. } => {
                    let id = ViewId::new(view);
                    match count {
                        Some(count) => extensions.badges.insert(id, *count),
                        None => extensions.badges.remove(&id),
                    };
                }
                Request::ViewTools { view, tools, .. } => {
                    let id = ViewId::new(view);
                    match tools {
                        Some(tools) => extensions.tools.insert(id, tools.clone()),
                        None => extensions.tools.remove(&id),
                    };
                }
                _ => {}
            }
        }
        for target in crate::windows::all(cx) {
            target.update(cx, |_, _, cx| cx.notify());
        }
        return;
    }
    if let Request::DecorateFiles { extension, marks } = &request {
        if system::set_file_marks(extension, marks, cx) {
            for target in crate::windows::all(cx) {
                target.update(cx, |workspace, _, cx| workspace.explorer_marks_changed(cx));
            }
        }
        return;
    }
    if let Request::ViewUpdate(update) = &request {
        for target in crate::windows::all(cx) {
            target.update(cx, |workspace, _, cx| {
                workspace.apply_view_update(update, cx);
            });
        }
        return;
    }
    let Some(target) = crate::windows::last_used(cx) else {
        return;
    };
    target.update(cx, |workspace, window, cx| {
        workspace.extension_request(request, window, cx);
    });
}

#[cfg(test)]
mod tests {
    use vireo_extensions::Level;

    use super::*;

    #[test]
    fn the_folder_of_an_extension_is_found_above_its_files() {
        let root = tempfile::tempdir().expect("a folder");
        let extension = root.path().join("acme.demo");
        std::fs::create_dir_all(extension.join("lib")).expect("folders");
        std::fs::write(extension.join(vireo_extensions::MANIFEST_FILE), "").expect("manifest");
        let found = |relative: &str| extension_folder_of(&extension.join(relative));
        assert_eq!(found("extension.toml"), Some(extension.clone()));
        assert_eq!(found("lib/util.luau"), Some(extension.clone()));
        // Only what an extension is written in is checked.
        assert_eq!(found("README.md"), None);
        assert_eq!(extension_folder_of(&root.path().join("other.toml")), None);
    }

    fn loaded(id: &str, permissions: &str) -> Extension {
        let source = format!(
            "id = \"{id}\"
name = \"Test\"
version = \"1.0.0\"
{permissions}
             [[commands]]
id = \"{id}.go\"
title = \"Go\"
"
        );
        Extension {
            manifest: vireo_extensions::Manifest::parse(&source, Path::new("extension.toml"))
                .expect("manifest"),
            dir: PathBuf::new(),
            snippets: Vec::new(),
        }
    }

    #[test]
    fn only_folders_under_development_inside_the_root_are_found() {
        let entry = |dir: &str, origin| Entry {
            dir: PathBuf::from(dir),
            origin,
            loaded: Err(String::new()),
            enabled: true,
        };
        let entries = [
            entry("/work/repo/ext", Origin::Develop),
            entry("/work/repo", Origin::Develop),
            entry("/work/repo/installed", Origin::Installed),
            entry("/work/repository/ext", Origin::Develop),
            entry("/other/ext", Origin::Develop),
        ];
        assert_eq!(
            develop_keys_inside(&entries, Path::new("/work/repo")),
            [
                PathBuf::from("/work/repo/ext").display().to_string(),
                PathBuf::from("/work/repo").display().to_string()
            ]
        );
    }

    #[test]
    fn a_script_runs_only_what_it_is_given() {
        let list = [
            loaded("acme.bare", ""),
            loaded("acme.busy", "permissions = [\"process\", \"files:write\"]"),
        ];
        let palette: Vec<(String, String)> = list
            .iter()
            .map(|e| (e.manifest.name.clone(), format!("{}.go", e.manifest.id)))
            .collect();
        let run = |who: &str, name: &str, own_only: bool| {
            runnable_among(&list, &palette, (who, name), own_only)
        };
        let message = |who: &str, name: &str| run(who, name, false).err().unwrap_or_default();

        assert!(matches!(
            run("acme.bare", "acme.busy.go", false),
            Ok(Runnable::Extension(id)) if id == "acme.busy.go"
        ));
        assert!(matches!(
            run("acme.bare", "vireo.view.toggle-sidebar", false),
            Ok(Runnable::Builtin(_))
        ));
        assert!(matches!(
            run("acme.bare", "View: Toggle Sidebar", false),
            Ok(Runnable::Builtin(_))
        ));
        // What starts programs or writes files needs the permission to.
        for id in ["vireo.tasks.run", "vireo.git.push", "vireo.file.save-all"] {
            assert!(message("acme.bare", id).contains("permission"), "{id}");
            assert!(matches!(
                run("acme.busy", id, false),
                Ok(Runnable::Builtin(_))
            ));
        }
        // The rest of the palette is not theirs, whatever it is called.
        for name in ["Workspace: Trust This Folder", "workspace.trust", ""] {
            assert!(
                message("acme.busy", name).contains("no command called"),
                "{name}"
            );
        }
        // The text of a link or a lens is not written by the extension that owns the command.
        assert!(run("acme.bare", "acme.busy.go", true).is_err());
        assert!(matches!(
            run("acme.bare", "acme.bare.go", true),
            Ok(Runnable::Extension(_))
        ));
    }

    fn update(view: &str, handled: u64) -> Request {
        Request::ViewUpdate(ViewUpdate {
            extension: "acme.notes".to_owned(),
            view: view.to_owned(),
            handled,
            state: ViewState::Failed(String::new()),
        })
    }

    fn message(text: &str) -> Request {
        Request::ShowMessage {
            extension: "acme.notes".to_owned(),
            level: Level::Info,
            text: text.to_owned(),
            actions: Vec::new(),
            token: None,
        }
    }

    #[test]
    fn a_view_drawn_again_while_the_window_was_busy_is_applied_once_with_the_latest() {
        let batch = vec![
            update("acme.notes.a", 1),
            message("one"),
            update("acme.notes.b", 2),
            update("acme.notes.a", 3),
            message("two"),
        ];
        assert_eq!(
            coalesce(batch),
            [
                message("one"),
                update("acme.notes.b", 2),
                update("acme.notes.a", 3),
                message("two"),
            ]
        );
    }

    #[test]
    fn nothing_but_updates_of_the_same_view_is_dropped() {
        let batch = vec![message("a"), message("a"), update("acme.notes.a", 1)];
        assert_eq!(coalesce(batch.clone()), batch);
    }
}
