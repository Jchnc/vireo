//! The open folder: file tree, file index and watching for outside changes.

use std::any::Any;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use vireo_editor_view::EditorView;
use vireo_fs::Fs;
use vireo_project::{ChangeKind, FileIndex, IgnoreCache, PathChange, ProjectWatcher};
use vireo_remote::WatchTargets;
use vireo_search::{LocalSearch, TextSearch};
use vireo_ui::confirm::{Prompt, confirm};
use vireo_ui::gpui::{
    AppContext as _, Context, Entity, Focusable as _, Subscription, Task, Window,
};

use super::{Reloaded, Then, Workspace, disk_facts, is_markdown};
use crate::actions::{CloseFolder, ShowSearch};
use crate::local_history::Reason;
use crate::project_panel::{ProjectPanel, ProjectPanelEvent, rebase};
use crate::workspace_file::is_workspace_file;

use super::folders::RootsChange;
use super::git::RootGit;
use super::search_index::SearchIndex;
use super::sidebar::{ScmSection, SidebarView};
use super::tasks::running_tasks_message;
use super::testing::TestSection;

// Files indexed for quick open in a remote folder; listing one over the
// network is slow, so very large trees are cut short.
const REMOTE_INDEX_LIMIT: usize = 100_000;

// How long after a change to the files of a remote folder its file index is
// listed again, so that a burst of changes costs one listing.
const REMOTE_RESCAN_DELAY: Duration = Duration::from_secs(5);

// How often the files and folders a polling remote watcher looks at are
// brought up to date.
const WATCH_TARGETS_EVERY: Duration = Duration::from_secs(2);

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
        /// The saved connection it is on, when it is one.
        connection: Option<String>,
        /// Makes git run on the machine for the repositories of the folder, until the
        /// folder is closed.
        _git: vireo_git::Registration,
    },
}

/// What notices changes other programs make to the open folder, a local
/// watcher or one for a remote host, which stops when dropped.
type Watching = Box<dyn Any>;

/// One folder of the window: its tree, the index of its files and what
/// watches them.
pub(super) struct Project {
    pub(super) root: PathBuf,
    /// The name the workspace file gives the folder, shown instead of its own.
    pub(super) given_name: Option<String>,
    pub(super) source: ProjectSource,
    /// The views of the sidebar in which the folder's section is folded away.
    pub(super) collapsed: HashSet<SidebarView>,
    /// The folder's Source Control section.
    pub(super) scm: ScmSection,
    /// The folder's tests, listed for its section of the Test Explorer.
    pub(super) tests: TestSection,
    /// What is known of the folder's repository.
    pub(super) git: RootGit,
    pub(super) panel: Entity<ProjectPanel>,
    /// `None` until the first scan finishes.
    pub(super) index: Option<FileIndex>,
    /// What searching the text of the folder keeps.
    pub(super) search_index: SearchIndex,
    /// Changes the index has yet to take in.
    queued: Vec<PathChange>,
    /// Whether a background task is bringing the index up to date.
    updating: bool,
    /// What a remote folder's polling watcher looks at; `None` for local
    /// folders.
    watch_targets: Option<WatchTargets>,
    /// Ignore files read while listing a remote folder.
    ignore: IgnoreCache,
    /// Where the watcher reports changes to, kept to start a new watcher on.
    changes: mpsc::UnboundedSender<Vec<PathChange>>,
    /// The remote file index is out of date.
    index_stale: bool,
    /// A task is listing the remote folder again for the index.
    rescanning: bool,
    /// Notices what other programs change in the folder; a new one replaces it.
    watcher: Option<Watching>,
    _panel_events: Subscription,
    _tasks: Vec<Task<()>>,
}

impl Workspace {
    /// Closes the folders and every tab, which asks about the files that are not saved, and
    /// shows the welcome page. Nothing is closed when the answer to a question is Cancel.
    pub(super) fn close_folder(
        &mut self,
        _: &CloseFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.projects.is_empty() {
            return;
        }
        let running = self.running_task_labels();
        if running.is_empty() {
            self.close_all_then(Box::new(Self::drop_projects), window, cx);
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
                    this.close_all_then(Box::new(Self::drop_projects), window, cx);
                });
            }
        })
        .detach();
    }

    /// Opens `root`, a folder or a workspace file, in place of what this window has open. The
    /// folder the window already has is left as it is.
    pub(super) fn replace_folders_with(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let roots: Vec<&Path> = self.projects.iter().map(|p| p.root.as_path()).collect();
        if reopens_only_folder(&roots, &root) {
            self.focus_active(window, cx);
            return;
        }
        self.replace_folders_then(
            Box::new(move |this, window, cx| this.open_folder_here(root, window, cx)),
            window,
            cx,
        );
    }

    /// Runs `next`, which opens other folders in place of the ones this window has, once what
    /// belongs to the old ones is dealt with: files that were about to save themselves are saved,
    /// the person decides about the files that are not saved and the tasks that are running, how
    /// the files were left is written down for when they are opened again, and the tabs are
    /// closed. Nothing is touched when the answer to a question is Cancel.
    ///
    /// A window without a folder has none to replace, and keeps the files it has open, which a
    /// folder does not take away.
    pub(super) fn replace_folders_then(
        &mut self,
        next: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.projects.is_empty() {
            next(self, window, cx);
            return;
        }
        // Not asked about, since they were as good as saved.
        self.flush_auto_saves(window, cx);
        let proceed = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.remember_now(cx);
            this.close_all_then(
                Box::new(move |this, window, cx| {
                    this.close_task_terminals(window, cx);
                    next(this, window, cx);
                }),
                window,
                cx,
            );
        };
        let running = self.running_task_labels();
        if running.is_empty() {
            proceed(self, window, cx);
            return;
        }
        let answer = confirm(
            window,
            cx,
            Prompt::new("Open another folder and stop the tasks?")
                .message(running_tasks_message(&running))
                .primary("Open Folder"),
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.accepted() {
                let _ = this.update_in(cx, proceed);
            }
        })
        .detach();
    }

    /// Lets go of the folders, and of what watches, indexes and searches them.
    pub(super) fn drop_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change_nav_folder(None, cx);
        self.close_task_terminals(window, cx);
        self.projects.clear();
        self.saved_as = None;
        self.focused_root = None;
        self.roots_changed(RootsChange::Replaced, window, cx);
    }

    /// Makes the local folder `root` the only folder, replacing any previous
    /// ones. Open tabs stay as they are.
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

    /// The remote file system that `path` belongs to, when a remote folder
    /// holds it; `None` for local files.
    pub(super) fn remote_fs(&self, path: &Path) -> Option<Arc<dyn Fs>> {
        match &self.project_for(path)?.source {
            ProjectSource::Remote { fs, fs_root, .. } if path.starts_with(fs_root) => {
                Some(Arc::clone(fs))
            }
            _ => None,
        }
    }

    /// The remote file system of a remote project that `path` belongs to.
    pub(super) fn remote_mapping(&self, path: &Path) -> Option<vireo_remote::RemoteFs> {
        match &self.project_for(path)?.source {
            ProjectSource::Remote { sftp, fs_root, .. } if path.starts_with(fs_root) => {
                Some(sftp.clone())
            }
            _ => None,
        }
    }

    /// The hosts the folders of the window that are on one are on.
    pub(super) fn project_hosts(&self) -> Vec<vireo_remote::RemoteFs> {
        self.projects
            .iter()
            .filter_map(|project| match &project.source {
                ProjectSource::Remote { sftp, .. } => Some(sftp.clone()),
                ProjectSource::Local => None,
            })
            .collect()
    }

    /// Tells the terminal panel where the sessions it starts run: on the host of the folder
    /// they start in, when it is on one. A panel that was only put back with the layout of the
    /// window, and so has the shell of this computer nobody asked for, gets one on the host.
    pub(super) fn sync_terminal_hosts(&mut self, cx: &mut Context<Self>) {
        let hosts = self.project_hosts();
        let root = self.active_root(cx);
        if let Some((terminal, _)) = &self.terminal {
            terminal.update(cx, |panel, cx| {
                panel.set_hosts(hosts);
                if let Some(root) = root {
                    panel.follow_folder(root, cx);
                }
            });
        }
    }

    /// Does what the file tree of the folder `root` asks of the window.
    fn project_panel_event(
        &mut self,
        root: &Path,
        event: &ProjectPanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focused_root = Some(root.to_path_buf());
        match event {
            ProjectPanelEvent::OpenFile { path, focus } => {
                self.open_path(path.clone(), window, cx);
                if !focus && let Some(project) = self.project_at(root) {
                    let handle = project.panel.focus_handle(cx);
                    window.focus(&handle, cx);
                }
            }
            ProjectPanelEvent::Renamed { from, to } => self.follow_rename(from, to, window, cx),
            ProjectPanelEvent::Deleted(path) => self.close_deleted(path, window, cx),
            ProjectPanelEvent::ViewHistory(path) => {
                Self::show_file_history(path.clone(), window, cx);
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
            ProjectPanelEvent::RemoveFromWorkspace => {
                self.remove_folder(root, window, cx);
            }
        }
    }

    /// Shows the search, limited to the files inside `dir`.
    fn find_in_folder(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.project_for(dir) else {
            return;
        };
        let Ok(relative) = dir.strip_prefix(&project.root) else {
            return;
        };
        let root = project.root.clone();
        self.search_panel.update(cx, |panel, cx| {
            panel.scope_to_folder(&root, relative, window, cx);
        });
        self.show_search(&ShowSearch, window, cx);
    }

    /// Opens `root` from `source` as the only folder of this window,
    /// replacing the ones it has.
    pub(super) fn open_project(
        &mut self,
        root: PathBuf,
        source: ProjectSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_nav_folder(Some(&root), cx);
        self.projects.clear();
        self.saved_as = None;
        self.push_project(root, None, source, window, cx);
        self.focused_root = self.projects.first().map(|project| project.root.clone());
        self.roots_changed(RootsChange::Replaced, window, cx);
    }

    /// Follows what the file tree of the folder `root` asks of the window, and, for a folder on
    /// another machine, which folders it has open, to keep them as they change.
    fn watch_panel(
        root: &Path,
        panel: &Entity<ProjectPanel>,
        remote: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        let events = cx.subscribe_in(panel, window, {
            let root = root.to_path_buf();
            move |this, _, event, window, cx| this.project_panel_event(&root, event, window, cx)
        });
        if !remote {
            return events;
        }
        let root = root.to_path_buf();
        Subscription::join(
            events,
            cx.observe(panel, move |this, _, cx| this.explorer_changed(&root, cx)),
        )
    }

    /// Starts listing, indexing and watching the folder `root` and puts it
    /// after the others, without touching the rest of the window: the
    /// caller brings that in line with [`Self::roots_changed`].
    pub(super) fn push_project(
        &mut self,
        root: PathBuf,
        given_name: Option<String>,
        source: ProjectSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let panel_events = Self::watch_panel(&root, &panel, remote_fs.is_some(), window, cx);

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
                    if let Some(project) = this.project_at_mut(index.root()) {
                        project.index = Some(index);
                        cx.notify();
                    }
                    this.update_indexes(cx);
                    this.sync_search_index(cx);
                });
            }
        });

        let (sender, mut receiver) = mpsc::unbounded::<Vec<PathChange>>();
        let watch_targets = remote_fs.is_some().then(WatchTargets::default);
        let watcher = start_watching(&root, &source, watch_targets.as_ref(), sender.clone());
        let changes = cx.spawn_in(window, {
            let root = root.clone();
            async move |this, cx| {
                while let Some(changes) = receiver.next().await {
                    if this
                        .update_in(cx, |this, window, cx| {
                            this.apply_changes(&root, &changes, window, cx);
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        });

        let scm = Self::new_scm_section(&root, window, cx);
        let tests = Self::new_test_section(&root, &source, window, cx);
        let mut tasks = vec![scan, changes];
        if watch_targets.is_some() {
            tasks.push(Self::keep_watch_targets_current(cx));
        }
        self.projects.push(Project {
            root,
            given_name,
            source,
            collapsed: HashSet::new(),
            scm,
            tests,
            git: RootGit::default(),
            panel,
            index: None,
            search_index: SearchIndex::default(),
            queued: Vec::new(),
            updating: false,
            watch_targets,
            ignore,
            changes: sender,
            index_stale: false,
            rescanning: false,
            watcher,
            _panel_events: panel_events,
            _tasks: tasks,
        });
        // A window being brought back lays its folders out as a whole, once they are all open.
        if !self.restoring
            && let Some(root) = self.projects.last().map(|project| project.root.clone())
        {
            self.restore_folder_record(&root, cx);
        }
    }

    /// Takes the queued changes of each folder into its index on a
    /// background thread, so a checkout that touches thousands of files does
    /// not stall the window. The finder keeps the older index until the new
    /// one is ready.
    fn update_indexes(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = self
            .projects
            .iter()
            .map(|project| project.root.clone())
            .collect();
        for root in roots {
            self.update_index(&root, cx);
        }
    }

    fn update_index(&mut self, root: &Path, cx: &mut Context<Self>) {
        let Some(project) = self.project_at_mut(root) else {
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
                let root = index.root().to_path_buf();
                if let Some(project) = this.project_at_mut(&root) {
                    project.index = Some(index);
                    project.updating = false;
                    cx.notify();
                    this.update_index(&root, cx);
                }
            });
        })
        .detach();
    }

    /// Reads a file of a remote folder again and shows it in its editor, and
    /// goes on with `done`, told whether it was read. Edits the editor has by
    /// the time the read is done win, unless `over_edits`, as they do for local
    /// files.
    pub(super) fn reload_remote(
        editor: &Entity<EditorView>,
        fs: &dyn Fs,
        path: PathBuf,
        over_edits: bool,
        window: &Window,
        cx: &mut Context<Self>,
        done: Reloaded,
    ) {
        // Looked at before the file is read: what changes while it is read
        // then reads as a change.
        let (looking, reading) = (fs.metadata(&path), fs.read(&path));
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let facts = looking.await.ok().map(|metadata| disk_facts(&metadata));
            let bytes = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let wanted = {
                    let view = editor.read(cx);
                    (over_edits || !view.editor().is_dirty()) && view.path() == Some(path.as_path())
                };
                let read = match bytes {
                    // The text about to be replaced is kept, if the reload changes it.
                    Ok(bytes) if wanted => {
                        let taken = this.take_text(&editor, cx);
                        let reloaded = editor.update(cx, |view, cx| {
                            view.reload_from_bytes(&bytes, facts, window, cx)
                        });
                        match reloaded {
                            Ok(changed) => {
                                if let Some(taken) = taken.filter(|_| changed) {
                                    taken.keep(Reason::Reloaded);
                                }
                                true
                            }
                            Err(err) => {
                                tracing::debug!(path = %path.display(), "reload failed: {err}");
                                false
                            }
                        }
                    }
                    _ => false,
                };
                done(this, read, window, cx);
            });
        })
        .detach();
    }

    /// Lists the remote folder `root` again for the file index once its files
    /// have stopped changing, one listing at a time.
    fn rescan_remote_index(&mut self, root: &Path, cx: &mut Context<Self>) {
        let Some(project) = self.project_at_mut(root) else {
            return;
        };
        let ProjectSource::Remote { fs, .. } = &project.source else {
            return;
        };
        if project.rescanning || !project.index_stale {
            return;
        }
        project.rescanning = true;
        project.index_stale = false;
        let (fs, ignore, root) = (Arc::clone(fs), project.ignore.clone(), project.root.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REMOTE_RESCAN_DELAY).await;
            let index = cx
                .background_spawn(async move {
                    FileIndex::scan_with_cache(fs, &ignore, &root, REMOTE_INDEX_LIMIT).await
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let root = index.root().to_path_buf();
                if let Some(project) = this.project_at_mut(&root) {
                    project.index = Some(index);
                    project.rescanning = false;
                    cx.notify();
                    this.rescan_remote_index(&root, cx);
                }
            });
        })
        .detach();
    }

    /// Tells a polling remote watcher what to look at: the open files and
    /// the folders the explorer shows open. Runs on a timer, since both
    /// change in many places.
    fn keep_watch_targets_current(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                if this.update(cx, Self::sync_watch_targets).is_err() {
                    break;
                }
                cx.background_executor().timer(WATCH_TARGETS_EVERY).await;
            }
        })
    }

    fn sync_watch_targets(&mut self, cx: &mut Context<Self>) {
        for project in &self.projects {
            let Some(targets) = &project.watch_targets else {
                continue;
            };
            let files = self
                .items
                .iter()
                .filter_map(|item| item.editor.read(cx).path().map(Path::to_path_buf))
                .filter(|path| path.starts_with(&project.root))
                .collect();
            targets.set(files, project.panel.read(cx).expanded_dirs());
        }
    }

    /// Moves open tabs along with a renamed file or folder.
    pub(super) fn follow_rename(
        &mut self,
        from: &Path,
        to: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // References to the file follow it, whether or not it was open.
        self.scratch
            .tracker
            .update(cx, |tracker, cx| tracker.note_rename(from, to, cx));
        let moved: Vec<_> = self
            .hosts()
            .filter_map(|editor| {
                let path = rebase(editor.read(cx).path()?, from, to)?;
                Some((editor.clone(), path))
            })
            .collect();
        for (editor, path) in moved {
            // The language server knew the file by its old name.
            self.lsp_close(&editor);
            editor.update(cx, |view, cx| view.rename_to(path, cx));
            self.lsp_open(&editor, window, cx);
            self.load_git_base(&editor, cx);
            // What it was blamed for belongs to the old name.
            if editor.read(cx).has_blame() {
                self.load_blame(&editor, cx);
            }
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

    /// The connection `session` of the folders on a host was replaced by a new one: what was
    /// waiting on the old one carries on. The watchers start over, since what they ran on the
    /// host ended with the connection, the lists of files and folders are read again, and the
    /// files that are open are read again unless they have edits, which are kept as they are.
    /// Returns the roots of the folders on the session.
    pub(super) fn session_replaced(
        &mut self,
        session: &vireo_remote::Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        for project in &mut self.projects {
            let ProjectSource::Remote { sftp, .. } = &project.source else {
                continue;
            };
            if !sftp.session().is_same(session) {
                continue;
            }
            // The old watcher stops when it is dropped.
            project.watcher = start_watching(
                &project.root,
                &project.source,
                project.watch_targets.as_ref(),
                project.changes.clone(),
            );
            project.index_stale = true;
            project.panel.update(cx, ProjectPanel::refresh);
            roots.push(project.root.clone());
        }
        for root in &roots {
            self.rescan_remote_index(root, cx);
            self.refresh_git_of(root, cx);
        }
        let open: Vec<_> = self
            .items
            .iter()
            .map(|item| item.editor.clone())
            .filter(|editor| !editor.read(cx).editor().is_dirty())
            .filter_map(|editor| {
                let path = editor.read(cx).path()?.to_path_buf();
                let fs = self.remote_fs(&path)?;
                roots
                    .iter()
                    .any(|root| path.starts_with(root))
                    .then_some((editor, path, fs))
            })
            .collect();
        for (editor, path, fs) in open {
            Self::reload_remote(
                &editor,
                fs.as_ref(),
                path,
                false,
                window,
                cx,
                Box::new(|_, _, _, _| {}),
            );
        }
        roots
    }

    /// Takes in what other programs changed in the folder `root`.
    fn apply_changes(
        &mut self,
        root: &Path,
        changes: &[PathChange],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.project_at_mut(root) else {
            return;
        };
        if matches!(project.source, ProjectSource::Remote { .. }) {
            // The index applies changes by looking at the local disk, which
            // a remote folder is not on; it is listed again instead.
            project.index_stale |= changes
                .iter()
                .any(|change| change.kind != ChangeKind::Modified);
            self.rescan_remote_index(root, cx);
        } else {
            project.queued.extend_from_slice(changes);
            self.refresh_search_index(root, changes, cx);
            self.update_index(root, cx);
        }
        self.project_files_changed(changes, window, cx);
        crate::extensions::system::files_changed(changes, cx);
        // Chips that point at files that were made or deleted look at them again.
        if changes
            .iter()
            .any(|change| change.kind != ChangeKind::Modified)
        {
            self.scratch
                .tracker
                .update(cx, crate::scratchpad::RefTracker::files_changed);
        }
        self.browsers_files_changed(changes, cx);
        self.surfaces_files_changed(changes, window, cx);
        self.refresh_git_of(root, cx);
        let Some(project) = self.project_at(root) else {
            return;
        };
        project
            .panel
            .update(cx, |panel, cx| panel.apply_changes(changes, cx));

        self.follow_external_renames(changes, window, cx);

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
            if let Some(fs) = self.remote_fs(&change.path) {
                let path = change.path.clone();
                Self::reload_remote(
                    &editor,
                    fs.as_ref(),
                    path,
                    false,
                    window,
                    cx,
                    Box::new(|_, _, _, _| {}),
                );
                continue;
            }
            self.reload_from_disk(&editor, window, cx);
        }
        cx.notify();
    }
}

// Starts the watcher for a folder: the operating system's for a local one,
/// the host's for a remote one. Changes go to `sender`. Failing is not an
/// error: the folder is then not watched.
fn start_watching(
    root: &Path,
    source: &ProjectSource,
    targets: Option<&WatchTargets>,
    sender: mpsc::UnboundedSender<Vec<PathChange>>,
) -> Option<Watching> {
    let deliver = move |changes| {
        let _ = sender.unbounded_send(changes);
    };
    let started: Result<Watching, String> = match (source, targets) {
        (ProjectSource::Remote { sftp, .. }, Some(targets)) => sftp
            .watch(root, targets.clone(), deliver)
            .map(|watcher| Box::new(watcher) as Watching)
            .map_err(|err| err.to_string()),
        _ => ProjectWatcher::new(root, deliver)
            .map(|watcher| Box::new(watcher) as Watching)
            .map_err(|err| err.to_string()),
    };
    started
        .inspect_err(|err| tracing::warn!(root = %root.display(), "file watching is off: {err}"))
        .ok()
}

/// How the text of a folder's files is searched.
pub(super) fn text_search(
    root: &Path,
    source: &ProjectSource,
    index: &SearchIndex,
) -> Option<Arc<dyn TextSearch>> {
    match source {
        ProjectSource::Local => Some(Arc::new(LocalSearch::new(
            root.to_path_buf(),
            index.handle(),
        ))),
        ProjectSource::Remote { sftp, .. } => sftp
            .text_search(root)
            .map(|search| Arc::new(search) as Arc<dyn TextSearch>),
    }
}

/// `canonicalize` on Windows returns `\\?\C:\...` paths, which are valid but
/// read badly in the interface and do not compare equal to paths from
/// dialogs; this turns them back into ordinary paths.
pub(crate) fn strip_verbatim(path: PathBuf) -> PathBuf {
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

/// Whether opening `root` would only open again the one folder the window has, which is
/// left as it is rather than closed and read anew.
fn reopens_only_folder(roots: &[&Path], root: &Path) -> bool {
    !is_workspace_file(root) && matches!(roots, [only] if *only == root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_a_window_has_is_not_opened_over_itself() {
        let here = Path::new("work/app");
        assert!(reopens_only_folder(&[here], here));
        assert!(!reopens_only_folder(&[here], Path::new("work/other")));
        // A window of several folders is replaced by one of them.
        assert!(!reopens_only_folder(&[here, Path::new("work/lib")], here));
        assert!(!reopens_only_folder(&[], here));
        // A workspace file is opened, even when it lists only this folder.
        let file = Path::new("work/app/app.vireo-workspace");
        if is_workspace_file(file) {
            assert!(!reopens_only_folder(&[file], file));
        }
    }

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
