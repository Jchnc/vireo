//! The open folder: file tree, file index and watching for outside changes.

use std::path::PathBuf;

use futures::StreamExt as _;
use futures::channel::mpsc;
use vireo_project::{ChangeKind, FileIndex, PathChange, ProjectWatcher};
use vireo_ui::gpui::{
    AppContext as _, Context, Entity, Focusable as _, PathPromptOptions, Subscription, Task, Window,
};

use super::Workspace;
use crate::actions::OpenFolder;
use crate::project_panel::{ProjectPanel, ProjectPanelEvent};

pub(super) struct Project {
    pub(super) root: PathBuf,
    pub(super) panel: Entity<ProjectPanel>,
    /// `None` until the first scan finishes.
    pub(super) index: Option<FileIndex>,
    _watcher: Option<ProjectWatcher>,
    _panel_events: Subscription,
    _tasks: [Task<()>; 2],
}

impl Workspace {
    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn open_folder(
        &mut self,
        _: &OpenFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(root) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| this.set_project(root, window, cx));
        })
        .detach();
    }

    /// Makes `root` the open folder, replacing any previous one. Open tabs
    /// stay as they are.
    pub(super) fn set_project(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = std::fs::canonicalize(&root)
            .map(strip_verbatim)
            .unwrap_or(root);
        let panel = cx.new(|cx| ProjectPanel::new(root.clone(), cx));
        let panel_events =
            cx.subscribe_in(&panel, window, |this, _, event, window, cx| match event {
                ProjectPanelEvent::OpenFile { path, focus } => {
                    this.open_path(path.clone(), window, cx);
                    if !focus && let Some(project) = &this.project {
                        let handle = project.panel.focus_handle(cx);
                        window.focus(&handle, cx);
                    }
                }
            });

        let scan = cx.spawn({
            let root = root.clone();
            async move |this, cx| {
                let index = cx
                    .background_spawn(async move { FileIndex::scan(&root) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(project) = this.project.as_mut()
                        && project.root == index.root()
                    {
                        project.index = Some(index);
                        cx.notify();
                    }
                });
            }
        });

        let (sender, mut receiver) = mpsc::unbounded::<Vec<PathChange>>();
        let watcher = match ProjectWatcher::new(&root, move |changes| {
            let _ = sender.unbounded_send(changes);
        }) {
            Ok(watcher) => Some(watcher),
            Err(err) => {
                tracing::warn!(root = %root.display(), "file watching is off: {err}");
                None
            }
        };
        let changes = cx.spawn_in(window, async move |this, cx| {
            while let Some(changes) = receiver.next().await {
                if this
                    .update_in(cx, |this, window, cx| {
                        this.apply_changes(&changes, window, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        self.search_panel
            .update(cx, |panel, cx| panel.set_root(Some(root.clone()), cx));
        self.project = Some(Project {
            root,
            panel,
            index: None,
            _watcher: watcher,
            _panel_events: panel_events,
            _tasks: [scan, changes],
        });
        self.sidebar.visible = true;
        self.sync_window_title(window, cx);
        cx.notify();
    }

    fn apply_changes(
        &mut self,
        changes: &[PathChange],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.project.as_mut() else {
            return;
        };
        if let Some(index) = project.index.as_mut() {
            index.apply(changes);
        }
        project
            .panel
            .update(cx, |panel, cx| panel.apply_changes(changes, cx));

        // Files changed by other programs are reloaded unless they have
        // unsaved edits, which win until the user saves or reverts.
        for change in changes
            .iter()
            .filter(|change| change.kind != ChangeKind::Removed)
        {
            let Some(editor) = self
                .items
                .iter()
                .map(|item| item.editor.clone())
                .find(|editor| editor.read(cx).path() == Some(change.path.as_path()))
            else {
                continue;
            };
            if editor.read(cx).editor().is_dirty() {
                continue;
            }
            let result = editor.update(cx, |view, cx| view.reload(window, cx));
            if let Err(err) = result {
                tracing::debug!(path = %change.path.display(), "reload failed: {err}");
            }
        }
        cx.notify();
    }
}

// `canonicalize` on Windows returns `\?\C:\...` paths, which are valid but
// read badly in the interface and do not compare equal to paths from dialogs.
fn strip_verbatim(path: PathBuf) -> PathBuf {
    if cfg!(windows)
        && let Some(rest) = path.to_str().and_then(|s| s.strip_prefix(r"\?\"))
        && !rest.starts_with("UNC\\")
    {
        return PathBuf::from(rest);
    }
    path
}
