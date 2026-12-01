//! Watching the files that pages edit when they are outside every open folder.
//!
//! The watchers of the open folders see the files in them. A page can edit any file, so the
//! folder of one that is elsewhere is watched too, through its own files only: that folder may
//! be a very large one, and nothing below it matters. What a watcher reports goes where the
//! folders' changes go, to be taken in or asked about.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use vireo_project::{PathChange, ProjectWatcher};
use vireo_ui::gpui::{Context, Task, Window};

use super::Workspace;

/// The watchers of the folders that hold files of pages outside the open folders.
pub(super) struct OutsideWatch {
    /// A watcher for each folder, and how many files of pages it was started for.
    watchers: HashMap<PathBuf, (ProjectWatcher, usize)>,
    sender: UnboundedSender<Vec<PathChange>>,
    _task: Task<()>,
}

impl OutsideWatch {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let (sender, mut receiver) = unbounded::<Vec<PathChange>>();
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Some(changes) = receiver.next().await {
                let gone = this
                    .update_in(cx, |this, window, cx| {
                        this.surfaces_files_changed(&changes, window, cx);
                    })
                    .is_err();
                if gone {
                    break;
                }
            }
        });
        Self {
            watchers: HashMap::new(),
            sender,
            _task: task,
        }
    }
}

impl Workspace {
    /// Starts watching the folder of `file`, which a page edits, unless an open folder holds it
    /// and so watches it, or it is on another machine.
    pub(super) fn watch_surface_file(&mut self, file: &Path) {
        if vireo_remote::is_remote_path(file)
            || self
                .projects
                .iter()
                .any(|project| file.starts_with(&project.root))
        {
            return;
        }
        let Some(folder) = file.parent() else {
            return;
        };
        let outside = &mut self.extensions_ui.outside;
        if let Some((_, files)) = outside.watchers.get_mut(folder) {
            *files += 1;
            return;
        }
        let sender = outside.sender.clone();
        let started = ProjectWatcher::shallow(folder, move |changes| {
            let _ = sender.unbounded_send(changes);
        });
        match started {
            Ok(watcher) => {
                outside.watchers.insert(folder.to_path_buf(), (watcher, 1));
            }
            Err(error) => {
                tracing::warn!(folder = %folder.display(), "file watching is off: {error}");
            }
        }
    }

    /// The page that edited `file` is closed: its folder is watched no more, unless another
    /// page edits a file there.
    pub(super) fn unwatch_surface_file(&mut self, file: &Path) {
        let Some(folder) = file.parent() else {
            return;
        };
        let watchers = &mut self.extensions_ui.outside.watchers;
        if let Some((_, files)) = watchers.get_mut(folder) {
            *files -= 1;
            if *files == 0 {
                watchers.remove(folder);
            }
        }
    }
}
