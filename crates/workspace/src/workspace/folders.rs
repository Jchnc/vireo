//! The folders of the window, one or several: which folder a path or a
//! command belongs to, adding, removing and reordering folders, and the
//! workspace file the folders are kept in.
//!
//! A window with one folder and no workspace file works as it always did.
//! Adding a folder makes it a workspace of several, which can be saved to a
//! `.vireo-workspace` file and opened again from it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value};
use vireo_extensions::Event;
use vireo_ui::confirm::{Prompt, alert, confirm};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, PathPromptOptions, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use super::project::{Project, ProjectSource, strip_verbatim, text_search};
use super::sidebar::SidebarView;
use super::welcome::display_path;
use crate::actions::{
    AddFolderToWorkspace, OpenWorkspaceFile, RemoveFolderFromWorkspace, SaveWorkspaceAs,
};
use crate::extensions;
use crate::go_to::files::Folders;
use crate::quick_input::{QuickInputOptions, QuickItem};
use crate::roots;
use crate::search_panel::SearchRoot;
use crate::windows::{self, Placement};
use crate::workspace_file::{self, EXTENSION, FolderEntry, WorkspaceFile};

/// Characters of a folder's path shown beside its name in a list.
const DETAIL_WIDTH: usize = 56;

/// How the folders of the window changed, which decides what the rest of the
/// window has to do about it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RootsChange {
    /// There are other folders, or none: everything starts over.
    Replaced,
    /// A folder joined the others.
    Added,
    /// A folder left the others.
    Removed,
    /// The folders keep their places in the explorer's order only.
    Reordered,
}

/// The workspace file the folders of the window are kept in.
pub(super) struct SavedWorkspace {
    pub(super) file: PathBuf,
    /// The settings the file holds, which apply to every folder.
    pub(super) settings: Map<String, Value>,
}

impl Workspace {
    // --- Which folder -----------------------------------------------------

    /// The folder `root`, when the window has it open.
    pub(super) fn project_at(&self, root: &Path) -> Option<&Project> {
        self.projects.iter().find(|project| project.root == root)
    }

    pub(super) fn project_at_mut(&mut self, root: &Path) -> Option<&mut Project> {
        self.projects
            .iter_mut()
            .find(|project| project.root == root)
    }

    /// The folder that holds `path`: the innermost when folders lie inside
    /// one another.
    pub(super) fn project_for(&self, path: &Path) -> Option<&Project> {
        let at = roots::innermost(
            self.projects.iter().map(|project| project.root.as_path()),
            path,
        )?;
        self.projects.get(at)
    }

    /// The root of the folder that holds `path`.
    pub(crate) fn root_for(&self, path: &Path) -> Option<&Path> {
        self.project_for(path).map(|project| project.root.as_path())
    }

    /// The first folder, which the commands that cannot ask which folder
    /// they are for fall back to, and which the settings of the window and
    /// its history are kept under.
    pub(crate) fn project_root(&self) -> Option<&Path> {
        self.projects.first().map(|project| project.root.as_path())
    }

    /// Whether the window has several folders to tell apart.
    pub(crate) fn has_several_folders(&self) -> bool {
        self.projects.len() > 1
    }

    /// The folder that commands without a file in their request are for:
    /// the one that holds the file being edited, else the one last worked
    /// in, else the first. In the Source Control view the folder whose
    /// section was last used comes first, since that is where the user is.
    pub(super) fn active_project(&self, cx: &Context<Self>) -> Option<&Project> {
        let focused = || {
            self.focused_root
                .as_deref()
                .and_then(|root| self.project_at(root))
        };
        let scm = self.sidebar.visible && self.sidebar.view == SidebarView::SourceControl;
        let of_file = || {
            let path = self.active_editor()?.read(cx).path()?;
            self.project_for(path)
        };
        let chosen = if scm {
            focused().or_else(of_file)
        } else {
            of_file().or_else(focused)
        };
        chosen.or_else(|| self.projects.first())
    }

    /// The root of [`Self::active_project`].
    pub(super) fn active_root(&self, cx: &Context<Self>) -> Option<PathBuf> {
        self.active_project(cx).map(|project| project.root.clone())
    }

    /// What each folder is called, in the order of the folders: the name the
    /// workspace file gave it, else its own, told apart when they read the
    /// same; a folder on another computer adds the host.
    pub(super) fn folder_names(&self) -> Vec<String> {
        let given: Vec<_> = self
            .projects
            .iter()
            .map(|project| (project.root.clone(), project.given_name.clone()))
            .collect();
        roots::display_names(&given)
            .into_iter()
            .zip(&self.projects)
            .map(|(name, project)| match &project.source {
                ProjectSource::Remote { label, .. } => format!("{name} [{label}]"),
                ProjectSource::Local => name,
            })
            .collect()
    }

    /// What `root` is called.
    pub(super) fn folder_name_of(&self, root: &Path) -> Option<String> {
        let at = self
            .projects
            .iter()
            .position(|project| project.root == root)?;
        self.folder_names().into_iter().nth(at)
    }

    /// The name of the saved workspace, when the window has one.
    pub(super) fn workspace_name(&self) -> Option<String> {
        self.saved_as
            .as_ref()
            .map(|saved| workspace_file::name_of(&saved.file))
    }

    /// What the title and the list of windows call the window's folders: the
    /// workspace's name, or the first folder with how many others there are.
    pub(super) fn folder_name(&self) -> Option<String> {
        roots::title_of(self.workspace_name().as_deref(), &self.folder_names())
    }

    /// `path` as the go-to picker names it: relative to the folder that holds it, with `/`
    /// separators, and the folder's name before it when the window has several.
    pub(super) fn picked_path(&self, path: &Path) -> Option<String> {
        let relative = self.relative_to_project(path)?;
        if !self.has_several_folders() {
            return Some(relative);
        }
        let at = roots::innermost(
            self.projects.iter().map(|project| project.root.as_path()),
            path,
        )?;
        let name = self.folder_names().into_iter().nth(at)?;
        Some(format!("{name}/{relative}"))
    }

    /// The folders the go-to picker's paths belong to.
    pub(super) fn picker_folders(&self) -> Folders {
        match self.projects.as_slice() {
            [] => Folders::single(PathBuf::new()),
            [only] => Folders::single(only.root.clone()),
            projects => Folders::several(
                self.folder_names()
                    .into_iter()
                    .zip(projects)
                    .map(|(name, project)| (name, project.root.clone()))
                    .collect(),
            ),
        }
    }

    /// Every file of the folders as the picker names it, sorted: the paths
    /// of the folder, or with several folders, each behind its folder's name.
    pub(super) fn picker_paths(&self) -> Arc<[Arc<str>]> {
        let paths_of = |project: &Project| -> Vec<Arc<str>> {
            project
                .index
                .as_ref()
                .map(|index| index.paths().to_vec())
                .unwrap_or_default()
        };
        match self.projects.as_slice() {
            [] => Arc::from([]),
            [only] => paths_of(only).into(),
            projects => {
                let mut all: Vec<Arc<str>> = Vec::new();
                for (name, project) in self.folder_names().iter().zip(projects) {
                    all.extend(
                        paths_of(project)
                            .iter()
                            .map(|path| Arc::from(format!("{name}/{path}"))),
                    );
                }
                all.sort_unstable();
                all.into()
            }
        }
    }

    /// What the history of Back and Forward is kept under: the workspace
    /// file, or else the first folder.
    pub(super) fn nav_key(&self) -> Option<PathBuf> {
        self.saved_as
            .as_ref()
            .map(|saved| saved.file.clone())
            .or_else(|| self.project_root().map(Path::to_path_buf))
    }

    /// The folders as a workspace file lists them.
    fn folder_entries(&self) -> Vec<FolderEntry> {
        self.projects
            .iter()
            .map(|project| FolderEntry {
                path: project.root.clone(),
                name: project.given_name.clone(),
            })
            .collect()
    }

    // --- Following a change -----------------------------------------------

    /// Brings what depends on the folders in line with them after they
    /// changed as `change` says.
    pub(super) fn roots_changed(
        &mut self,
        change: RootsChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.projects.is_empty() && change != RootsChange::Reordered {
            self.sidebar.visible = true;
        }
        // A folder can only be taken out of a workspace that has others.
        let removable = self.has_several_folders();
        for project in &self.projects {
            project
                .panel
                .update(cx, |panel, _| panel.set_removable(removable));
            project
                .scm
                .panel
                .update(cx, |panel, cx| panel.set_compact(removable, cx));
            project
                .tests
                .panel
                .update(cx, |panel, cx| panel.set_compact(removable, cx));
        }
        self.sync_search(cx);
        self.sync_terminal_hosts(cx);
        self.refresh_git(cx);
        if matches!(change, RootsChange::Replaced | RootsChange::Removed) {
            self.reset_tasks(cx);
            self.lsp_restart(window, cx);
        }
        if change != RootsChange::Reordered {
            self.reset_testing(cx);
            self.reset_debug(cx);
            self.reset_bookmarks(cx);
            self.reload_folder_settings(false, window, cx);
        }
        // Scripts read which folders are open, and they were told before this change.
        self.publish_to_extensions(cx);
        extensions::emit(Event::FoldersChanged, cx);
        self.save_session(cx);
        self.sync_window_title(window, cx);
        cx.notify();
    }

    /// Has the search panel search the folders there are now, each with its
    /// own root, and name them in its results.
    pub(super) fn sync_search(&mut self, cx: &mut Context<Self>) {
        let roots = self.search_roots();
        self.search_panel
            .update(cx, |panel, cx| panel.set_search(roots, cx));
        self.sync_todo(cx);
    }

    /// The folders that can be searched, each with how it is searched and what the results call
    /// it.
    pub(super) fn search_roots(&self) -> Vec<SearchRoot> {
        self.folder_names()
            .into_iter()
            .zip(&self.projects)
            .filter_map(|(name, project)| {
                let search = text_search(&project.root, &project.source, &project.search_index)?;
                Some(SearchRoot {
                    name,
                    root: project.root.clone(),
                    search,
                })
            })
            .collect()
    }

    // --- Adding, removing and ordering -----------------------------------

    /// Asks which folders to add to the workspace and adds them.
    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn add_folder_to_workspace(
        &mut self,
        _: &AddFolderToWorkspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                for path in paths {
                    this.add_folder(path, window, cx);
                }
            });
        })
        .detach();
    }

    /// Adds the folder `path` after the others; a window without folders
    /// opens it as its only one.
    pub(super) fn add_folder(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = std::fs::canonicalize(&path)
            .map(strip_verbatim)
            .unwrap_or(path);
        let roots: Vec<&Path> = self
            .projects
            .iter()
            .map(|project| project.root.as_path())
            .collect();
        if let Some(reason) = roots::refusal(&roots, &path) {
            alert(window, cx, "The folder could not be added.", &reason);
            return;
        }
        if self.projects.is_empty() {
            self.set_project(path, window, cx);
            return;
        }
        self.push_project(path.clone(), None, ProjectSource::Local, window, cx);
        self.focused_root = Some(path);
        self.roots_changed(RootsChange::Added, window, cx);
    }

    /// Asks which folder to take out of the workspace.
    pub(super) fn remove_folder_from_workspace(
        &mut self,
        _: &RemoveFolderFromWorkspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pick_root(
            "Select the folder to remove from the workspace",
            window,
            cx,
            |this, root, window, cx| this.remove_folder(&root, window, cx),
        );
    }

    /// Takes the folder `root` out of the workspace. Its files stay on the
    /// disk, and the tabs of its files stay open.
    pub(super) fn remove_folder(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self
            .projects
            .iter()
            .position(|project| project.root == root)
        else {
            return;
        };
        let running = self.running_task_labels_in(root);
        if running.is_empty() {
            self.take_folder_out(at, window, cx);
            return;
        }
        let name = self.folder_name_of(root).unwrap_or_default();
        let answer = confirm(
            window,
            cx,
            Prompt::new(format!("Remove {name} and stop its tasks?"))
                .message(super::tasks::running_tasks_message(&running))
                .primary("Remove Folder"),
        );
        let root = root.to_path_buf();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.accepted() {
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Some(at) = this.projects.iter().position(|p| p.root == root) {
                        this.take_folder_out(at, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn take_folder_out(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let removed = self.projects.remove(at);
        self.stop_tasks_in(&removed.root, cx);
        if self.focused_root.as_ref() == Some(&removed.root) {
            self.focused_root = self.projects.first().map(|project| project.root.clone());
        }
        if self.projects.is_empty() {
            self.saved_as = None;
            self.change_nav_folder(None, cx);
        }
        self.roots_changed(RootsChange::Removed, window, cx);
    }

    /// Moves the folder `root` to the place of the folder `onto` in the
    /// explorer, the folders in between making way.
    pub(super) fn move_folder(
        &mut self,
        root: &Path,
        onto: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = |path: &Path| {
            self.projects
                .iter()
                .position(|project| project.root == path)
        };
        let (Some(from), Some(to)) = (at(root), at(onto)) else {
            return;
        };
        if from == to {
            return;
        }
        roots::move_item(&mut self.projects, from, to);
        self.roots_changed(RootsChange::Reordered, window, cx);
    }

    /// Folds the section of `root` in the sidebar's `view` away, or unfolds it.
    pub(super) fn toggle_folder_section(
        &mut self,
        root: &Path,
        view: SidebarView,
        cx: &mut Context<Self>,
    ) {
        if let Some(project) = self.project_at_mut(root)
            && !project.collapsed.remove(&view)
        {
            project.collapsed.insert(view);
        }
        cx.notify();
    }

    /// Runs `then` with a folder of the window: the only one, or the one
    /// chosen from a list.
    pub(super) fn pick_root(
        &mut self,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Window, &mut Context<Self>) + 'static,
    ) {
        match self.projects.as_slice() {
            [] => {
                window.push_notification(Toast::info("Open a folder first."), cx);
            }
            [only] => {
                let root = only.root.clone();
                then(self, root, window, cx);
            }
            projects => {
                let home = vireo_platform::home_dir();
                let items = self
                    .folder_names()
                    .into_iter()
                    .zip(projects)
                    .map(|(name, project)| QuickItem {
                        icon: Some(IconName::Folder),
                        label: name.into(),
                        detail: display_path(&project.root, home.as_deref(), DETAIL_WIDTH).into(),
                        ..QuickItem::default()
                    })
                    .collect();
                let roots: Vec<PathBuf> = projects.iter().map(|p| p.root.clone()).collect();
                let options = QuickInputOptions {
                    placeholder: placeholder.into(),
                    items,
                    empty_text: Some("No matching folders".into()),
                    ..QuickInputOptions::default()
                };
                self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
                    if let Some(root) = item.and_then(|index| roots.get(index)) {
                        then(this, root.clone(), window, cx);
                    }
                });
            }
        }
    }

    // --- Workspace files ---------------------------------------------------

    /// Asks where to save the folders as a workspace file, and saves it.
    pub(super) fn save_workspace_as(
        &mut self,
        _: &SaveWorkspaceAs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = self.project_root().map(Path::to_path_buf) else {
            window.push_notification(Toast::info("Open a folder first."), cx);
            return;
        };
        let (directory, name) = match &self.saved_as {
            Some(saved) => (
                saved.file.parent().map(Path::to_path_buf),
                Some(file_name_of(&saved.file)),
            ),
            None => (
                first.parent().map(Path::to_path_buf),
                first
                    .file_name()
                    .map(|name| format!("{}.{EXTENSION}", name.to_string_lossy())),
            ),
        };
        let directory = directory.or_else(std::env::home_dir).unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&directory, name.as_deref());
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut file))) = chosen.await else {
                return;
            };
            if !workspace_file::is_workspace_file(&file) {
                let mut name = file.as_os_str().to_owned();
                name.push(format!(".{EXTENSION}"));
                file = PathBuf::from(name);
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.write_workspace(file, window, cx);
            });
        })
        .detach();
    }

    /// Writes the folders to `file` and keeps the window tied to it.
    fn write_workspace(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self
            .saved_as
            .as_ref()
            .map(|saved| saved.settings.clone())
            .unwrap_or_default();
        let content = WorkspaceFile {
            folders: self.folder_entries(),
            settings: settings.clone(),
        };
        let Some(directory) = file.parent() else {
            return;
        };
        if let Err(err) = std::fs::write(&file, content.to_text(directory)) {
            alert(
                window,
                cx,
                "The workspace could not be saved.",
                &err.to_string(),
            );
            return;
        }
        let file = std::fs::canonicalize(&file)
            .map(strip_verbatim)
            .unwrap_or(file);
        self.remember_recent_folder(&file);
        self.saved_as = Some(SavedWorkspace { file, settings });
        self.reload_folder_settings(false, window, cx);
        self.save_session(cx);
        self.sync_window_title(window, cx);
        window.push_notification(Toast::success("Workspace saved."), cx);
        cx.notify();
    }

    /// Asks which workspace file to open.
    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn open_workspace_file_action(
        &mut self,
        _: &OpenWorkspaceFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open Workspace".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(file) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if workspace_file::is_workspace_file(&file) {
                    this.open_chosen_folder(&file, window, cx);
                } else {
                    alert(
                        window,
                        cx,
                        "That is not a workspace file.",
                        &format!("Workspace files end in .{EXTENSION}."),
                    );
                }
            });
        })
        .detach();
    }

    /// Opens the workspace file `file` as the folders of this window,
    /// replacing the ones it has.
    pub(crate) fn open_workspace_here(
        &mut self,
        file: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = std::fs::canonicalize(&file)
            .map(strip_verbatim)
            .unwrap_or(file);
        let Some(directory) = file.parent() else {
            return;
        };
        let parsed = std::fs::read_to_string(&file)
            .map_err(|err| err.to_string())
            .and_then(|text| WorkspaceFile::parse(&text, directory));
        let content = match parsed {
            Ok(content) => content,
            Err(reason) => {
                alert(
                    window,
                    cx,
                    &format!("{} could not be opened.", file_name_of(&file)),
                    &reason,
                );
                return;
            }
        };
        self.remember_recent_folder(&file);
        self.show_workspace(file, content, window, cx);
    }

    /// Shows the folders `content` lists as the workspace kept in `file`.
    pub(super) fn show_workspace(
        &mut self,
        file: PathBuf,
        content: WorkspaceFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let WorkspaceFile { folders, settings } = content;
        let key = Some(file.clone());
        self.change_nav_folder(key.as_deref(), cx);
        self.projects.clear();
        let mut skipped = Vec::new();
        for folder in folders {
            if !folder.path.is_dir() {
                skipped.push(folder.path.display().to_string());
                continue;
            }
            let path = std::fs::canonicalize(&folder.path)
                .map(strip_verbatim)
                .unwrap_or(folder.path);
            self.push_project(path, folder.name, ProjectSource::Local, window, cx);
        }
        self.saved_as = Some(SavedWorkspace { file, settings });
        self.focused_root = self.projects.first().map(|project| project.root.clone());
        self.roots_changed(RootsChange::Replaced, window, cx);
        if !skipped.is_empty() {
            window.push_notification(
                Toast::warning(skipped.join("\n")).title("Some folders of the workspace are gone"),
                cx,
            );
        }
    }

    /// The workspace file was saved from an editor: its settings apply, and its folders
    /// replace the window's when they changed.
    pub(super) fn workspace_file_saved(
        &mut self,
        file: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(directory) = file.parent() else {
            return;
        };
        let parsed = std::fs::read_to_string(file)
            .map_err(|err| err.to_string())
            .and_then(|text| WorkspaceFile::parse(&text, directory));
        let content = match parsed {
            Ok(content) => content,
            Err(reason) => {
                alert(
                    window,
                    cx,
                    &format!("{} has a mistake.", file_name_of(file)),
                    &format!("{reason} The workspace stays as it was."),
                );
                return;
            }
        };
        if content.folders == self.folder_entries() {
            if let Some(saved) = &mut self.saved_as {
                saved.settings = content.settings;
            }
            self.reload_folder_settings(false, window, cx);
        } else {
            self.show_workspace(file.to_path_buf(), content, window, cx);
        }
    }

    /// Opens the folders of a window as they were left: the workspace file
    /// when there is one, else the folders as listed.
    pub(super) fn reopen_folders(
        &mut self,
        workspace: Option<&Path>,
        folders: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(file) = workspace.filter(|file| file.is_file()) {
            self.open_workspace_here(file.to_path_buf(), window, cx);
            return;
        }
        let mut folders = folders.iter().cloned();
        let Some(first) = folders.next() else {
            return;
        };
        self.set_project(first, window, cx);
        for folder in folders {
            if folder.is_dir() {
                self.add_folder(folder, window, cx);
            }
        }
    }

    /// Opens `root` or the workspace file `root` in this window or another,
    /// as the settings say; one that is open somewhere is brought forward.
    pub(super) fn place_folder_or_workspace(
        &mut self,
        path: &Path,
        new_window: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_new = new_window.unwrap_or_else(|| {
            crate::settings::settings(cx)
                .window
                .open_folders_in_new_window
                .in_new_window(self.is_blank())
        });
        match windows::place_folder(path, self.window, in_new, cx) {
            Placement::Here(path) => self.open_folder_here(path, window, cx),
            Placement::Shown => {}
        }
    }
}

/// The name of a file, for what the user is told of it.
fn file_name_of(file: &Path) -> String {
    file.file_name().map_or_else(
        || file.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}
