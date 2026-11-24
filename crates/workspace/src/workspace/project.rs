//! The open folder: file tree, file index and watching for outside changes.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc;
use vireo_fs::Fs;
use vireo_project::{ChangeKind, FileIndex, IgnoreCache, PathChange, ProjectWatcher};
use vireo_ui::confirm::{Prompt, confirm};
use vireo_ui::gpui::{
    AppContext as _, Context, Entity, Focusable as _, PathPromptOptions, Subscription, Task, Window,
};

use super::{Workspace, is_markdown};
use crate::actions::{CloseFolder, OpenFolder, ShowSearch};
use crate::local_history::Reason;
use crate::project_panel::{ProjectPanel, ProjectPanelEvent};

use super::search_index::SearchIndex;
use super::tasks::running_tasks_message;

// Files indexed for quick open in a remote folder; listing one over the
// network is slow, so very large trees are cut short.
const REMOTE_INDEX_LIMIT: usize = 100_000;

/// Where an open folder lives.
pub(super) enum ProjectSource {
    Local,
    /// On another machine, reached through `fs`. Paths under `fs_root`
    /// belong to it; `label` names the machine in the interface.
    Remote {
        fs: Arc<dyn Fs>,
        /// The same file system, for mapping paths to the host's.
        sftp: vireo_remote::RemoteFs,
        fs_root: PathBuf,
        label: String,
    },
}

pub(super) struct Project {
    pub(super) root: PathBuf,
    pub(super) source: ProjectSource,
    pub(super) panel: Entity<ProjectPanel>,
    /// `None` until the first scan finishes.
    pub(super) index: Option<FileIndex>,
    /// What searching the text of the folder keeps.
    pub(super) search_index: SearchIndex,
    /// Changes the index has yet to take in.
    queued: Vec<PathChange>,
    /// Whether a background task is bringing the index up to date.
    updating: bool,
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

    /// Closes the open folder and every tab, which asks about the files that are not saved, and
    /// shows the welcome page. Nothing is closed when the answer to a question is Cancel.
    pub(super) fn close_folder(
        &mut self,
        _: &CloseFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project.is_none() {
            return;
        }
        let running = self.running_task_labels();
        if running.is_empty() {
            self.close_all_then(Box::new(Self::drop_project), window, cx);
            return;
        }
        let answer = confirm(
            window,
            cx,
            Prompt::new("Close the folder and stop its tasks?")
                .message(running_tasks_message(&running))
                .primary("Close Folder"),
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.accepted() {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.close_all_then(Box::new(Self::drop_project), window, cx);
                });
            }
        })
        .detach();
    }

    /// Lets go of the open folder, and of what watches, indexes and searches it.
    fn drop_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change_nav_folder(None, cx);
        self.close_task_terminals(window, cx);
        self.project = None;
        self.search_panel.update(cx, |panel, cx| {
            panel.set_root(None, SearchIndex::default().handle(), cx);
        });
        self.scm.0.update(cx, |panel, cx| panel.set_root(None, cx));
        self.refresh_git(cx);
        self.reset_tasks(cx);
        self.lsp_restart(window, cx);
        self.save_session(cx);
        self.sync_window_title(window, cx);
        cx.notify();
    }

    /// Makes the local folder `root` the open folder, replacing any previous
    /// one. Open tabs stay as they are.
    pub(super) fn set_project(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = std::fs::canonicalize(&root)
            .map(strip_verbatim)
            .unwrap_or(root);
        self.remember_recent_folder(&root);
        self.open_project(root, ProjectSource::Local, window, cx);
    }

    /// The file system of a remote project that `path` belongs to; `None`
    /// for local files.
    pub(super) fn remote_fs(&self, path: &Path) -> Option<Arc<dyn Fs>> {
        match &self.project.as_ref()?.source {
            ProjectSource::Remote { fs, fs_root, .. } if path.starts_with(fs_root) => {
                Some(Arc::clone(fs))
            }
            _ => None,
        }
    }

    /// The remote file system of a remote project that `path` belongs to.
    pub(super) fn remote_mapping(&self, path: &Path) -> Option<vireo_remote::RemoteFs> {
        match &self.project.as_ref()?.source {
            ProjectSource::Remote { sftp, fs_root, .. } if path.starts_with(fs_root) => {
                Some(sftp.clone())
            }
            _ => None,
        }
    }

    /// Does what the file tree asks of the window.
    fn project_panel_event(
        &mut self,
        _: &Entity<ProjectPanel>,
        event: &ProjectPanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ProjectPanelEvent::OpenFile { path, focus } => {
                self.open_path(path.clone(), window, cx);
                if !focus && let Some(project) = &self.project {
                    let handle = project.panel.focus_handle(cx);
                    window.focus(&handle, cx);
                }
            }
            ProjectPanelEvent::Renamed { from, to } => self.follow_rename(from, to, window, cx),
            ProjectPanelEvent::Deleted(path) => self.close_deleted(path, window, cx),
            ProjectPanelEvent::ViewHistory(path) => {
                self.show_file_history(path.clone(), window, cx);
            }
            ProjectPanelEvent::OpenTerminal(dir) => self.open_terminal_in(dir.clone(), window, cx),
            ProjectPanelEvent::FindInFolder(dir) => self.find_in_folder(dir, window, cx),
            ProjectPanelEvent::Compare { base, with } => {
                self.compare_files(base.clone(), with.clone(), window, cx);
            }
            ProjectPanelEvent::OpenPreview(path) => {
                self.open_path(path.clone(), window, cx);
                // A file read in the background has no editor yet, and opens without a preview.
                if let Some(editor) = self
                    .open_editor(path, cx)
                    .filter(|editor| is_markdown(editor, cx))
                    .filter(|editor| {
                        self.preview
                            .as_ref()
                            .is_none_or(|preview| preview.read(cx).source() != editor)
                    })
                {
                    self.open_preview(&editor, window, cx);
                }
            }
        }
    }

    /// Shows the search, limited to the files inside `dir`.
    fn find_in_folder(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.project else {
            return;
        };
        let Ok(relative) = dir.strip_prefix(&project.root) else {
            return;
        };
        self.search_panel
            .update(cx, |panel, cx| panel.scope_to_folder(relative, window, cx));
        self.show_search(&ShowSearch, window, cx);
    }

    /// Opens `root` from `source` as the folder of this window.
    pub(super) fn open_project(
        &mut self,
        root: PathBuf,
        source: ProjectSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_nav_folder(Some(&root), cx);
        let ignore = IgnoreCache::new();
        let remote_fs = match &source {
            ProjectSource::Local => None,
            ProjectSource::Remote { fs, .. } => Some(Arc::clone(fs)),
        };
        let panel = cx.new(|cx| {
            ProjectPanel::new(
                root.clone(),
                remote_fs.clone().map(|fs| (fs, ignore.clone())),
                cx,
            )
        });
        let panel_events = cx.subscribe_in(&panel, window, Self::project_panel_event);

        let scan = cx.spawn({
            let root = root.clone();
            let remote_fs = remote_fs.clone();
            let ignore = ignore.clone();
            async move |this, cx| {
                let index = cx
                    .background_spawn(async move {
                        match remote_fs {
                            Some(fs) => {
                                FileIndex::scan_with_cache(fs, &ignore, &root, REMOTE_INDEX_LIMIT)
                                    .await
                            }
                            None => FileIndex::scan(&root),
                        }
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(project) = this.project.as_mut()
                        && project.root == index.root()
                    {
                        project.index = Some(index);
                        cx.notify();
                    }
                    this.update_index(cx);
                    this.sync_search_index(cx);
                });
            }
        });

        // Remote folders are not watched; they refresh when reopened.
        let (sender, mut receiver) = mpsc::unbounded::<Vec<PathChange>>();
        let watcher = if remote_fs.is_some() {
            None
        } else {
            match ProjectWatcher::new(&root, move |changes| {
                let _ = sender.unbounded_send(changes);
            }) {
                Ok(watcher) => Some(watcher),
                Err(err) => {
                    tracing::warn!(root = %root.display(), "file watching is off: {err}");
                    None
                }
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

        // Searching file contents runs locally for now.
        let search_root = remote_fs.is_none().then(|| root.clone());
        let scm_root = search_root.clone();
        let search_index = SearchIndex::default();
        let index_handle = search_index.handle();
        self.search_panel.update(cx, |panel, cx| {
            panel.set_root(search_root, index_handle, cx);
        });
        self.project = Some(Project {
            root,
            source,
            panel,
            index: None,
            search_index,
            queued: Vec::new(),
            updating: false,
            _watcher: watcher,
            _panel_events: panel_events,
            _tasks: [scan, changes],
        });
        self.sidebar.visible = true;
        self.scm
            .0
            .update(cx, |panel, cx| panel.set_root(scm_root, cx));
        self.refresh_git(cx);
        self.reset_tasks(cx);
        self.reset_testing(cx);
        self.lsp_restart(window, cx);
        self.save_session(cx);
        self.sync_window_title(window, cx);
        cx.notify();
    }

    /// Takes the queued changes into the index on a background thread, so a
    /// checkout that touches thousands of files does not stall the window.
    /// The finder keeps the older index until the new one is ready.
    fn update_index(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.project.as_mut() else {
            return;
        };
        if project.updating || project.queued.is_empty() {
            return;
        }
        let Some(mut index) = project.index.clone() else {
            // Still scanning; the scan's result is followed by these.
            return;
        };
        let changes = std::mem::take(&mut project.queued);
        project.updating = true;
        cx.spawn(async move |this, cx| {
            let index = cx
                .background_spawn(async move {
                    index.apply(&changes);
                    index
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(project) = this.project.as_mut()
                    && project.root == index.root()
                {
                    project.index = Some(index);
                    project.updating = false;
                    cx.notify();
                    this.update_index(cx);
                }
            });
        })
        .detach();
    }

    /// Moves open tabs along with a renamed file or folder.
    fn follow_rename(
        &mut self,
        from: &Path,
        to: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let moved: Vec<_> = self
            .hosts()
            .filter_map(|editor| {
                let path = editor.read(cx).path()?;
                let rest = path.strip_prefix(from).ok()?;
                Some((editor.clone(), to.join(rest)))
            })
            .collect();
        for (editor, path) in moved {
            // The language server knew the file by its old name.
            self.lsp_close(&editor);
            editor.update(cx, |view, cx| view.set_path(Some(path), cx));
            self.lsp_open(&editor, window, cx);
            self.load_git_base(&editor, cx);
        }
        self.sync_window_title(window, cx);
        cx.notify();
    }

    /// Closes the tabs of deleted files. Tabs with unsaved edits stay open,
    /// so the text can still be saved elsewhere.
    fn close_deleted(&mut self, deleted: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let gone: Vec<_> = self
            .items
            .iter()
            .map(|item| item.editor.clone())
            .filter(|editor| {
                let view = editor.read(cx);
                view.path().is_some_and(|path| path.starts_with(deleted))
                    && !view.editor().is_dirty()
            })
            .collect();
        for editor in gone {
            self.remove_item(&editor, window, cx);
        }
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
        project.queued.extend_from_slice(changes);
        self.refresh_search_index(changes, cx);
        self.update_index(cx);
        self.refresh_git(cx);
        let Some(project) = self.project.as_mut() else {
            return;
        };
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
            // The text about to be replaced is kept, if the reload changes it.
            let taken = self.take_text(&editor, cx);
            match editor.update(cx, |view, cx| view.reload(window, cx)) {
                Ok(true) => {
                    if let Some(taken) = taken {
                        taken.keep(Reason::Reloaded);
                    }
                }
                Ok(false) => {}
                Err(err) => {
                    tracing::debug!(path = %change.path.display(), "reload failed: {err}");
                }
            }
        }
        cx.notify();
    }
}

/// `canonicalize` on Windows returns `\\?\C:\...` paths, which are valid but
/// read badly in the interface and do not compare equal to paths from
/// dialogs; this turns them back into ordinary paths.
pub(super) fn strip_verbatim(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{share}"));
    }
    match text.strip_prefix(r"\\?\") {
        // Only drive paths: other verbatim forms have no ordinary spelling.
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbatim_prefixes_are_removed() {
        assert_eq!(
            strip_verbatim(PathBuf::from(r"\\?\F:\Dev\Vireo")),
            PathBuf::from(r"F:\Dev\Vireo")
        );
        assert_eq!(
            strip_verbatim(PathBuf::from(r"\\?\UNC\server\share\dir")),
            PathBuf::from(r"\\server\share\dir")
        );
        assert_eq!(
            strip_verbatim(PathBuf::from(r"\\?\Volume{1234}\dir")),
            PathBuf::from(r"\\?\Volume{1234}\dir")
        );
        assert_eq!(
            strip_verbatim(PathBuf::from(r"F:\Dev")),
            PathBuf::from(r"F:\Dev")
        );
    }
}
