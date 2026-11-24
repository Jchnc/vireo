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
use vireo_extensions::{
    CommandContext, Event, Extension, Host, Request, ServerContribution, load_dir,
};
use vireo_ui::gpui::{AnyWindowHandle, App, Global, WeakEntity};

use crate::workspace::Workspace;

/// Everything loaded from the extension folder.
pub(crate) struct Extensions {
    host: Arc<Host>,
    pub(crate) list: Vec<Extension>,
    /// Command palette entries as title and command id.
    pub(crate) commands: Vec<(String, String)>,
    pub(crate) servers: Vec<ServerContribution>,
    /// The window extensions act in: the one used last.
    target: Option<(AnyWindowHandle, WeakEntity<Workspace>)>,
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
    let target = cx
        .try_global::<Extensions>()
        .and_then(|extensions| extensions.target.clone());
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
    cx.set_global(Extensions {
        host,
        list,
        commands,
        servers,
        target,
    });

    cx.spawn(async move |cx| {
        while let Some(request) = requests.next().await {
            cx.update(|cx| carry_out(request, cx));
        }
    })
    .detach();
}

/// Makes `workspace` the window extensions act in.
pub(crate) fn set_target(window: AnyWindowHandle, workspace: WeakEntity<Workspace>, cx: &mut App) {
    if cx.has_global::<Extensions>() {
        cx.global_mut::<Extensions>().target = Some((window, workspace));
    } else {
        // Before extensions load, remember it for when they do.
        cx.set_global(Extensions {
            host: Arc::new(Host::new(|_| {})),
            list: Vec::new(),
            commands: Vec::new(),
            servers: Vec::new(),
            target: Some((window, workspace)),
        });
    }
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

fn carry_out(request: Request, cx: &mut App) {
    let Some((window, workspace)) = cx
        .try_global::<Extensions>()
        .and_then(|extensions| extensions.target.clone())
    else {
        return;
    };
    let _ = window.update(cx, |_, window, cx| {
        let _ = workspace.update(cx, |workspace, cx| {
            workspace.extension_request(request, window, cx);
        });
    });
}
