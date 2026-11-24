//! File tree of the open folder.
//!
//! Directories are listed lazily, one level at a time, when first expanded,
//! so opening a large folder costs no more than listing its top level.
//!
//! Files and folders are created, renamed and deleted from the tree itself:
//! the name is typed into an input inside the row, as in other editors.

mod names;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use vireo_fs::Fs;
use vireo_project::{DirEntry, EntryKind, IgnoreCache, PathChange, list_dir, list_dir_with};
// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::FileIcon;
use vireo_ui::form::{FieldSize, TextField};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, IconName, Theme};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, Hsla, InteractiveElement as _, IntoElement, KeyBinding, MouseButton,
    ParentElement as _, PromptLevel, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, UniformListScrollHandle,
    WeakEntity, Window, actions, deferred, div, px, uniform_list,
};
use vireo_ui::list::{Disclosure, ListRow};
use vireo_ui::menu::{ContextMenuExt as _, Menu, MenuItem};

use crate::drag::{DragChip, DraggedFile};
use crate::file_icons;

use self::names::{
    NameProblem, Rules, check_name, differs_only_by_case, rebase, relative_path, rename_selection,
    target_dir,
};

const KEY_CONTEXT: &str = "ProjectPanel";
// While a name is typed the tree's own keys (space, arrows, F2, Delete) must
// leave the input alone, so the panel switches to a context without them.
const EDIT_CONTEXT: &str = "ProjectPanelEdit";
const ROW_HEIGHT: f32 = 24.0;
/// How much of its color the icon of an ignored file keeps, as its name is muted.
const IGNORED_ICON: f32 = 0.6;
const INDENT: f32 = 12.0;

actions!(
    project_panel,
    [
        SelectPrevious,
        SelectNext,
        Expand,
        Collapse,
        Confirm,
        Rename,
        Delete,
        CancelEdit
    ]
);

pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("right", Expand, context),
        KeyBinding::new("left", Collapse, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("space", Confirm, context),
        KeyBinding::new("f2", Rename, context),
        KeyBinding::new("delete", Delete, context),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-backspace", Delete, context),
        KeyBinding::new("enter", Confirm, Some(EDIT_CONTEXT)),
        KeyBinding::new("escape", CancelEdit, Some(EDIT_CONTEXT)),
    ]);
}

/// What the tree asks of the workspace, or reports to it.
pub(crate) enum ProjectPanelEvent {
    /// Open a file in the editor. `focus` is false for a single click with
    /// the keyboard still in the tree.
    OpenFile { path: PathBuf, focus: bool },
    /// A file or folder was renamed on disk. Open files under `from` now
    /// live under `to`.
    Renamed { from: PathBuf, to: PathBuf },
    /// A file or folder was deleted from disk, with everything inside it.
    Deleted(PathBuf),
    /// List the commits that changed a file.
    ViewHistory(PathBuf),
    /// Open a Markdown file with its preview beside it.
    OpenPreview(PathBuf),
}

#[derive(Debug, Clone, PartialEq)]
struct Row {
    path: PathBuf,
    name: SharedString,
    depth: usize,
    is_dir: bool,
    ignored: bool,
    expanded: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NewKind {
    File,
    Folder,
}

#[derive(Debug, Clone)]
enum EditKind {
    New { dir: PathBuf, kind: NewKind },
    Rename { path: PathBuf },
}

/// A name being typed into the tree.
struct Edit {
    kind: EditKind,
    input: Entity<InputState>,
    error: Option<SharedString>,
    // The file system call is under way; the edit ends when it answers.
    busy: bool,
    _subscriptions: [Subscription; 2],
}

/// What a context menu was opened on.
#[derive(Debug, Clone)]
struct Target {
    path: PathBuf,
    is_dir: bool,
    /// The empty area below the rows, standing for the root folder.
    is_root: bool,
}

enum Op {
    CreateFile(PathBuf),
    CreateDir(PathBuf),
    Rename {
        from: PathBuf,
        to: PathBuf,
        check_target: bool,
    },
}

enum OpError {
    Exists,
    Io(io::Error),
}

impl From<io::Error> for OpError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// The tree view over one folder.
pub(crate) struct ProjectPanel {
    root: PathBuf,
    /// Version control state of the folder, for coloring names.
    git: Option<vireo_git::Status>,
    /// Set for folders on another file system, listed through it; local
    /// folders use the faster direct listing.
    remote: Option<(Arc<dyn Fs>, IgnoreCache)>,
    // Children of every directory listed so far, including collapsed ones,
    // so that collapsing and expanding again is instant.
    children: HashMap<PathBuf, Arc<[DirEntry]>>,
    expanded: HashSet<PathBuf>,
    rows: Vec<Row>,
    selected: Option<PathBuf>,
    active_file: Option<PathBuf>,
    edit: Option<Edit>,
    /// Where the row for a new item goes: the index in `rows` it is shown
    /// before, and its depth. Kept apart from `rows` so keyboard navigation
    /// never lands on it.
    new_slot: Option<(usize, usize)>,
    /// A path to scroll to once its directory is listed.
    reveal: Option<PathBuf>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<ProjectPanelEvent> for ProjectPanel {}

impl Focusable for ProjectPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ProjectPanel {
    pub(crate) fn new(
        root: PathBuf,
        remote: Option<(Arc<dyn Fs>, IgnoreCache)>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            expanded: HashSet::from([root.clone()]),
            root: root.clone(),
            git: None,
            remote,
            children: HashMap::new(),
            rows: Vec::new(),
            selected: None,
            active_file: None,
            edit: None,
            new_slot: None,
            reveal: None,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        };
        this.load(root, cx);
        this
    }

    fn fs(&self) -> Arc<dyn Fs> {
        self.remote
            .as_ref()
            .map_or_else(vireo_fs::local, |(fs, _)| Arc::clone(fs))
    }

    fn rules(&self) -> Rules {
        Rules::new(self.remote.is_some())
    }

    /// Lists `dir` in the background and rebuilds the rows when done.
    fn load(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let remote = self.remote.clone();
        let task = cx.background_spawn({
            let dir = dir.clone();
            async move {
                match remote {
                    Some((fs, cache)) => list_dir_with(fs.as_ref(), &cache, &root, &dir).await,
                    None => list_dir(&root, &dir),
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let entries = match task.await {
                Ok(entries) => entries,
                Err(err) => {
                    tracing::debug!(dir = %dir.display(), "cannot list directory: {err}");
                    Vec::new()
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.children.insert(dir, entries.into());
                this.rebuild_rows();
                this.scroll_to_reveal();
                cx.notify();
            });
        })
        .detach();
    }

    fn rebuild_rows(&mut self) {
        self.rows = build_rows(&self.root, &self.children, &self.expanded);
        self.new_slot = match self.edit.as_ref().map(|edit| &edit.kind) {
            Some(EditKind::New { dir, .. }) => new_row_slot(&self.rows, &self.root, dir),
            _ => None,
        };
    }

    fn scroll_to_reveal(&mut self) {
        let Some(path) = &self.reveal else {
            return;
        };
        if let Some(index) = self.rows.iter().position(|row| &row.path == path) {
            self.scroll_to_row(index);
            self.reveal = None;
        }
    }

    /// Row count including the one for the item being created.
    fn item_count(&self) -> usize {
        self.rows.len() + usize::from(self.new_slot.is_some())
    }

    /// Index in the list of the row at `index` in `rows`.
    fn display_index(&self, index: usize) -> usize {
        match self.new_slot {
            Some((at, _)) if index >= at => index + 1,
            _ => index,
        }
    }

    fn scroll_to_row(&self, index: usize) {
        self.scroll
            .scroll_to_item(self.display_index(index), ScrollStrategy::Nearest);
    }

    fn set_expanded(&mut self, dir: &Path, expanded: bool, cx: &mut Context<Self>) {
        if expanded {
            self.expanded.insert(dir.to_path_buf());
            if self.children.contains_key(dir) {
                self.rebuild_rows();
            } else {
                self.load(dir.to_path_buf(), cx);
            }
        } else {
            self.expanded.remove(dir);
            self.rebuild_rows();
        }
        cx.notify();
    }

    /// Expands `dir` and the folders above it, listing those not loaded yet.
    fn expand_to(&mut self, dir: &Path, cx: &mut Context<Self>) {
        for ancestor in dir.ancestors() {
            if ancestor == self.root || !ancestor.starts_with(&self.root) {
                break;
            }
            if self.expanded.insert(ancestor.to_path_buf()) && !self.children.contains_key(ancestor)
            {
                self.load(ancestor.to_path_buf(), cx);
            }
        }
    }

    /// Highlights the file shown in the editor and expands its folders.
    /// Colors names by their version control state.
    pub(crate) fn set_git_status(
        &mut self,
        status: Option<vireo_git::Status>,
        cx: &mut Context<Self>,
    ) {
        self.git = status;
        cx.notify();
    }

    fn git_state(&self, row: &Row) -> Option<vireo_git::FileStatus> {
        let status = self.git.as_ref()?;
        if row.is_dir {
            status.dir_status(&row.path)
        } else {
            status.file_status(&row.path)
        }
    }

    pub(crate) fn set_active_file(&mut self, path: Option<&Path>, cx: &mut Context<Self>) {
        let path = path.filter(|path| path.starts_with(&self.root));
        if self.active_file.as_deref() == path {
            return;
        }
        self.active_file = path.map(Path::to_path_buf);
        if let Some(path) = path {
            if let Some(parent) = path.parent() {
                self.expand_to(parent, cx);
            }
            self.selected = Some(path.to_path_buf());
            self.rebuild_rows();
            if let Some(index) = self.rows.iter().position(|row| row.path == path) {
                self.scroll_to_row(index);
            }
        }
        cx.notify();
    }

    /// Re-lists the loaded directories that the changes touched.
    pub(crate) fn apply_changes(&mut self, changes: &[PathChange], cx: &mut Context<Self>) {
        let mut dirs = HashSet::new();
        let mut listed = Vec::new();
        for change in changes {
            if let Some(parent) = change.path.parent()
                && self.children.contains_key(parent)
            {
                dirs.insert(parent.to_path_buf());
            }
            if self.children.contains_key(&change.path) || self.expanded.contains(&change.path) {
                listed.push(change.path.clone());
            }
        }
        for dir in dirs {
            self.load(dir, cx);
        }
        if !listed.is_empty() {
            Self::forget_missing(listed, cx);
        }
    }

    /// Drops what is cached of the folders among `paths` that no longer
    /// exist, and of everything inside them. Looks at the disk in the
    /// background, since a burst of changes can name thousands of paths.
    fn forget_missing(paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let missing = cx.background_spawn(async move {
            paths
                .into_iter()
                .filter(|path| !path.exists())
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let missing = missing.await;
            if missing.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                for path in &missing {
                    this.children.retain(|dir, _| !dir.starts_with(path));
                    this.expanded.retain(|dir| !dir.starts_with(path));
                }
                this.rebuild_rows();
                cx.notify();
            });
        })
        .detach();
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.rows.iter().position(|row| &row.path == selected)
    }

    fn select_index(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(index) {
            self.selected = Some(row.path.clone());
            self.scroll_to_row(index);
            cx.notify();
        }
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        let index = self
            .selected_index()
            .map_or(0, |index| index.saturating_sub(1));
        self.select_index(index, cx);
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        let index = self.selected_index().map_or(0, |index| {
            (index + 1).min(self.rows.len().saturating_sub(1))
        });
        self.select_index(index, cx);
    }

    fn expand(&mut self, _: &Expand, _: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.selected_index() else {
            return;
        };
        let row = self.rows[index].clone();
        if !row.is_dir {
            return;
        }
        if row.expanded {
            // Already open: step into the first child, as in other trees.
            if self
                .rows
                .get(index + 1)
                .is_some_and(|next| next.depth > row.depth)
            {
                self.select_index(index + 1, cx);
            }
        } else {
            self.set_expanded(&row.path, true, cx);
        }
    }

    fn collapse(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.selected_index() else {
            return;
        };
        let row = self.rows[index].clone();
        if row.is_dir && row.expanded {
            self.set_expanded(&row.path, false, cx);
        } else if let Some(parent) = row.path.parent()
            && parent != self.root
        {
            self.selected = Some(parent.to_path_buf());
            if let Some(index) = self.selected_index() {
                self.select_index(index, cx);
            }
        }
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.is_some() {
            self.commit_edit(window, cx);
            return;
        }
        let Some(index) = self.selected_index() else {
            return;
        };
        let row = self.rows[index].clone();
        if row.is_dir {
            self.set_expanded(&row.path, !row.expanded, cx);
        } else {
            cx.emit(ProjectPanelEvent::OpenFile {
                path: row.path,
                focus: true,
            });
        }
    }

    fn click_row(&mut self, index: usize, event: &ClickEvent, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index).cloned() else {
            return;
        };
        self.selected = Some(row.path.clone());
        if row.is_dir {
            self.set_expanded(&row.path, !row.expanded, cx);
        } else {
            cx.emit(ProjectPanelEvent::OpenFile {
                path: row.path,
                focus: event.click_count() > 1,
            });
        }
        cx.notify();
    }

    fn rename(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.is_some() {
            return;
        }
        if let Some(index) = self.selected_index() {
            let path = self.rows[index].path.clone();
            self.start_rename(&path, window, cx);
        }
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.is_some() {
            return;
        }
        if let Some(index) = self.selected_index() {
            let row = &self.rows[index];
            let (path, is_dir) = (row.path.clone(), row.is_dir);
            Self::confirm_delete(path, is_dir, window, cx);
        }
    }

    fn cancel_edit(&mut self, _: &CancelEdit, window: &mut Window, cx: &mut Context<Self>) {
        // A call already on its way to the disk cannot be taken back.
        if self.edit.as_ref().is_some_and(|edit| !edit.busy) {
            self.end_edit(Some(window), cx);
        }
    }

    // ---- Inline editing -------------------------------------------------

    /// Starts typing the name of a new file or folder inside the folder that
    /// `clicked` is, or that contains it when it is a file.
    fn start_new(
        &mut self,
        kind: NewKind,
        clicked: &Path,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.edit.as_ref().is_some_and(|edit| edit.busy) {
            return;
        }
        let dir = target_dir(&self.root, clicked, is_dir);
        // The new row is the folder's first child, so the folder must be open.
        self.expand_to(&dir, cx);
        self.expanded.insert(dir.clone());
        if !self.children.contains_key(&dir) {
            self.load(dir.clone(), cx);
        }
        self.begin_edit(EditKind::New { dir, kind }, String::new(), 0..0, window, cx);
    }

    fn start_rename(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.as_ref().is_some_and(|edit| edit.busy) {
            return;
        }
        let Some(row) = self.rows.iter().find(|row| row.path == path) else {
            return;
        };
        let name = row.name.to_string();
        let selection = rename_selection(&name, row.is_dir);
        self.selected = Some(path.to_path_buf());
        self.begin_edit(
            EditKind::Rename {
                path: path.to_path_buf(),
            },
            name,
            selection,
            window,
            cx,
        );
    }

    fn begin_edit(
        &mut self,
        kind: EditKind,
        text: String,
        selection: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(text, window, cx);
            state.set_selected_range(selection, cx);
            state
        });
        let typed =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.revalidate(cx),
                    InputEvent::PressEnter { .. } => this.commit_edit(window, cx),
                    _ => {}
                },
            );
        let blurred = cx.on_focus_out(&input.focus_handle(cx), window, |this, _, _, cx| {
            if this.edit.as_ref().is_some_and(|edit| !edit.busy) {
                this.edit = None;
                this.rebuild_rows();
                cx.notify();
            }
        });
        self.edit = Some(Edit {
            kind,
            input: input.clone(),
            error: None,
            busy: false,
            _subscriptions: [typed, blurred],
        });
        self.rebuild_rows();
        match self.edit.as_ref().map(|edit| &edit.kind) {
            Some(EditKind::Rename { path, .. }) => {
                if let Some(index) = self.rows.iter().position(|row| &row.path == path) {
                    self.scroll_to_row(index);
                }
            }
            _ => {
                if let Some((at, _)) = self.new_slot {
                    self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
                }
            }
        }
        // After the context menu that started the edit has given focus back
        // to the tree, or the input would lose it right away.
        window.defer(cx, move |window, cx| {
            input.update(cx, |state, cx| state.focus(window, cx));
        });
        cx.notify();
    }

    /// Closes the input. `refocus` gives the keyboard back to the tree, which
    /// is wanted after Enter and Escape but not when focus moved elsewhere.
    fn end_edit(&mut self, refocus: Option<&mut Window>, cx: &mut Context<Self>) {
        self.edit = None;
        self.rebuild_rows();
        if let Some(window) = refocus {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    fn set_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        if let Some(edit) = self.edit.as_mut() {
            edit.error = error.map(SharedString::from);
            edit.busy = false;
            cx.notify();
        }
    }

    /// What is wrong with `name` as the result of the edit, if anything.
    fn problem_for(&self, kind: &EditKind, name: &str) -> Option<NameProblem> {
        let (dir, own_name) = match kind {
            EditKind::New { dir, .. } => (dir.as_path(), None),
            EditKind::Rename { path, .. } => (
                path.parent().unwrap_or(&self.root),
                path.file_name().and_then(|name| name.to_str()),
            ),
        };
        let siblings = self
            .children
            .get(dir)
            .into_iter()
            .flat_map(|entries| entries.iter())
            .map(|entry| entry.name.as_str())
            .filter(|sibling| Some(*sibling) != own_name);
        check_name(name, siblings, self.rules())
    }

    fn revalidate(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.as_ref().filter(|edit| !edit.busy) else {
            return;
        };
        let name = edit.input.read(cx).value().trim().to_owned();
        let error = if name.is_empty() {
            None
        } else {
            self.problem_for(&edit.kind, &name)
                .map(|problem| SharedString::from(problem.message(&name)))
        };
        if let Some(edit) = self.edit.as_mut()
            && edit.error != error
        {
            edit.error = error;
            cx.notify();
        }
    }

    fn commit_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.as_ref().filter(|edit| !edit.busy) else {
            return;
        };
        let kind = edit.kind.clone();
        let name = edit.input.read(cx).value().trim().to_owned();
        let unchanged = matches!(
            &kind,
            EditKind::Rename { path, .. }
                if path.file_name().and_then(|own| own.to_str()) == Some(name.as_str())
        );
        if name.is_empty() || unchanged {
            self.end_edit(Some(window), cx);
            return;
        }
        if let Some(problem) = self.problem_for(&kind, &name) {
            self.set_error(Some(problem.message(&name)), cx);
            return;
        }

        let op = match &kind {
            EditKind::New {
                dir,
                kind: NewKind::File,
            } => Op::CreateFile(dir.join(&name)),
            EditKind::New {
                dir,
                kind: NewKind::Folder,
            } => Op::CreateDir(dir.join(&name)),
            EditKind::Rename { path, .. } => {
                let own_name = path.file_name().and_then(|own| own.to_str()).unwrap_or("");
                Op::Rename {
                    from: path.clone(),
                    to: path.with_file_name(&name),
                    // On a case-insensitive disk the new name "exists": it is
                    // the file being renamed.
                    check_target: !differs_only_by_case(own_name, &name, self.rules()),
                }
            }
        };
        if let Some(edit) = self.edit.as_mut() {
            edit.busy = true;
            edit.error = None;
        }
        cx.notify();

        let fs = self.fs();
        let task = cx.background_spawn(async move { run_op(fs.as_ref(), op).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_edit(&kind, &name, result, window, cx);
            });
        })
        .detach();
    }

    fn finish_edit(
        &mut self,
        kind: &EditKind,
        name: &str,
        result: Result<(), OpError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let own_edit = self.edit.as_ref().is_some_and(|edit| edit.busy);
        match result {
            Ok(()) => {
                if own_edit {
                    self.end_edit(Some(window), cx);
                }
                match kind {
                    EditKind::New { dir, kind } => {
                        let path = dir.join(name);
                        self.selected = Some(path.clone());
                        self.reveal = Some(path.clone());
                        self.load(dir.clone(), cx);
                        if *kind == NewKind::File {
                            cx.emit(ProjectPanelEvent::OpenFile { path, focus: true });
                        }
                    }
                    EditKind::Rename { path, .. } => {
                        self.apply_rename(path, &path.with_file_name(name), cx);
                    }
                }
            }
            Err(OpError::Exists) => {
                self.set_error(Some(NameProblem::Exists.message(name)), cx);
            }
            Err(OpError::Io(err)) => {
                if own_edit {
                    self.end_edit(None, cx);
                }
                let what = match kind {
                    EditKind::New { .. } => "created",
                    EditKind::Rename { .. } => "renamed",
                };
                report(
                    window,
                    cx,
                    &format!("\"{name}\" could not be {what}."),
                    &err.to_string(),
                );
            }
        }
    }

    /// Moves everything the tree remembers about `from` over to `to`.
    fn apply_rename(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        let moved: Vec<PathBuf> = self
            .expanded
            .iter()
            .filter(|dir| dir.starts_with(from))
            .cloned()
            .collect();
        // Cached entries of the moved folders hold their old paths, so they
        // are listed again under the new ones.
        self.children.retain(|dir, _| !dir.starts_with(from));
        for dir in moved {
            self.expanded.remove(&dir);
            if let Some(dir) = rebase(&dir, from, to) {
                self.expanded.insert(dir.clone());
                self.load(dir, cx);
            }
        }
        for path in [&mut self.selected, &mut self.active_file] {
            if let Some(moved) = path.as_deref().and_then(|path| rebase(path, from, to)) {
                *path = Some(moved);
            }
        }
        self.selected = Some(to.to_path_buf());
        self.reveal = Some(to.to_path_buf());
        if let Some(parent) = from.parent() {
            // Show the new name right away; the listing below sorts it.
            self.edit_listing(parent, |entry| {
                let mut entry = entry.clone();
                if entry.path == from {
                    entry.name = file_name(to);
                    to.clone_into(&mut entry.path);
                }
                Some(entry)
            });
            self.load(parent.to_path_buf(), cx);
        }
        self.rebuild_rows();
        cx.emit(ProjectPanelEvent::Renamed {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
        });
        cx.notify();
    }

    /// Rewrites the cached listing of `dir`, dropping entries `f` maps to
    /// `None`.
    fn edit_listing(&mut self, dir: &Path, f: impl Fn(&DirEntry) -> Option<DirEntry>) {
        if let Some(entries) = self.children.get(dir) {
            let entries: Vec<DirEntry> = entries.iter().filter_map(f).collect();
            self.children.insert(dir.to_path_buf(), entries.into());
        }
    }

    // ---- Deleting -------------------------------------------------------

    fn confirm_delete(path: PathBuf, is_dir: bool, window: &mut Window, cx: &mut Context<Self>) {
        let name = file_name(&path);
        let kind = if is_dir {
            "This folder and everything in it will be deleted."
        } else {
            "This file will be deleted."
        };
        // gpui has no way to move files to the recycle bin or trash.
        let detail = format!("{kind} You can't undo this action.");
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Delete \"{name}\"?"),
            Some(&detail),
            &["Delete", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if !matches!(answer.await, Ok(0)) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.delete_now(path, window, cx);
            });
        })
        .detach();
    }

    fn delete_now(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let fs = self.fs();
        let task = cx.background_spawn({
            let path = path.clone();
            async move { fs.remove(&path).await }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => this.apply_delete(path, cx),
                Err(err) => report(
                    window,
                    cx,
                    &format!("\"{}\" could not be deleted.", file_name(&path)),
                    &err.to_string(),
                ),
            });
        })
        .detach();
    }

    fn apply_delete(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let index = self.rows.iter().position(|row| row.path == path);
        self.children.retain(|dir, _| !dir.starts_with(&path));
        self.expanded.retain(|dir| !dir.starts_with(&path));
        let parent = path.parent().map(Path::to_path_buf);
        if let Some(parent) = &parent {
            self.edit_listing(parent, |entry| (entry.path != path).then(|| entry.clone()));
        }
        self.rebuild_rows();
        if self
            .selected
            .as_ref()
            .is_some_and(|selected| selected.starts_with(&path))
        {
            // Keep the keyboard where it was: on whatever took the row's place.
            let next = index.map(|index| index.min(self.rows.len().saturating_sub(1)));
            self.selected = next
                .and_then(|index| self.rows.get(index))
                .map(|row| row.path.clone());
        }
        if let Some(parent) = parent {
            self.load(parent, cx);
        }
        cx.emit(ProjectPanelEvent::Deleted(path));
        cx.notify();
    }

    // ---- Clipboard and file manager ------------------------------------

    // ---- Rendering ------------------------------------------------------

    /// What is shown at `index` in the list.
    fn slot(&self, index: usize) -> Option<Slot> {
        let row = match self.new_slot {
            Some((at, _)) if index == at => return Some(Slot::New),
            Some((at, _)) if index > at => index - 1,
            _ => index,
        };
        (row < self.rows.len()).then_some(Slot::Row(row))
    }

    fn render_rows(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let focused = self.focus_handle.is_focused(window);
        let panel = cx.weak_entity();
        range
            .filter_map(|index| match self.slot(index)? {
                Slot::New => Some(self.render_new_row(cx)),
                Slot::Row(index) => {
                    let row = self.rows.get(index).cloned()?;
                    Some(self.render_row(index, row, focused, &panel, cx))
                }
            })
            .collect()
    }

    fn render_new_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let (Some(edit), Some((_, depth))) = (self.edit.as_ref(), self.new_slot) else {
            return div().into_any_element();
        };
        let icon = match &edit.kind {
            EditKind::New {
                kind: NewKind::Folder,
                ..
            } => IconName::Folder,
            _ => IconName::File,
        };
        let foreground = cx.theme().sidebar_foreground;
        ListRow::new("new-row")
            .w_full()
            .passive()
            .indent(row_indent(depth))
            .disclosure(Disclosure::Leaf)
            .icon(icon)
            .field(edit_field(edit, cx))
            .text_color(foreground)
            .into_any_element()
    }

    fn render_row(
        &self,
        index: usize,
        row: Row,
        focused: bool,
        panel: &WeakEntity<Self>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let selected = self.selected.as_ref() == Some(&row.path);
        let active = self.active_file.as_ref() == Some(&row.path);
        let disclosure = match (row.is_dir, row.expanded) {
            (false, _) => Disclosure::Leaf,
            (true, true) => Disclosure::Expanded,
            (true, false) => Disclosure::Collapsed,
        };
        let icon = if row.is_dir {
            FileIcon::folder(row.expanded)
        } else {
            file_icons::of_name(&row.name, Lucide::File, cx)
        };
        let git = self.git_state(&row);
        let git_color = git.map(|state| git_color(state, &theme));
        let text_color = if row.ignored {
            theme.muted_foreground.opacity(0.7)
        } else if let Some(color) = git_color {
            color
        } else if active || selected {
            theme.foreground
        } else {
            theme.sidebar_foreground.opacity(0.9)
        };
        let renaming = self.edit.as_ref().filter(
            |edit| matches!(&edit.kind, EditKind::Rename { path, .. } if *path == row.path),
        );

        let base = ListRow::new(("row", index))
            .w_full()
            .indent(row_indent(row.depth))
            .disclosure(disclosure)
            .file_icon(icon)
            .icon_opacity(if row.ignored { IGNORED_ICON } else { 1.0 })
            .selected(selected)
            .focused(focused)
            .text_color(text_color);

        if let Some(edit) = renaming {
            // No click or menu here: a click inside the input must not
            // count as a click on the row.
            return base
                .passive()
                .field(edit_field(edit, cx))
                .into_any_element();
        }

        let path = row.path.clone();
        let target = Target {
            path: row.path,
            is_dir: row.is_dir,
            is_root: false,
        };
        let panel = panel.clone();
        let remote = self.remote.is_some();
        let badge = git
            .filter(|_| !row.is_dir)
            .map(|state| git_badge(state, git_color.unwrap_or(theme.muted_foreground)));
        let dragged = (!row.is_dir).then(|| DraggedFile { path: path.clone() });
        base.label(row.name)
            .when_some(badge, ListRow::trailing)
            .when_some(dragged, |el, file| {
                el.on_drag(file, |file, _, _, cx| {
                    cx.new(|_| DragChip::new(file.name()))
                })
            })
            .on_click(cx.listener(move |this, event, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.click_row(index, event, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    this.selected = Some(path.clone());
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }),
            )
            .context_menu(move |_, _| build_menu(&panel, &target, remote))
            .into_any_element()
    }
}

/// Name color of a file or folder in each version control state.
fn git_color(state: vireo_git::FileStatus, theme: &Theme) -> Hsla {
    use vireo_git::FileStatus;
    match state {
        FileStatus::Modified => theme.warning,
        FileStatus::Added | FileStatus::Untracked => theme.success,
        FileStatus::Deleted | FileStatus::Conflicted => theme.danger,
        FileStatus::Renamed => theme.info,
    }
}

/// The state letter at the right of a file's row.
fn git_badge(state: vireo_git::FileStatus, color: Hsla) -> impl IntoElement {
    div()
        .text_size(px(11.0))
        .text_color(color)
        .child(git_letter(state))
}

/// The letter shown after a file's name, as in `git status --short`.
fn git_letter(state: vireo_git::FileStatus) -> &'static str {
    use vireo_git::FileStatus;
    match state {
        FileStatus::Modified => "M",
        FileStatus::Added => "A",
        FileStatus::Untracked => "U",
        FileStatus::Deleted => "D",
        FileStatus::Renamed => "R",
        FileStatus::Conflicted => "!",
    }
}

enum Slot {
    New,
    Row(usize),
}

impl Render for ProjectPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = cx.weak_entity();
        let remote = self.remote.is_some();
        let root = Target {
            path: self.root.clone(),
            is_dir: true,
            is_root: true,
        };
        div()
            .id("project-panel")
            .key_context(if self.edit.is_some() {
                EDIT_CONTEXT
            } else {
                KEY_CONTEXT
            })
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::expand))
            .on_action(cx.listener(Self::collapse))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::rename))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::cancel_edit))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| window.focus(&this.focus_handle, cx)),
            )
            .size_full()
            .text_size(px(13.0))
            .child(
                uniform_list(
                    "project-rows",
                    self.item_count(),
                    cx.processor(Self::render_rows),
                )
                .size_full()
                .px_1()
                .py_1()
                .track_scroll(&self.scroll),
            )
            // Rows have menus of their own; this one answers for the empty
            // area, which stands for the root folder.
            .context_menu(move |_, _| build_menu(&panel, &root, remote))
    }
}

/// How far a row of `depth` is set in.
fn row_indent(depth: usize) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "tree depth is small")]
    let depth = depth as f32;
    depth * INDENT
}

/// The input for a name, with the problem with it hanging below.
fn edit_field(edit: &Edit, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(ROW_HEIGHT - 4.0))
        .child(
            TextField::new("project-edit", &edit.input)
                .size(FieldSize::Small)
                .invalid(edit.error.is_some())
                .text_size(px(13.0))
                .h_full(),
        )
        .when_some(edit.error.clone(), |el, error| {
            // Deferred so that it draws over the rows below, which are
            // otherwise painted after this one.
            el.child(
                deferred(
                    div()
                        .absolute()
                        .top(px(ROW_HEIGHT - 2.0))
                        .left_0()
                        .min_w(px(160.0))
                        .max_w(px(320.0))
                        .px_2()
                        .py_1()
                        .rounded((theme.radius - px(2.0)).max(px(2.0)))
                        .border_1()
                        .border_color(theme.danger)
                        .bg(theme.popover)
                        .text_size(px(12.0))
                        .text_color(theme.danger)
                        .occlude()
                        .child(error),
                )
                .with_priority(1),
            )
        })
        .into_any_element()
}

fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else if cfg!(windows) {
        "Reveal in File Explorer"
    } else {
        "Reveal in File Manager"
    }
}

fn build_menu(panel: &WeakEntity<ProjectPanel>, target: &Target, remote: bool) -> Menu {
    let new_item = |label, icon, kind| {
        let (path, is_dir) = (target.path.clone(), target.is_dir);
        MenuItem::new(label)
            .icon(icon)
            .on_view(panel, move |this, window, cx| {
                this.start_new(kind, &path, is_dir, window, cx);
            })
    };
    let path = target.path.clone();
    let rename = MenuItem::new("Rename…")
        .icon(Lucide::Pencil)
        .hint(Rename)
        .keys("F2")
        .on_view(panel, move |this, window, cx| {
            this.start_rename(&path, window, cx);
        });
    let (path, is_dir) = (target.path.clone(), target.is_dir);
    let delete = MenuItem::new("Delete")
        .icon(Lucide::Trash)
        .danger()
        .hint(Delete)
        .keys("Delete")
        .on_view(panel, move |_, window, cx| {
            ProjectPanel::confirm_delete(path.clone(), is_dir, window, cx);
        });
    let path = target.path.clone();
    let reveal = MenuItem::new(reveal_label())
        .icon(Lucide::FolderOpen)
        // The path of a remote file means nothing to the local file manager.
        .disabled(remote)
        .on_click(move |_, cx| cx.reveal_path(&path));
    let path = target.path.clone();
    let history = MenuItem::new("View File History")
        .icon(Lucide::Clock)
        .on_view(panel, move |_, _, cx| {
            cx.emit(ProjectPanelEvent::ViewHistory(path.clone()));
        });
    Menu::new()
        .item(new_item("New File…", Lucide::FilePlus, NewKind::File))
        .item(new_item("New Folder…", Lucide::FolderPlus, NewKind::Folder))
        .separator()
        .when(!target.is_root, |menu| {
            menu.item(rename).item(delete).separator()
        })
        .when(!target.is_dir, |menu| {
            menu.item(open_with_menu(panel, &target.path, remote))
        })
        .item(copy_menu(panel, &target.path))
        .item(reveal)
        .when(!target.is_dir && !remote, |menu| {
            menu.separator().item(history)
        })
}

/// The submenu that chooses how a file is opened.
fn open_with_menu(panel: &WeakEntity<ProjectPanel>, path: &Path, remote: bool) -> MenuItem {
    let (panel, path) = (panel.clone(), path.to_path_buf());
    MenuItem::submenu("Open With", move |menu| {
        let item = |label, icon, event: fn(PathBuf) -> ProjectPanelEvent| {
            let path = path.clone();
            MenuItem::new(label)
                .icon(icon)
                .on_view(&panel, move |_, _, cx| cx.emit(event(path.clone())))
        };
        let system = path.clone();
        menu.item(item("Text Editor", Lucide::FileText, |path| {
            ProjectPanelEvent::OpenFile { path, focus: true }
        }))
        .when(is_markdown_file(&path), |menu| {
            menu.item(item(
                "Markdown Preview",
                Lucide::Eye,
                ProjectPanelEvent::OpenPreview,
            ))
        })
        .item(
            MenuItem::new("System Default")
                .icon(Lucide::ExternalLink)
                // The path of a remote file means nothing to the local system.
                .disabled(remote)
                .on_click(move |_, cx| cx.open_with_system(&system)),
        )
    })
    .icon(Lucide::AppWindow)
}

/// The submenu that copies a path, or a name, to the clipboard.
fn copy_menu(panel: &WeakEntity<ProjectPanel>, path: &Path) -> MenuItem {
    let (panel, path) = (panel.clone(), path.to_path_buf());
    MenuItem::submenu("Copy", move |menu| {
        let item = |label, icon, text: fn(&ProjectPanel, &Path) -> String| {
            let path = path.clone();
            MenuItem::new(label)
                .icon(icon)
                .on_view(&panel, move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text(this, &path)));
                })
        };
        menu.item(item("Path", Lucide::Copy, |_, path| {
            path.display().to_string()
        }))
        .item(item(
            "Relative Path",
            Lucide::ClipboardCopy,
            |this, path| relative_path(&this.root, path),
        ))
        .item(item("Name", Lucide::TextCursorInput, |_, path| {
            file_name(path)
        }))
    })
    .icon(Lucide::Copy)
}

/// Whether `path` names a Markdown file, which has a preview.
fn is_markdown_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"))
}

async fn run_op(fs: &dyn Fs, op: Op) -> Result<(), OpError> {
    match op {
        Op::CreateFile(path) => {
            ensure_absent(fs, &path).await?;
            fs.write(&path, Vec::new()).await?;
        }
        Op::CreateDir(path) => {
            ensure_absent(fs, &path).await?;
            fs.create_dir(&path).await?;
        }
        Op::Rename {
            from,
            to,
            check_target,
        } => {
            if check_target {
                ensure_absent(fs, &to).await?;
            }
            fs.rename(&from, &to).await?;
        }
    }
    Ok(())
}

/// Checks the disk, which may know names the listing does not (it can be
/// stale, or leave files out).
async fn ensure_absent(fs: &dyn Fs, path: &Path) -> Result<(), OpError> {
    match fs.metadata(path).await {
        Ok(_) => Err(OpError::Exists),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn report(window: &mut Window, cx: &mut Context<ProjectPanel>, message: &str, detail: &str) {
    let answer = window.prompt(PromptLevel::Critical, message, Some(detail), &["OK"], cx);
    cx.background_executor()
        .spawn(async move {
            let _ = answer.await;
        })
        .detach();
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Where the row for a new item goes in `rows`: its index and depth.
fn new_row_slot(rows: &[Row], root: &Path, dir: &Path) -> Option<(usize, usize)> {
    if dir == root {
        return Some((0, 0));
    }
    let index = rows
        .iter()
        .position(|row| row.path == dir && row.expanded)?;
    Some((index + 1, rows[index].depth + 1))
}

/// Flattens the listed directories into visible rows, depth first.
fn build_rows(
    root: &Path,
    children: &HashMap<PathBuf, Arc<[DirEntry]>>,
    expanded: &HashSet<PathBuf>,
) -> Vec<Row> {
    fn push(
        dir: &Path,
        depth: usize,
        children: &HashMap<PathBuf, Arc<[DirEntry]>>,
        expanded: &HashSet<PathBuf>,
        rows: &mut Vec<Row>,
    ) {
        let Some(entries) = children.get(dir) else {
            return;
        };
        for entry in entries.iter() {
            let is_dir = entry.kind == EntryKind::Dir;
            let is_expanded = is_dir && expanded.contains(&entry.path);
            rows.push(Row {
                path: entry.path.clone(),
                name: entry.name.clone().into(),
                depth,
                is_dir,
                ignored: entry.ignored,
                expanded: is_expanded,
            });
            if is_expanded {
                push(&entry.path, depth + 1, children, expanded, rows);
            }
        }
    }
    let mut rows = Vec::new();
    push(root, 0, children, expanded, &mut rows);
    rows
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn rows_follow_expansion() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_path_buf();
        fs::create_dir(root.join("src")).expect("mkdir");
        fs::write(root.join("src/main.rs"), "").expect("write");
        fs::write(root.join("README.md"), "").expect("write");

        let list =
            |dir: &Path| -> Arc<[DirEntry]> { list_dir(&root, dir).expect("listable").into() };
        let names = |rows: &[Row]| {
            rows.iter()
                .map(|row| row.name.to_string())
                .collect::<Vec<_>>()
        };
        let mut children = HashMap::from([(root.clone(), list(&root))]);
        let mut expanded = HashSet::from([root.clone()]);

        let rows = build_rows(&root, &children, &expanded);
        assert_eq!(names(&rows), ["src", "README.md"]);
        assert!(rows[0].is_dir && !rows[0].expanded);

        // Expanded but not listed yet: nothing below it until the listing lands.
        expanded.insert(root.join("src"));
        assert_eq!(build_rows(&root, &children, &expanded).len(), 2);

        children.insert(root.join("src"), list(&root.join("src")));
        let rows = build_rows(&root, &children, &expanded);
        assert_eq!(names(&rows), ["src", "main.rs", "README.md"]);
        assert_eq!(rows[1].depth, 1);
        assert!(rows[0].expanded);

        // The row for a new item is the first child of its folder.
        assert_eq!(new_row_slot(&rows, &root, &root), Some((0, 0)));
        assert_eq!(new_row_slot(&rows, &root, &root.join("src")), Some((1, 1)));
        assert_eq!(new_row_slot(&rows, &root, &root.join("other")), None);
    }

    #[test]
    fn operations_refuse_to_overwrite() {
        use futures::executor::block_on;

        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        let local = vireo_fs::local();
        let run = |op| block_on(run_op(local.as_ref(), op));

        assert!(run(Op::CreateFile(root.join("a.txt"))).is_ok());
        assert!(root.join("a.txt").is_file());
        assert!(matches!(
            run(Op::CreateFile(root.join("a.txt"))),
            Err(OpError::Exists)
        ));
        assert!(run(Op::CreateDir(root.join("nested/deeper"))).is_ok());
        assert!(matches!(
            run(Op::CreateDir(root.join("nested"))),
            Err(OpError::Exists)
        ));

        let rename = |from: &str, to: &str, check_target| Op::Rename {
            from: root.join(from),
            to: root.join(to),
            check_target,
        };
        assert!(matches!(
            run(rename("a.txt", "nested", true)),
            Err(OpError::Exists)
        ));
        assert!(run(rename("a.txt", "b.txt", true)).is_ok());
        assert!(root.join("b.txt").is_file() && !root.join("a.txt").exists());
        assert!(matches!(
            run(rename("missing", "c.txt", true)),
            Err(OpError::Io(_))
        ));
    }
}
