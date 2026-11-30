//! Extensions installed in the user's extension folder: their themes,
//! language associations and servers, and the Luau host that runs their
//! scripts.
//!
//! Scripts run on their own threads; what they ask of the interface comes
//! back here as [`Request`]s and is carried out in the most recently used
//! window.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::StreamExt as _;
use futures::channel::mpsc;
use vireo_extensions::{
    CommandContext, Event, Extension, Host, Request, ServerContribution, ViewEvent, ViewState,
    ViewUpdate, load_dir,
};
use vireo_ui::gpui::{App, Global, SharedString};

use crate::Workspace;
use crate::extension_views::ViewId;

/// The number of the latest event sent to a view, which the extension's updates echo back.
static VIEW_EVENTS: AtomicU64 = AtomicU64::new(0);

/// A view an extension contributes.
pub(crate) struct ViewDecl {
    pub extension: String,
    pub id: ViewId,
    pub title: String,
    /// The Lucide name of its icon.
    pub icon: Option<String>,
}

/// Everything loaded from the extension folder.
pub(crate) struct Extensions {
    host: Arc<Host>,
    pub(crate) list: Vec<Extension>,
    /// Command palette entries as title and command id.
    pub(crate) commands: Vec<(String, String)>,
    pub(crate) servers: Vec<ServerContribution>,
    pub(crate) views: Vec<ViewDecl>,
}

impl Global for Extensions {}

/// Where extensions are installed.
pub fn extensions_dir() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join("extensions"))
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
    let views = view_decls(&list);
    cx.set_global(Extensions {
        host,
        list,
        commands,
        servers,
        views,
    });

    // Whatever arrived together is dealt with together: a script that draws a view again
    // while the window is busy costs it one update of that view, the latest.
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

    // Files opened before this finished, such as the ones of the last
    // session, found no server an extension contributes. Windows cannot be
    // updated while one of them runs the frame that called this.
    cx.defer(|cx| {
        for target in crate::windows::all(cx) {
            target.update(cx, Workspace::extension_servers_loaded);
            target.update(cx, Workspace::extension_views_loaded);
        }
    });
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

/// The views the extensions declare, in the order of their manifests.
fn view_decls(list: &[Extension]) -> Vec<ViewDecl> {
    list.iter()
        .flat_map(|extension| {
            extension.manifest.views.iter().map(|view| ViewDecl {
                extension: extension.manifest.id.clone(),
                id: ViewId::new(&view.id),
                title: view.title.clone(),
                icon: view.icon.clone(),
            })
        })
        .collect()
}

/// The views the extensions contribute to the sidebar, in the order of their manifests.
pub(crate) fn sidebar_views(cx: &App) -> Vec<ViewId> {
    cx.try_global::<Extensions>()
        .into_iter()
        .flat_map(|extensions| &extensions.views)
        .map(|view| view.id)
        .collect()
}

/// The view `id`, if an extension contributes it.
pub(crate) fn view_decl(id: ViewId, cx: &App) -> Option<&ViewDecl> {
    cx.try_global::<Extensions>()?
        .views
        .iter()
        .find(|view| view.id == id)
}

/// The sidebar view that has the id `id`, spelled as in a manifest.
pub(crate) fn sidebar_view_named(id: &str, cx: &App) -> Option<ViewId> {
    sidebar_views(cx)
        .into_iter()
        .find(|view| view.as_str() == id)
}

/// The title of the view `id`.
pub(crate) fn view_title(id: ViewId, cx: &App) -> SharedString {
    view_decl(id, cx).map_or_else(SharedString::default, |view| view.title.clone().into())
}

/// Sends an event to a view's extension, starting the extension if the event is the first
/// time the view is shown. The extension's thread does the work, and so does a thread of the
/// window for the little that is left to the host, so that starting an extension never holds
/// the window up. Returns the number the extension's answer to it will carry.
pub(crate) fn send_view_event(id: ViewId, event: ViewEvent, cx: &mut App) -> u64 {
    let seq = VIEW_EVENTS.fetch_add(1, Ordering::Relaxed) + 1;
    let Some(extensions) = cx.try_global::<Extensions>() else {
        return seq;
    };
    let host = Arc::clone(&extensions.host);
    let extension = view_decl(id, cx).map(|view| view.extension.clone());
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
            _ => true,
        })
        .collect();
    kept.reverse();
    kept
}

/// Does what a script asked, in the window used last. What a view draws goes to every window,
/// which each show it.
fn carry_out(request: Request, cx: &mut App) {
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
