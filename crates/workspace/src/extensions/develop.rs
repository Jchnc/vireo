//! Reloading the extensions under development when one of their files is saved.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use vireo_ui::gpui::{App, Global};

use super::{Extensions, reload_by_folder};

/// How long a burst of saves is waited out: editors write a file in several steps.
const SETTLE: Duration = Duration::from_millis(300);

/// Folders that are not part of an extension.
const IGNORED_FOLDERS: [&str; 2] = ["target", "node_modules"];

/// Keeps the watcher of the folders under development alive.
struct Watching(#[allow(dead_code)] Option<RecommendedWatcher>);

impl Global for Watching {}

/// Whether a change to `path` is one a reload is worth: hidden files and folders, build folders
/// and packages are not.
fn relevant(path: &Path, folder: &Path) -> bool {
    let Ok(inside) = path.strip_prefix(folder) else {
        return false;
    };
    inside.components().all(|component| match component {
        Component::Normal(name) => {
            let name = name.to_string_lossy();
            !name.starts_with('.')
                && !IGNORED_FOLDERS.contains(&&*name)
                && !name.ends_with(".vireoext")
                // Editors leave these behind while they save.
                && !name.ends_with('~')
                && !name.ends_with(".tmp")
        }
        _ => true,
    })
}

/// Watches the folders under development, which are the ones the preferences list, and reloads
/// an extension some moments after its files stop changing. Replaces an earlier watch.
pub(crate) fn watch(cx: &mut App) {
    let folders: Vec<PathBuf> = cx
        .try_global::<Extensions>()
        .map(|state| state.preferences.develop_folders().to_vec())
        .unwrap_or_default();
    if folders.is_empty() {
        cx.set_global(Watching(None));
        return;
    }
    let (touched, mut changes) = mpsc::unbounded::<PathBuf>();
    let roots = folders.clone();
    let watcher =
        notify::recommended_watcher(move |result: notify::Result<notify::Event>| match result {
            Ok(event) if !matches!(event.kind, EventKind::Access(_)) => {
                for root in &roots {
                    if event.paths.iter().any(|path| relevant(path, root)) {
                        let _ = touched.unbounded_send(root.clone());
                    }
                }
            }
            Ok(_) => {}
            Err(error) => tracing::debug!(%error, "an extension folder is not watched"),
        })
        .and_then(|mut watcher| {
            for folder in &folders {
                watcher.watch(folder, RecursiveMode::Recursive)?;
            }
            Ok(watcher)
        });
    let watcher = match watcher {
        Ok(watcher) => Some(watcher),
        Err(error) => {
            tracing::warn!(%error, "the extension folders are not watched");
            None
        }
    };
    cx.set_global(Watching(watcher));
    // Ends when the watcher is replaced, which drops the sender.
    cx.spawn(async move |cx| {
        while let Some(first) = changes.next().await {
            cx.background_executor().timer(SETTLE).await;
            let mut batch = vec![first];
            while let Ok(folder) = changes.try_recv() {
                if !batch.contains(&folder) {
                    batch.push(folder);
                }
            }
            for folder in batch {
                cx.update(|cx| reload_by_folder(&folder, cx).detach());
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_of_extension_files_count_and_noise_does_not() {
        let folder = Path::new("work/ext");
        for path in ["init.luau", "lib/util.luau", "themes/a.toml", "README.md"] {
            assert!(relevant(&folder.join(path), folder), "{path}");
        }
        for path in [
            ".git/index",
            "target/debug/x",
            "node_modules/a/b.luau",
            "ext-1.0.0.vireoext",
            "init.luau~",
            "init.luau.tmp",
        ] {
            assert!(!relevant(&folder.join(path), folder), "{path}");
        }
        assert!(!relevant(Path::new("elsewhere/init.luau"), folder));
    }
}
