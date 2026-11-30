//! Extensions installed in the user's extension folder: their themes,
//! language associations and servers, and the Luau host that runs their
//! scripts.
//!
//! Scripts run on their own threads; what they ask of the interface comes
//! back here as [`Request`]s and is carried out in the most recently used
//! window. The folders are read on a background thread, so that neither
//! startup nor a reload waits for the disk.

pub(crate) mod catalog;
pub(crate) mod details;
mod develop;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use futures::StreamExt as _;
use futures::channel::mpsc;
use vireo_extensions::{
    CommandContext, Event, Extension, Host, PREFERENCES_FILE, Preferences, Request,
    ServerContribution,
};
use vireo_ui::gpui::{App, AppContext as _, Global, Task};

use catalog::{Entry, Origin, State};
use vireo_extensions::{Severity, check, script_site};

/// Everything loaded from the extension folder.
pub(crate) struct Extensions {
    host: Arc<Host>,
    /// The extensions that are switched on, which the host knows.
    pub(crate) list: Vec<Extension>,
    /// Command palette entries as title and command id.
    pub(crate) commands: Vec<(String, String)>,
    pub(crate) servers: Vec<ServerContribution>,
    /// Every folder found, including those that did not load and those switched off.
    entries: Vec<Entry>,
    preferences: Preferences,
    /// What each extension's script last failed with, by id.
    failures: HashMap<String, String>,
    /// Folders whose themes and icon themes the registries hold.
    contributed: Contributed,
    /// What is wrong in the folders under development, by key of the extension.
    problems: HashMap<String, Vec<Problem>>,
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

/// Where extensions are installed.
pub fn extensions_dir() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join("extensions"))
}

/// Where the user's choices about extensions are kept.
fn preferences_path() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join(PREFERENCES_FILE))
}

/// Loads the installed extensions and starts those that run at startup.
/// Call after the first frame.
pub fn load_extensions(cx: &mut App) {
    reload(cx).detach();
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

    let (sender, mut requests) = mpsc::unbounded();
    let host = Arc::new(Host::new(move |request| {
        let _ = sender.unbounded_send(request);
    }));
    cx.set_global(Extensions {
        host,
        list: Vec::new(),
        commands: Vec::new(),
        servers: Vec::new(),
        entries,
        preferences,
        failures: HashMap::new(),
        contributed,
        problems: HashMap::new(),
    });
    apply(true, cx);
    check_develop_folders(cx);
    develop::watch(cx);

    cx.spawn(async move |cx| {
        while let Some(request) = requests.next().await {
            cx.update(|cx| carry_out(request, cx));
        }
    })
    .detach();
}

/// Brings the host, the registries and the windows in line with the entries: what is switched on
/// is registered and what runs at startup is started. `reread` reads the files of themes again.
fn apply(reread: bool, cx: &mut App) {
    let mut contributed = std::mem::take(&mut cx.global_mut::<Extensions>().contributed);
    let (list, servers_before) = {
        let state = cx.global_mut::<Extensions>();
        let list: Vec<Extension> = state
            .entries
            .iter()
            .filter(|entry| entry.enabled)
            .filter_map(|entry| entry.extension().cloned())
            .collect();
        (list, std::mem::take(&mut state.servers))
    };
    contribute(&list, &mut contributed, reread, cx);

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
    let servers_changed = state.servers != servers_before;
    state.list = list;
    state.contributed = contributed;
    announce(servers_changed, cx);
}

/// Puts what the extensions of `list` contribute to the registries, and takes out what extensions
/// that are gone contributed.
fn contribute(list: &[Extension], contributed: &mut Contributed, reread: bool, cx: &mut App) {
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

    let languages = vireo_editor_view::languages(cx);
    languages.clear_associations();
    for extension in list {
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
}

/// Tells every window that the extensions changed. Windows cannot be updated while one of them
/// runs the frame that called this.
fn announce(servers_changed: bool, cx: &mut App) {
    cx.defer(move |cx| {
        for target in crate::windows::all(cx) {
            target.update(cx, move |workspace, window, cx| {
                workspace.extensions_changed(servers_changed, window, cx);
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
                dir: entry.dir.clone(),
                loaded: entry.extension().is_some(),
                search: entry.search_text(),
                id,
            }
        })
        .collect()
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
        groups: manifest.map(details::contributions).unwrap_or_default(),
        permissions: manifest.map(details::permissions).unwrap_or_default(),
        cost: state.host.profile(&item.id),
        item,
    })
}

/// Switches an extension on or off and applies it at once.
pub(crate) fn set_enabled(key: &str, enabled: bool, cx: &mut App) {
    let Some(state) = state_mut(cx) else {
        return;
    };
    let Some(entry) = entry_mut(state, key) else {
        return;
    };
    let id = entry.id();
    entry.enabled = enabled;
    state.preferences.set_enabled(&id, enabled);
    state.failures.remove(&id);
    save_preferences(state.preferences.clone(), cx);
    if !enabled {
        cx.global::<Extensions>().host.deactivate(&id);
    }
    apply(false, cx);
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
            state.problems.remove(&key);
            state.host.deactivate(&old_id);
            apply(true, cx);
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
    }
    apply(false, cx);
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
    announce(false, cx);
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
                announce(false, cx);
            });
        })
        .detach();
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

/// Reloads the extension loaded from `folder`, as when one of its files is saved.
fn reload_by_folder(folder: &Path, cx: &mut App) -> Task<()> {
    reload_extension(&folder.display().to_string(), cx)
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

pub(crate) fn emit(event: Event, cx: &App) {
    if let Some(extensions) = cx.try_global::<Extensions>() {
        extensions.host.emit(event);
    }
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
