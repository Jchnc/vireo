//! File tree of the open folder.
//!
//! Directories are listed lazily, one level at a time, when first expanded,
//! so opening a large folder costs no more than listing its top level.
//!
//! Files and folders are created, renamed and deleted from the tree itself:
//! the name is typed into an input inside the row, as in other editors.
//!
//! Folders open and close one at a time or a whole subtree at once, and the
//! tools in the sidebar's header and the context menus work on the tree as a
//! whole: collapsing and refreshing it, copying it as text.
//!
//! Rows are picked one at a time or several together with Ctrl and Shift.
//! The picked files and folders are cut or copied to a clipboard of their
//! own, which is also the system's, and pasted into a folder of the tree;
//! two files are picked to be compared side by side.

#[cfg(test)]
mod disk;
mod expand;
mod names;
mod paste;
mod select;
mod tree;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::executor::block_on;
use vireo_extensions::MenuPlace;
use vireo_fs::{FileKind, Fs};
use vireo_project::{DirEntry, EntryKind, IgnoreCache, PathChange, list_dir, list_dir_with};
// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::confirm::{Choice, Kind, Prompt, alert, confirm};
use vireo_ui::form::{FieldSize, IconButton, TextField};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, Theme, WindowExt as _, h_flex,
};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardEntry, ClipboardItem, Context, Entity,
    EventEmitter, FocusHandle, Focusable, Hsla, InteractiveElement as _, IntoElement, KeyBinding,
    MouseButton, ParentElement as _, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, UniformListScrollHandle,
    WeakEntity, Window, actions, deferred, div, px, uniform_list,
};
use vireo_ui::list::{Disclosure, Guides, ListRow, Scope, TREE_GROUP};
use vireo_ui::loading::SkeletonRows;
use vireo_ui::menu::{ContextMenuExt as _, Menu, MenuItem, reveal_item};
use vireo_ui::scrolled;
use vireo_ui::toast::Toast;
use vireo_ui::tool_strip::Tool;

use crate::actions::{AddFolderToWorkspace, CollapseAllFolders, RefreshExplorer, RevealActiveFile};
use crate::drag::{DragChip, DraggedFile};
use crate::extensions::add_menu_items;
use crate::file_icons;
use crate::keybindings::shortcut;
use crate::tree_guides::{self, indent};
use crate::view_state::bounded_open;

use self::expand::{Opened, present_dirs};
pub(crate) use self::names::rebase;
use self::names::{
    NameProblem, Rules, check_name, differs_only_by_case, duplicate_name, printable, relative_path,
    rename_selection, target_dir, top_level,
};
use self::paste::{Clipboard, Landing, Mode, Resolution, Source};
use vireo_ui::zoom::zoomed;

const KEY_CONTEXT: &str = "ProjectPanel";
// While a name is typed the tree's own keys (space, arrows, F2, Delete) must
// leave the input alone, so the panel switches to a context without them.
const EDIT_CONTEXT: &str = "ProjectPanelEdit";
const ROW_HEIGHT: f32 = 24.0;
/// How much of its color the icon of an ignored file keeps, as its name is muted.
const IGNORED_ICON: f32 = 0.6;
/// How much of its look a row keeps while its file waits on the clipboard to
/// be moved.
const CUT_OPACITY: f32 = 0.5;

actions!(
    project_panel,
    [
        SelectPrevious,
        SelectNext,
        ExtendPrevious,
        ExtendNext,
        Expand,
        Collapse,
        ExpandSubtree,
        CollapseSubtree,
        Confirm,
        Rename,
        Delete,
        CutFiles,
        CopyFiles,
        PasteFiles,
        CancelEdit
    ]
);

pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    // The primary modifier: Cmd on macOS, Ctrl elsewhere.
    let (cut, copy, paste) = if cfg!(target_os = "macos") {
        ("cmd-x", "cmd-c", "cmd-v")
    } else {
        ("ctrl-x", "ctrl-c", "ctrl-v")
    };
    cx.bind_keys([
        KeyBinding::new(cut, CutFiles, context),
        KeyBinding::new(copy, CopyFiles, context),
        KeyBinding::new(paste, PasteFiles, context),
        KeyBinding::new("shift-up", ExtendPrevious, context),
        KeyBinding::new("shift-down", ExtendNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("right", Expand, context),
        KeyBinding::new("left", Collapse, context),
        KeyBinding::new("shift-right", ExpandSubtree, context),
        KeyBinding::new("*", ExpandSubtree, context),
        KeyBinding::new("shift-left", CollapseSubtree, context),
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
    /// Open a shell in the terminal panel, in this folder.
    OpenTerminal(PathBuf),
    /// Search the text of the files in this folder.
    FindInFolder(PathBuf),
    /// Show two files side by side, `base` on the left.
    Compare { base: PathBuf, with: PathBuf },
    /// Take the folder of this tree out of the workspace.
    RemoveFromWorkspace,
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
    /// A copy of a file, or of a folder with everything in it.
    Copy {
        from: PathBuf,
        to: PathBuf,
    },
    CreateFile(PathBuf),
    CreateDir(PathBuf),
    Rename {
        from: PathBuf,
        to: PathBuf,
        check_target: bool,
    },
}

#[derive(Debug)]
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
    /// The row the keyboard is on, and the one the tree's commands start from.
    selected: Option<PathBuf>,
    /// Rows picked together with Ctrl or Shift, `selected` among them; empty
    /// while one row is picked.
    marked: HashSet<PathBuf>,
    /// Where a range picked with Shift starts.
    anchor: Option<PathBuf>,
    /// What Cut and Copy last took, to be pasted.
    clipboard: Option<Clipboard>,
    /// The file picked to be compared with another.
    compare_source: Option<PathBuf>,
    /// Whether the folder can be taken out of the workspace, which it can
    /// when it is not the only one.
    removable: bool,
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
            marked: HashSet::new(),
            anchor: None,
            clipboard: None,
            compare_source: None,
            removable: false,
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

    /// Whether the top level of a folder on a host is still being listed.
    fn is_reading_root(&self) -> bool {
        self.remote.is_some() && !self.children.contains_key(&self.root)
    }

    /// Tells whether the folder can be taken out of the workspace.
    pub(crate) fn set_removable(&mut self, removable: bool) {
        self.removable = removable;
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
            // The folder shows open at once, with a spinner while it is being listed.
            self.rebuild_rows();
            if !self.children.contains_key(dir) {
                self.load(dir.to_path_buf(), cx);
            }
        } else {
            self.expanded.remove(dir);
            self.rebuild_rows();
        }
        cx.notify();
    }

    /// Expands `dir` and the folders above it, listing those not loaded yet.
    /// Returns whether any folder was closed before, which changes the rows.
    fn expand_to(&mut self, dir: &Path, cx: &mut Context<Self>) -> bool {
        let mut opened = false;
        for ancestor in dir.ancestors() {
            if ancestor == self.root || !ancestor.starts_with(&self.root) {
                break;
            }
            if self.expanded.insert(ancestor.to_path_buf()) {
                opened = true;
                if !self.children.contains_key(ancestor) {
                    self.load(ancestor.to_path_buf(), cx);
                }
            }
        }
        opened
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
            // The rows of a big tree are not made again for a file whose
            // folders are open already.
            if path
                .parent()
                .is_some_and(|parent| self.expand_to(parent, cx))
            {
                self.rebuild_rows();
            }
            self.selected = Some(path.to_path_buf());
            self.marked.clear();
            if let Some(index) = self.rows.iter().position(|row| row.path == path) {
                self.scroll_to_row(index);
            }
        }
        cx.notify();
    }

    /// The folders shown open, which a remote watcher that polls has to look
    /// at.
    pub(crate) fn expanded_dirs(&self) -> Vec<PathBuf> {
        self.expanded.iter().cloned().collect()
    }

    /// The folders shown open below the root, as paths from it and within the bounds of what
    /// a layout remembers, for the next start to open again.
    pub(crate) fn open_below_root(&self) -> Vec<PathBuf> {
        bounded_open(
            self.expanded
                .iter()
                .filter_map(|dir| dir.strip_prefix(&self.root).ok())
                .map(Path::to_path_buf)
                .collect(),
        )
    }

    /// Opens the folders `dirs` that are still there, the shallowest first as they come.
    /// Whether they are is asked of the file system, a host's included, off the interface
    /// thread; the ones that are gone stay closed, and so are not remembered again.
    pub(crate) fn restore_open(&mut self, dirs: Vec<PathBuf>, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let candidates: Vec<PathBuf> = dirs
            .into_iter()
            .filter(|dir| dir.starts_with(&root) && *dir != root)
            .collect();
        if candidates.is_empty() {
            return;
        }
        let fs = self.fs();
        let present =
            cx.background_spawn(async move { present_dirs(fs.as_ref(), candidates).await });
        cx.spawn(async move |this, cx| {
            let present = present.await;
            let _ = this.update(cx, |this, cx| this.open_dirs(present, cx));
        })
        .detach();
    }

    /// Shows `dirs`, folders below the root, open, listing those not listed yet.
    fn open_dirs(&mut self, dirs: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut opened = false;
        for dir in dirs {
            opened |= self.expanded.insert(dir.clone());
            if !self.children.contains_key(&dir) {
                self.load(dir, cx);
            }
        }
        if opened {
            self.rebuild_rows();
            cx.notify();
        }
    }

    /// Re-lists the loaded directories that the changes touched.
    pub(crate) fn apply_changes(&mut self, changes: &[PathChange], cx: &mut Context<Self>) {
        let mut dirs = HashSet::new();
        let mut listed = Vec::new();
        for change in changes {
            if let Some((_, rules)) = &self.remote
                && let Some(parent) = change.path.parent()
                && matches!(
                    change.path.file_name().and_then(|name| name.to_str()),
                    Some(".gitignore" | ".ignore")
                )
            {
                // Listings of a remote folder keep what its ignore files said.
                rules.invalidate(parent);
            }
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
            Self::forget_missing(self.fs(), listed, cx);
        }
    }

    /// Drops what is cached of the folders among `paths` that no longer
    /// exist, and of everything inside them. Looks at the disk in the
    /// background, since a burst of changes can name thousands of paths.
    fn forget_missing(fs: Arc<dyn Fs>, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let missing = cx.background_spawn(async move {
            let mut missing = Vec::new();
            for path in paths {
                // Only a definite answer counts: a flaky connection must not
                // make the folder tree forget what it knows.
                if let Err(error) = fs.metadata(&path).await
                    && error.kind() == io::ErrorKind::NotFound
                {
                    missing.push(path);
                }
            }
            missing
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

    /// Picks the row at `index` alone.
    fn select_index(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(index) {
            self.selected = Some(row.path.clone());
            self.anchor = self.selected.clone();
            self.marked.clear();
            self.scroll_to_row(index);
            cx.notify();
        }
    }

    /// Picks every row from the anchor to the one at `index`.
    fn extend_to_index(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        let target = row.path.clone();
        let anchor = self
            .anchor
            .clone()
            .or_else(|| self.selected.clone())
            .unwrap_or_else(|| target.clone());
        self.marked = select::span(
            self.rows.iter().map(|row| row.path.as_path()),
            &anchor,
            &target,
        )
        .into_iter()
        .collect();
        self.anchor = Some(anchor);
        self.selected = Some(target);
        self.scroll_to_row(index);
        cx.notify();
    }

    /// Adds the row to the picked ones, or takes it out when it is among them.
    fn toggle_marked(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.marked.is_empty() {
            self.marked.extend(self.selected.clone());
        }
        if !self.marked.remove(path) {
            self.marked.insert(path.to_path_buf());
        }
        self.selected = Some(path.to_path_buf());
        self.anchor = self.selected.clone();
        cx.notify();
    }

    /// The paths picked, in the order of the rows: the marked rows, or the
    /// selected one when none is marked.
    fn picked(&self) -> Vec<PathBuf> {
        if self.marked.is_empty() {
            return self
                .selected_index()
                .map(|index| self.rows[index].path.clone())
                .into_iter()
                .collect();
        }
        self.rows
            .iter()
            .filter(|row| self.marked.contains(&row.path))
            .map(|row| row.path.clone())
            .collect()
    }

    /// The files a drag picked up at `path` carries: the files picked when
    /// it is one of them, otherwise it alone.
    fn dragged_with(&self, path: &Path) -> Vec<PathBuf> {
        if !self.marked.contains(path) {
            return vec![path.to_path_buf()];
        }
        self.rows
            .iter()
            .filter(|row| !row.is_dir && self.marked.contains(&row.path))
            .map(|row| row.path.clone())
            .collect()
    }

    /// What a command given on `path` works on: everything picked when
    /// `path` is among it, otherwise `path` alone.
    fn picked_with(&self, path: &Path) -> Vec<PathBuf> {
        if self.marked.contains(path) {
            self.picked()
        } else {
            vec![path.to_path_buf()]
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

    fn extend_previous(&mut self, _: &ExtendPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.selected_index() {
            self.extend_to_index(index.saturating_sub(1), cx);
        }
    }

    fn extend_next(&mut self, _: &ExtendNext, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.selected_index() {
            self.extend_to_index((index + 1).min(self.rows.len().saturating_sub(1)), cx);
        }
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

    fn expand_selected_subtree(
        &mut self,
        _: &ExpandSubtree,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(row) = self.selected_index().map(|index| &self.rows[index])
            && row.is_dir
        {
            self.expand_subtree(row.path.clone(), window, cx);
        }
    }

    fn collapse_selected_subtree(
        &mut self,
        _: &CollapseSubtree,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(row) = self.selected_index().map(|index| &self.rows[index])
            && row.is_dir
        {
            let path = row.path.clone();
            self.collapse_subtree(&path, cx);
        }
    }

    // ---- Opening and closing many folders -------------------------------

    /// How to list a folder of this tree from a background thread; a folder
    /// that cannot be read lists as empty.
    fn lister(&self) -> impl FnMut(&Path) -> Vec<DirEntry> + Send + 'static {
        let (root, remote) = (self.root.clone(), self.remote.clone());
        move |dir| {
            match &remote {
                Some((fs, cache)) => block_on(list_dir_with(fs.as_ref(), cache, &root, dir)),
                None => list_dir(&root, dir),
            }
            .unwrap_or_default()
        }
    }

    /// Opens `dir` and the folders below it, as far as [`expand::Limits`]
    /// allow, listing them in the background.
    fn expand_subtree(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let ignored = self
            .rows
            .iter()
            .find(|row| row.path == dir)
            .is_some_and(|row| row.ignored);
        let mut list = self.lister();
        let task = cx.background_spawn(async move {
            expand::open_subtree(&dir, ignored, &mut list, expand::Limits::DEFAULT)
        });
        cx.spawn_in(window, async move |this, cx| {
            let opened = task.await;
            let _ = this.update_in(cx, |this, window, cx| this.apply_opened(opened, window, cx));
        })
        .detach();
    }

    fn apply_opened(&mut self, opened: Opened, window: &mut Window, cx: &mut Context<Self>) {
        let count = opened.folders.len();
        for (dir, listing) in opened.folders {
            self.expanded.insert(dir.clone());
            self.children.insert(dir, listing.into());
        }
        self.rebuild_rows();
        self.scroll_to_reveal();
        if opened.stopped_short {
            window.push_notification(
                Toast::info("The rest are very deep or very many, and stay closed.")
                    .title(format!("Opened {count} folders")),
                cx,
            );
        }
        cx.notify();
    }

    /// Closes `dir` and every folder below it, so that opening it again
    /// shows only its own children.
    fn collapse_subtree(&mut self, dir: &Path, cx: &mut Context<Self>) {
        if dir == self.root {
            self.collapse_all(cx);
            return;
        }
        self.expanded.retain(|open| !open.starts_with(dir));
        if self
            .selected
            .as_ref()
            .is_some_and(|selected| selected.starts_with(dir))
        {
            self.selected = Some(dir.to_path_buf());
        }
        self.rebuild_rows();
        cx.notify();
    }

    /// Closes every folder, leaving the top level, with the selection on the
    /// folder that held it.
    pub(crate) fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanded.retain(|open| *open == self.root);
        if let Some(selected) = self.selected.take() {
            self.selected = Some(top_level(&self.root, &selected));
        }
        self.rebuild_rows();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// Opens every folder, as far as [`expand::Limits`] allow.
    fn expand_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.expand_subtree(self.root.clone(), window, cx);
    }

    /// Lists the open folders again, and drops those that are gone.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some((_, cache)) = &self.remote {
            cache.clear();
        }
        let dirs: Vec<PathBuf> = self.children.keys().cloned().collect();
        Self::forget_missing(self.fs(), dirs.clone(), cx);
        for dir in dirs {
            self.load(dir, cx);
        }
    }

    /// Whether a file is open in the editor for [`Self::reveal_active_file`].
    fn has_active_file(&self) -> bool {
        self.active_file.is_some()
    }

    /// Selects the file shown in the editor and scrolls it into view,
    /// opening the folders above it.
    pub(crate) fn reveal_active_file(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.active_file.clone() else {
            return;
        };
        if let Some(parent) = path.parent() {
            self.expand_to(parent, cx);
        }
        self.selected = Some(path.clone());
        self.reveal = Some(path);
        self.rebuild_rows();
        self.scroll_to_reveal();
        cx.notify();
    }

    /// Starts a new file or folder next to the selected row, or in the
    /// root when nothing is selected.
    fn start_new_here(&mut self, kind: NewKind, window: &mut Window, cx: &mut Context<Self>) {
        let (path, is_dir) = self.selected_index().map_or_else(
            || (self.root.clone(), true),
            |index| (self.rows[index].path.clone(), self.rows[index].is_dir),
        );
        self.start_new(kind, &path, is_dir, window, cx);
    }

    // ---- Tools for a folder ---------------------------------------------

    /// Puts the folder drawn as a text tree on the clipboard and says so.
    fn copy_tree(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let mut list = self.lister();
        let name = file_name(&dir);
        let task = cx.background_spawn({
            let name = name.clone();
            async move { tree::draw(&name, &dir, &mut list, tree::Limits::DEFAULT) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let tree = task.await;
            let _ = this.update_in(cx, |_, window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(tree.text.clone()));
                let (title, message) = tree.announcement(&name);
                window.push_notification(Toast::success(message).title(title), cx);
            });
        })
        .detach();
    }

    /// Makes a copy of a file or folder beside it, under a name that is free.
    fn duplicate(
        &mut self,
        from: PathBuf,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = from.parent().map(Path::to_path_buf) else {
            return;
        };
        let siblings = self
            .children
            .get(&dir)
            .into_iter()
            .flat_map(|entries| entries.iter())
            .map(|entry| entry.name.as_str());
        let name = duplicate_name(&file_name(&from), is_dir, siblings, self.rules());
        let to = dir.join(&name);
        let fs = self.fs();
        let task = cx.background_spawn({
            let (from, to) = (from.clone(), to.clone());
            async move { run_op(fs.as_ref(), Op::Copy { from, to }).await }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => {
                    this.selected = Some(to.clone());
                    this.reveal = Some(to);
                    this.load(dir, cx);
                }
                Err(err) => {
                    let detail = match err {
                        OpError::Exists => NameProblem::Exists.message(&name),
                        OpError::Io(err) => err.to_string(),
                    };
                    alert(
                        window,
                        cx,
                        &format!("\"{}\" could not be duplicated.", file_name(&from)),
                        &detail,
                    );
                }
            });
        })
        .detach();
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

    fn click_row(
        &mut self,
        index: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.rows.get(index).cloned() else {
            return;
        };
        let modifiers = event.modifiers();
        // Picking several rows opens and closes nothing.
        if modifiers.shift {
            self.extend_to_index(index, cx);
            return;
        }
        if modifiers.secondary(cx) {
            self.toggle_marked(&row.path, cx);
            return;
        }
        self.marked.clear();
        self.anchor = Some(row.path.clone());
        self.selected = Some(row.path.clone());
        if row.is_dir && modifiers.alt {
            // Alt turns opening and closing into the whole subtree's.
            if row.expanded {
                self.collapse_subtree(&row.path, cx);
            } else {
                self.expand_subtree(row.path, window, cx);
            }
        } else if row.is_dir {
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
        let picked = self.picked();
        self.confirm_delete(&picked, window, cx);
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
                alert(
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
        for path in [
            &mut self.selected,
            &mut self.active_file,
            &mut self.compare_source,
        ] {
            if let Some(moved) = path.as_deref().and_then(|path| rebase(path, from, to)) {
                *path = Some(moved);
            }
        }
        self.marked.clear();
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

    /// Asks before deleting `paths`, then deletes what is not inside another
    /// of them.
    fn confirm_delete(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let paths = select::outermost(paths);
        let prompt = match paths.as_slice() {
            [] => return,
            [path] => {
                let is_dir = self.rows.iter().any(|row| row.is_dir && row.path == *path);
                let kind = if is_dir {
                    "This folder and everything in it will be deleted."
                } else {
                    "This file will be deleted."
                };
                // gpui has no way to move files to the recycle bin or trash.
                Prompt::new(format!("Delete \"{}\"?", file_name(path)))
                    .message(format!("{kind} You can't undo this action."))
            }
            many => Prompt::new(format!("Delete {} items?", many.len()))
                .message(
                    "These files, and the folders with everything in them, will be deleted. \
                     You can't undo this action.",
                )
                .items(many.iter().map(|path| file_name(path))),
        };
        let answer = confirm(window, cx, prompt.destructive().primary("Delete"));
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.accepted() {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                for path in paths {
                    this.delete_now(path, window, cx);
                }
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
                Err(err) => alert(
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
        self.marked.retain(|marked| !marked.starts_with(&path));
        if self
            .compare_source
            .as_ref()
            .is_some_and(|source| source.starts_with(&path))
        {
            self.compare_source = None;
        }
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

    // ---- Clipboard ------------------------------------------------------

    /// Puts `paths` on the file clipboard to be moved or copied by the next
    /// paste. Their names also go to the system clipboard, which they thereby
    /// take from whatever was there, such as files copied in the file manager.
    fn take(&mut self, paths: &[PathBuf], mode: Mode, cx: &mut Context<Self>) {
        let paths = select::outermost(paths);
        if paths.is_empty() {
            return;
        }
        let clipboard = Clipboard::new(paths, mode);
        cx.write_to_clipboard(ClipboardItem::new_string(clipboard.text().to_owned()));
        self.clipboard = Some(clipboard);
        cx.notify();
    }

    fn cut_picked(&mut self, _: &CutFiles, _: &mut Window, cx: &mut Context<Self>) {
        let picked = self.picked();
        self.take(&picked, Mode::Move, cx);
    }

    fn copy_picked(&mut self, _: &CopyFiles, _: &mut Window, cx: &mut Context<Self>) {
        let picked = self.picked();
        self.take(&picked, Mode::Copy, cx);
    }

    fn paste_picked(&mut self, _: &PasteFiles, window: &mut Window, cx: &mut Context<Self>) {
        let dest = self.selected_index().map_or_else(
            || self.root.clone(),
            |index| {
                let row = &self.rows[index];
                target_dir(&self.root, &row.path, row.is_dir)
            },
        );
        self.paste(dest, window, cx);
    }

    /// What a paste would bring: files copied in the file manager, which are
    /// copied, or what this tree cut or copied, as long as the system
    /// clipboard has not been given something else since.
    fn paste_source(&self, cx: &App) -> Option<(Vec<PathBuf>, Mode)> {
        let item = cx.read_from_clipboard()?;
        // The file manager's files are local, which a remote folder cannot take.
        if self.remote.is_none() {
            for entry in item.entries() {
                if let ClipboardEntry::ExternalPaths(files) = entry
                    && !files.paths().is_empty()
                {
                    return Some((files.paths().to_vec(), Mode::Copy));
                }
            }
        }
        let clipboard = self.clipboard.as_ref()?;
        (item.text().as_deref() == Some(clipboard.text()))
            .then(|| (clipboard.paths.clone(), clipboard.mode))
    }

    /// Whether `path` waits on the clipboard to be moved, itself or by the
    /// folder it is in.
    fn is_cut(&self, path: &Path) -> bool {
        self.clipboard.as_ref().is_some_and(|clipboard| {
            clipboard.mode == Mode::Move && clipboard.paths.iter().any(|cut| path.starts_with(cut))
        })
    }

    /// Pastes what the clipboard holds into the folder `dest`.
    fn paste(&mut self, dest: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some((paths, mode)) = self.paste_source(cx) else {
            return;
        };
        let fs = self.fs();
        // The disk says what is there, which the listing may not know yet.
        let survey = cx.background_spawn({
            let dest = dest.clone();
            async move { survey(fs.as_ref(), paths, &dest).await }
        });
        cx.spawn_in(window, async move |this, cx| {
            let survey = survey.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.review_paste(dest, mode, survey, window, cx);
            });
        })
        .detach();
    }

    /// Plans the paste, asks what to do with the items whose name is taken,
    /// and goes on with the answer.
    fn review_paste(
        &mut self,
        dest: PathBuf,
        mode: Mode,
        survey: Survey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let plan = paste::plan(&survey.sources, &dest, mode, survey.existing, self.rules());
        let problems: Vec<String> = plan
            .refused
            .iter()
            .map(|(path, refusal)| refusal.message(&file_name(path), mode))
            .collect();
        if plan.conflicts.is_empty() {
            let landings = plan.resolve(Resolution::Skip);
            self.land(dest, mode, landings, problems, window, cx);
            return;
        }
        let names = plan.conflict_names();
        let title = match names.as_slice() {
            [name] => format!("\"{name}\" already exists here."),
            many => format!("{} items already exist here.", many.len()),
        };
        // Keeping both is the main button, so that Enter loses nothing.
        let answer = confirm(
            window,
            cx,
            Prompt::new(title)
                .message(format!(
                    "Replace what is in \"{}\", keep both by renaming what you paste, \
                     or skip the items that clash.",
                    file_name(&dest)
                ))
                .items(names)
                .primary("Keep Both")
                .secondary("Replace")
                .cancel("Skip"),
        );
        cx.spawn_in(window, async move |this, cx| {
            let how = match answer.await.choice {
                Choice::Primary => Resolution::KeepBoth,
                Choice::Secondary => Resolution::Replace,
                Choice::Cancel => Resolution::Skip,
            };
            let landings = plan.resolve(how);
            let _ = this.update_in(cx, |this, window, cx| {
                this.land(dest, mode, landings, problems, window, cx);
            });
        })
        .detach();
    }

    /// Moves or copies the items to where they land, in the background.
    fn land(
        &mut self,
        dest: PathBuf,
        mode: Mode,
        landings: Vec<Landing>,
        problems: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if landings.is_empty() {
            report_problems(problems, window, cx);
            return;
        }
        let fs = self.fs();
        let task = cx.background_spawn(async move {
            let mut results = Vec::with_capacity(landings.len());
            for landing in landings {
                let result = run_landing(fs.as_ref(), mode, &landing).await;
                results.push((landing, result));
            }
            results
        });
        cx.spawn_in(window, async move |this, cx| {
            let results = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_paste(dest, mode, results, problems, window, cx);
            });
        })
        .detach();
    }

    /// Brings the tree up to date with what the paste did, picks the pasted
    /// items, and tells about those that failed.
    fn finish_paste(
        &mut self,
        dest: PathBuf,
        mode: Mode,
        results: Vec<(Landing, Result<(), OpError>)>,
        mut problems: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut done = Vec::new();
        for (landing, result) in results {
            match result {
                Ok(()) => done.push(landing),
                Err(err) => problems.push(format!(
                    "\"{}\": {}",
                    file_name(&landing.from),
                    match err {
                        OpError::Exists => "the name is taken.".to_owned(),
                        OpError::Io(err) => err.to_string(),
                    }
                )),
            }
        }
        for landing in &done {
            if landing.replace {
                // What was there is gone, and so are its open tabs.
                self.apply_delete(landing.to.clone(), cx);
            }
            if mode == Mode::Move {
                self.apply_rename(&landing.from, &landing.to, cx);
            }
        }
        if mode == Mode::Move && problems.is_empty() {
            self.clipboard = None;
        }
        self.expand_to(&dest, cx);
        self.expanded.insert(dest.clone());
        self.load(dest, cx);
        if let Some(last) = done.last() {
            self.selected = Some(last.to.clone());
            self.anchor = self.selected.clone();
            self.reveal = done.first().map(|landing| landing.to.clone());
            self.marked = if done.len() > 1 {
                done.iter().map(|landing| landing.to.clone()).collect()
            } else {
                HashSet::new()
            };
        }
        self.rebuild_rows();
        report_problems(problems, window, cx);
        cx.notify();
    }

    // ---- Comparing --------------------------------------------------------

    /// Picks the file to be the left side of the next comparison.
    fn select_for_compare(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.compare_source = Some(path);
        cx.notify();
    }

    /// Compares the file picked before with `path`.
    fn compare_with_selected(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(base) = self.compare_source.clone().filter(|base| *base != path) {
            cx.emit(ProjectPanelEvent::Compare { base, with: path });
        }
    }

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
        let scope = self.guide_scope(range.end, cx);
        range
            .filter_map(|index| match self.slot(index)? {
                Slot::New => Some(self.render_new_row(cx)),
                Slot::Row(index) => {
                    let row = self.rows.get(index).cloned()?;
                    let guides = tree_guides::guides(index, row.depth, scope.as_ref(), cx);
                    Some(self.render_row(index, row, guides, focused, &panel, cx))
                }
            })
            .collect()
    }

    /// The folder around the selected row, whose guide shows stronger, as far
    /// as the rows before `limit`.
    fn guide_scope(&self, limit: usize, cx: &App) -> Option<Scope> {
        tree_guides::scope(
            self.rows.len(),
            self.selected_index(),
            limit,
            |row| self.rows[row].depth,
            cx,
        )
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
            .indent(indent(depth))
            .when_some(tree_guides::guides(0, depth, None, cx), ListRow::guides)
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
        guides: Option<Guides>,
        focused: bool,
        panel: &WeakEntity<Self>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let selected = self.selected.as_ref() == Some(&row.path) || self.marked.contains(&row.path);
        let active = self.active_file.as_ref() == Some(&row.path);
        let cut = self.is_cut(&row.path);
        let disclosure = match (row.is_dir, row.expanded) {
            (false, _) => Disclosure::Leaf,
            // Open, and the folder has not been read yet.
            (true, true) if !self.children.contains_key(&row.path) => Disclosure::Loading,
            (true, true) => Disclosure::Expanded,
            (true, false) => Disclosure::Collapsed,
        };
        let icon = if row.is_dir {
            file_icons::folder(&row.name, row.expanded, cx)
        } else {
            file_icons::of_name(&row.name, Lucide::File, cx)
        };
        let git = self.git_state(&row);
        let mark = crate::extensions::system::file_mark(&row.path, cx);
        let git_color = marked_color(mark.as_ref(), git, &theme);
        let (text_color, icon_opacity) =
            row_look(&theme, row.ignored, git_color, active || selected, cut);
        let renaming = self.edit.as_ref().filter(
            |edit| matches!(&edit.kind, EditKind::Rename { path, .. } if *path == row.path),
        );

        let base = ListRow::new(("row", index))
            .w_full()
            .indent(indent(row.depth))
            .when_some(guides, ListRow::guides)
            .disclosure(disclosure)
            .file_icon(icon)
            .icon_opacity(icon_opacity)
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
        let comparing = self.compare_source.as_ref() == Some(&path);
        let trailing = trailing_marks(index, row.is_dir, git, git_color, mark, comparing, &theme);
        let dragged = (!row.is_dir).then(|| DraggedFile {
            path: path.clone(),
            files: self.dragged_with(&path),
        });
        base.label(row.name)
            .when_some(trailing, ListRow::trailing)
            .when_some(dragged, |el, file| {
                el.on_drag(file, |file, _, _, cx| {
                    cx.new(|_| DragChip::new(file.label()))
                })
            })
            .on_click(cx.listener(move |this, event, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.click_row(index, event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    // A menu on a row among the picked ones is for them all.
                    if !this.marked.contains(&path) {
                        this.marked.clear();
                    }
                    this.selected = Some(path.clone());
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }),
            )
            .context_menu(move |_, cx| {
                let menu = build_menu(&panel, &target, remote, &MenuState::read(&panel, cx));
                let place = if target.is_dir {
                    MenuPlace::ExplorerFolder
                } else {
                    MenuPlace::ExplorerFile
                };
                add_menu_items(menu, place, Some(&target.path), cx)
            })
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

/// The color an extension's mark draws a name and its badge in.
fn mark_color(tone: vireo_extensions::Tone, theme: &Theme) -> Hsla {
    use vireo_extensions::Tone;
    match tone {
        Tone::Accent => theme.primary,
        Tone::Info => theme.info,
        Tone::Success => theme.success,
        Tone::Warning => theme.warning,
        Tone::Error => theme.danger,
        Tone::Muted => theme.muted_foreground,
    }
}

/// What a row shows after its name: the mark of the file picked for a comparison, the badge of
/// an extension, and the letter of version control. A badge of an extension stands in place of the
/// letter; a mark with none only tints the name.
fn trailing_marks(
    index: usize,
    is_dir: bool,
    git: Option<vireo_git::FileStatus>,
    git_color: Option<Hsla>,
    mark: Option<crate::extensions::system::ResolvedMark>,
    comparing: bool,
    theme: &Theme,
) -> Option<AnyElement> {
    let letter = git
        .filter(|_| !is_dir)
        .filter(|_| mark.as_ref().is_none_or(|mark| mark.badge.is_none()))
        .map(|state| git_badge(state, git_color.unwrap_or(theme.muted_foreground)));
    let badge = mark
        .filter(|mark| mark.badge.is_some())
        .map(|mark| mark_badge(index, &mark, theme));
    (letter.is_some() || comparing || badge.is_some()).then(|| {
        h_flex()
            .gap_1p5()
            .items_center()
            .when(comparing, |el| {
                el.child(compare_marker(theme.muted_foreground))
            })
            .children(badge)
            .children(letter)
            .into_any_element()
    })
}

/// The color of a name: what an extension marks it with wins over the state in version control.
fn marked_color(
    mark: Option<&crate::extensions::system::ResolvedMark>,
    git: Option<vireo_git::FileStatus>,
    theme: &Theme,
) -> Option<Hsla> {
    mark.map(|mark| mark_color(mark.tone, theme))
        .or_else(|| git.map(|state| git_color(state, theme)))
}

/// The badge an extension puts after a name, with its tip.
fn mark_badge(
    index: usize,
    mark: &crate::extensions::system::ResolvedMark,
    theme: &Theme,
) -> AnyElement {
    let badge = div()
        .id(("mark-badge", index))
        .text_size(zoomed(11.0))
        .text_color(mark_color(mark.tone, theme))
        .children(mark.badge.clone());
    match &mark.tooltip {
        Some(tip) => {
            vireo_ui::tip::Tipped::new(("mark", index), tip.clone(), badge).into_any_element()
        }
        None => badge.into_any_element(),
    }
}

/// The mark on the file picked to be compared with another.
/// The color of a row's name and the opacity of its icon. A file waiting to
/// be moved looks faded until it has been.
fn row_look(
    theme: &Theme,
    ignored: bool,
    git_color: Option<Hsla>,
    emphasized: bool,
    cut: bool,
) -> (Hsla, f32) {
    let text_color = if ignored {
        theme.muted_foreground.opacity(0.7)
    } else if let Some(color) = git_color {
        color
    } else if emphasized {
        theme.foreground
    } else {
        theme.sidebar_foreground.opacity(0.9)
    };
    match (cut, ignored) {
        (true, _) => (text_color.opacity(CUT_OPACITY), CUT_OPACITY),
        (false, true) => (text_color, IGNORED_ICON),
        (false, false) => (text_color, 1.0),
    }
}

fn compare_marker(color: Hsla) -> impl IntoElement {
    Icon::new(Lucide::GitCompare)
        .with_size(zoomed(13.0))
        .text_color(color)
}

/// The state letter at the right of a file's row.
fn git_badge(state: vireo_git::FileStatus, color: Hsla) -> impl IntoElement {
    div()
        .text_size(zoomed(11.0))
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
            .on_action(cx.listener(Self::extend_previous))
            .on_action(cx.listener(Self::extend_next))
            .on_action(cx.listener(Self::cut_picked))
            .on_action(cx.listener(Self::copy_picked))
            .on_action(cx.listener(Self::paste_picked))
            .on_action(cx.listener(Self::expand))
            .on_action(cx.listener(Self::collapse))
            .on_action(cx.listener(Self::expand_selected_subtree))
            .on_action(cx.listener(Self::collapse_selected_subtree))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::rename))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::cancel_edit))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| window.focus(&this.focus_handle, cx)),
            )
            .size_full()
            .text_size(zoomed(13.0))
            .child(if self.is_reading_root() {
                // A folder on a host is listed over the network: its files are coming.
                SkeletonRows::new(10)
                    .row_height(ROW_HEIGHT)
                    .px_1()
                    .py_1()
                    .into_any_element()
            } else {
                scrolled(
                    uniform_list(
                        "project-rows",
                        self.item_count(),
                        cx.processor(Self::render_rows),
                    )
                    .size_full()
                    .px_1()
                    .py_1()
                    .track_scroll(&self.scroll),
                    &self.scroll,
                )
                .group(TREE_GROUP)
                .into_any_element()
            })
            // Rows have menus of their own; this one answers for the empty
            // area, which stands for the root folder.
            .context_menu(move |_, cx| {
                let menu = build_menu(&panel, &root, remote, &MenuState::read(&panel, cx));
                add_menu_items(menu, MenuPlace::ExplorerFolder, Some(&root.path), cx)
            })
    }
}

/// The input for a name, with the problem with it hanging below.
fn edit_field(edit: &Edit, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(zoomed(ROW_HEIGHT - 4.0))
        .child(
            TextField::new("project-edit", &edit.input)
                .size(FieldSize::Small)
                .invalid(edit.error.is_some())
                .text_size(zoomed(13.0))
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
                        .min_w(zoomed(160.0))
                        .max_w(zoomed(320.0))
                        .px_2()
                        .py_1()
                        .rounded((theme.radius - px(2.0)).max(px(2.0)))
                        .border_1()
                        .border_color(theme.danger)
                        .bg(theme.popover)
                        .text_size(zoomed(12.0))
                        .text_color(theme.danger)
                        .occlude()
                        .child(error),
                )
                .with_priority(1),
            )
        })
        .into_any_element()
}

/// The tools over the tree, for the sidebar's header, the most used first:
/// new items, closing and opening folders, refreshing, and finding the open
/// file.
pub(crate) fn tools(panel: &Entity<ProjectPanel>, cx: &App) -> Vec<Tool> {
    let has_active_file = panel.read(cx).has_active_file();
    let mut tools = tree_tools(panel, cx);
    tools.push(
        Tool::new(
            "explorer-reveal-active",
            Lucide::LocateFixed,
            "Reveal Active File",
        )
        .keys(shortcut(&RevealActiveFile, cx))
        .disabled(!has_active_file)
        .on_view(panel, |this, _, cx| this.reveal_active_file(cx)),
    );
    tools
}

/// The tools that change the tree as a whole: new items, collapsing and
/// expanding, and refreshing.
fn tree_tools(panel: &Entity<ProjectPanel>, cx: &App) -> Vec<Tool> {
    vec![
        Tool::new("explorer-new-file", Lucide::FilePlus, "New File…").on_view(
            panel,
            |this, window, cx| {
                this.start_new_here(NewKind::File, window, cx);
            },
        ),
        Tool::new("explorer-new-folder", Lucide::FolderPlus, "New Folder…").on_view(
            panel,
            |this, window, cx| {
                this.start_new_here(NewKind::Folder, window, cx);
            },
        ),
        Tool::new(
            "explorer-collapse-all",
            Lucide::ChevronsDownUp,
            "Collapse All Folders",
        )
        .keys(shortcut(&CollapseAllFolders, cx))
        .on_view(panel, |this, _, cx| this.collapse_all(cx)),
        Tool::new("explorer-refresh", Lucide::RefreshCw, "Refresh Explorer")
            .keys(shortcut(&RefreshExplorer, cx))
            .on_view(panel, |this, _, cx| this.refresh(cx)),
        Tool::new(
            "explorer-expand-all",
            Lucide::ChevronsUpDown,
            "Expand All Folders",
        )
        .on_view(panel, ProjectPanel::expand_all),
    ]
}

/// The buttons a folder's section shows on its header while the pointer is on
/// it: the tools of the tree, as buttons.
pub(crate) fn section_buttons(panel: &Entity<ProjectPanel>, cx: &App) -> Vec<IconButton> {
    tree_tools(panel, cx).iter().map(Tool::button).collect()
}

/// An item that runs `run` on the tree with the path the menu was opened on.
fn tool(
    panel: &WeakEntity<ProjectPanel>,
    label: &'static str,
    icon: Lucide,
    path: &Path,
    run: impl Fn(&mut ProjectPanel, PathBuf, &mut Window, &mut Context<ProjectPanel>) + 'static,
) -> MenuItem {
    let path = path.to_path_buf();
    MenuItem::new(label)
        .icon(icon)
        .on_view(panel, move |this, window, cx| {
            run(this, path.clone(), window, cx);
        })
}

/// What the tree knows that decides how a menu looks when it opens.
#[derive(Default)]
struct MenuState {
    /// Something is on the clipboard that can be pasted.
    can_paste: bool,
    /// The file picked to be compared with another.
    compare_source: Option<PathBuf>,
    /// The folder can be taken out of the workspace.
    removable: bool,
}

impl MenuState {
    fn read(panel: &WeakEntity<ProjectPanel>, cx: &App) -> Self {
        panel
            .upgrade()
            .map(|panel| {
                let panel = panel.read(cx);
                Self {
                    can_paste: panel.paste_source(cx).is_some(),
                    compare_source: panel.compare_source.clone(),
                    removable: panel.removable,
                }
            })
            .unwrap_or_default()
    }
}

fn build_menu(
    panel: &WeakEntity<ProjectPanel>,
    target: &Target,
    remote: bool,
    state: &MenuState,
) -> Menu {
    let (path, is_dir) = (target.path.as_path(), target.is_dir);
    let new_item = |label, icon, kind| {
        let path = path.to_path_buf();
        MenuItem::new(label)
            .icon(icon)
            .on_view(panel, move |this, window, cx| {
                this.start_new(kind, &path, is_dir, window, cx);
            })
    };
    let menu = Menu::new()
        .when(!target.is_root, |menu| {
            menu.quick_actions(quick_actions(panel, target, state))
        })
        // The empty area has no file to cut or copy, but takes what was.
        .when(target.is_root, |menu| {
            menu.item(paste_item(panel, target, state)).separator()
        })
        .item(new_item("New File…", Lucide::FilePlus, NewKind::File))
        .item(new_item("New Folder…", Lucide::FolderPlus, NewKind::Folder))
        .separator();
    let menu = folders_group(menu, panel, target);
    let menu = edit_group(menu, panel, target, state);
    let menu = copy_group(menu, panel, target, remote);
    let menu = places_group(menu, panel, target, remote);
    workspace_group(menu, panel, target, state)
}

/// Adding folders to the window and taking this one out, on the folder itself.
fn workspace_group(
    menu: Menu,
    panel: &WeakEntity<ProjectPanel>,
    target: &Target,
    state: &MenuState,
) -> Menu {
    if !target.is_root {
        return menu;
    }
    menu.separator()
        .item(
            MenuItem::action("Add Folder to Workspace…", AddFolderToWorkspace)
                .icon(Lucide::FolderPlus),
        )
        .when(state.removable, |menu| {
            menu.item(
                MenuItem::new("Remove Folder from Workspace")
                    .icon(Lucide::FolderMinus)
                    .on_view(panel, |_, _, cx| {
                        cx.emit(ProjectPanelEvent::RemoveFromWorkspace);
                    }),
            )
        })
}

/// Opening and closing the folders below a folder.
fn folders_group(menu: Menu, panel: &WeakEntity<ProjectPanel>, target: &Target) -> Menu {
    if !target.is_dir {
        return menu;
    }
    // The empty area below the rows stands for the whole tree.
    let (expand, collapse) = if target.is_root {
        ("Expand All Folders", "Collapse All Folders")
    } else {
        ("Expand Recursively", "Collapse Recursively")
    };
    let path = target.path.as_path();
    menu.item(tool(
        panel,
        expand,
        Lucide::ChevronsUpDown,
        path,
        ProjectPanel::expand_subtree,
    ))
    .item(tool(
        panel,
        collapse,
        Lucide::ChevronsDownUp,
        path,
        |this, path, _, cx| this.collapse_subtree(&path, cx),
    ))
    .separator()
}

/// Pasting into the folder the menu was opened on, or the one that holds the file.
fn paste_item(panel: &WeakEntity<ProjectPanel>, target: &Target, state: &MenuState) -> MenuItem {
    let (path, is_dir) = (target.path.as_path(), target.is_dir);
    tool(
        panel,
        "Paste",
        Lucide::ClipboardPaste,
        path,
        move |this, path, window, cx| {
            let dest = target_dir(&this.root, &path, is_dir);
            this.paste(dest, window, cx);
        },
    )
    .hint(PasteFiles)
    .disabled(!state.can_paste)
}

/// Cutting, copying, pasting, renaming and deleting, the row of buttons at
/// the top of the menu. Cut, Copy and Delete take every row picked together
/// when the menu was opened on one of them.
fn quick_actions(
    panel: &WeakEntity<ProjectPanel>,
    target: &Target,
    state: &MenuState,
) -> [MenuItem; 5] {
    let path = target.path.as_path();
    let cut = tool(panel, "Cut", Lucide::Scissors, path, |this, path, _, cx| {
        let paths = this.picked_with(&path);
        this.take(&paths, Mode::Move, cx);
    })
    .hint(CutFiles);
    let copy = tool(panel, "Copy", Lucide::Copy, path, |this, path, _, cx| {
        let paths = this.picked_with(&path);
        this.take(&paths, Mode::Copy, cx);
    })
    .hint(CopyFiles);
    let rename = tool(
        panel,
        "Rename",
        Lucide::Pencil,
        path,
        |this, path, window, cx| this.start_rename(&path, window, cx),
    )
    .hint(Rename)
    .keys("F2");
    let delete = tool(
        panel,
        "Delete",
        Lucide::Trash,
        path,
        |this, path, window, cx| {
            let paths = this.picked_with(&path);
            this.confirm_delete(&paths, window, cx);
        },
    )
    .danger()
    .hint(Delete)
    .keys("Delete");
    [copy, cut, paste_item(panel, target, state), rename, delete]
}

/// Making a copy of the file or folder beside it, and picking files to be
/// compared.
fn edit_group(
    menu: Menu,
    panel: &WeakEntity<ProjectPanel>,
    target: &Target,
    state: &MenuState,
) -> Menu {
    if target.is_root {
        return menu;
    }
    let (path, is_dir) = (target.path.as_path(), target.is_dir);
    let duplicate = tool(
        panel,
        "Duplicate",
        Lucide::CopyPlus,
        path,
        move |this, path, window, cx| this.duplicate(path, is_dir, window, cx),
    );
    let select = tool(
        panel,
        "Select for Compare",
        Lucide::GitCompare,
        path,
        |this, path, _, cx| this.select_for_compare(path, cx),
    );
    // Another file than the one picked, to put beside it.
    let compare = tool(
        panel,
        "Compare with Selected",
        Lucide::GitCompareArrows,
        path,
        |this, path, _, cx| this.compare_with_selected(path, cx),
    );
    let comparable = state
        .compare_source
        .as_deref()
        .is_some_and(|source| source != path);
    menu.item(duplicate)
        .when(!is_dir, |menu| menu.item(select))
        .when(!is_dir && comparable, |menu| menu.item(compare))
        .separator()
}

/// Taking the file, its name or its place in the tree elsewhere.
fn copy_group(menu: Menu, panel: &WeakEntity<ProjectPanel>, target: &Target, remote: bool) -> Menu {
    let path = target.path.as_path();
    let tree = tool(
        panel,
        "Copy Structure as Tree",
        Lucide::FolderTree,
        path,
        ProjectPanel::copy_tree,
    );
    menu.when(!target.is_dir, |menu| {
        menu.item(open_with_menu(panel, path, remote))
    })
    .item(copy_menu(panel, path))
    .when(target.is_dir, |menu| menu.item(tree))
    .separator()
}

/// Seeing the file or folder in other tools.
fn places_group(
    menu: Menu,
    panel: &WeakEntity<ProjectPanel>,
    target: &Target,
    remote: bool,
) -> Menu {
    let (path, is_dir) = (target.path.as_path(), target.is_dir);
    // The path of a remote file means nothing to the local file manager.
    let reveal = reveal_item(path.to_path_buf(), !remote);
    // A file opens the shell in the folder that holds it.
    let terminal = tool(
        panel,
        "Open in Terminal",
        Lucide::SquareTerminal,
        path,
        move |this, path, _, cx| {
            let dir = target_dir(&this.root, &path, is_dir);
            cx.emit(ProjectPanelEvent::OpenTerminal(dir));
        },
    )
    // The shell runs on this machine, where a remote path means nothing.
    .disabled(remote);
    let find = tool(
        panel,
        "Find in Folder…",
        Lucide::FolderSearch,
        path,
        |_, path, _, cx| cx.emit(ProjectPanelEvent::FindInFolder(path)),
    )
    // Searching file contents runs locally for now.
    .disabled(remote);
    let history = tool(
        panel,
        "View File History",
        Lucide::Clock,
        path,
        |_, path, _, cx| cx.emit(ProjectPanelEvent::ViewHistory(path)),
    );
    menu.item(reveal)
        .item(terminal)
        .when(is_dir && !target.is_root, |menu| menu.item(find))
        .when(!is_dir && !remote, |menu| menu.separator().item(history))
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
    MenuItem::submenu("Copy As", move |menu| {
        let item = |label, icon, text: fn(&ProjectPanel, &Path) -> String| {
            let path = path.clone();
            MenuItem::new(label)
                .icon(icon)
                .on_view(&panel, move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text(this, &path)));
                })
        };
        menu.item(item("Path", Lucide::Copy, |_, path| {
            printable(&path.display().to_string())
        }))
        .item(item(
            "Relative Path",
            Lucide::ClipboardCopy,
            |this, path| relative_path(&this.root, path),
        ))
        .item(item("Name", Lucide::TextCursorInput, |_, path| {
            printable(&file_name(path))
        }))
    })
    .icon(Lucide::ClipboardCopy)
}

/// Whether `path` names a Markdown file, which has a preview.
fn is_markdown_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"))
}

async fn run_op(fs: &dyn Fs, op: Op) -> Result<(), OpError> {
    match op {
        Op::Copy { from, to } => {
            ensure_absent(fs, &to).await?;
            copy_all(fs, &from, &to).await?;
        }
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

/// Copies the file or folder `from` to `to`, which is not there yet. Links
/// to folders are left out, since they may lead back up into what is copied.
async fn copy_all(fs: &dyn Fs, from: &Path, to: &Path) -> io::Result<()> {
    let kind = fs.metadata(from).await?.kind;
    if kind == FileKind::Dir {
        ensure_outside(fs, from, to).await?;
    }
    let mut pending = vec![(from.to_path_buf(), to.to_path_buf(), kind)];
    while let Some((from, to, kind)) = pending.pop() {
        match kind {
            FileKind::Dir => {
                fs.create_dir(&to).await?;
                for entry in fs.read_dir(&from).await? {
                    let kind = match entry.kind {
                        FileKind::Symlink => match fs.metadata(&entry.path).await?.kind {
                            // A link to a folder may lead back into what is being copied.
                            FileKind::Dir => continue,
                            kind => kind,
                        },
                        kind => kind,
                    };
                    pending.push((entry.path, to.join(&entry.name), kind));
                }
            }
            FileKind::File => fs.write(&to, fs.read(&from).await?).await?,
            FileKind::Symlink | FileKind::Other => {}
        }
    }
    Ok(())
}

/// Refuses to copy the folder `from` to `to` when `to` lies inside it, which a link of the tree
/// can bring about although the names do not show it: a copy of `a` made into a link that leads
/// to `a` would be copied again into itself, level after level.
async fn ensure_outside(fs: &dyn Fs, from: &Path, to: &Path) -> io::Result<()> {
    let Some(parent) = to.parent() else {
        return Ok(());
    };
    // A file system that cannot resolve a path has no links to be led back by.
    let (Ok(source), Ok(target)) = (fs.canonicalize(from).await, fs.canonicalize(parent).await)
    else {
        return Ok(());
    };
    if target.starts_with(&source) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a folder cannot be copied into itself",
        ));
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

/// What the disk says about a paste before it is planned.
struct Survey {
    /// The items that are there to be pasted.
    sources: Vec<Source>,
    /// The names in the folder pasted into.
    existing: Vec<String>,
}

/// Looks up what `paths` are, leaving out those that are gone, and what `dest`
/// holds.
async fn survey(fs: &dyn Fs, paths: Vec<PathBuf>, dest: &Path) -> Survey {
    let mut sources = Vec::with_capacity(paths.len());
    for path in paths {
        if let Ok(metadata) = fs.metadata(&path).await {
            sources.push(Source {
                is_dir: metadata.kind == FileKind::Dir,
                path,
            });
        }
    }
    let existing = fs
        .read_dir(dest)
        .await
        .map(|entries| entries.into_iter().map(|entry| entry.name).collect())
        .unwrap_or_default();
    Survey { sources, existing }
}

/// Puts one item where the plan says: a copy, or the item itself moved.
/// What is at the target is removed first when the plan says to replace it.
async fn run_landing(fs: &dyn Fs, mode: Mode, landing: &Landing) -> Result<(), OpError> {
    let Landing {
        from, to, replace, ..
    } = landing;
    if *replace {
        fs.remove(to).await?;
    }
    match mode {
        Mode::Copy => {
            run_op(
                fs,
                Op::Copy {
                    from: from.clone(),
                    to: to.clone(),
                },
            )
            .await
        }
        Mode::Move => {
            ensure_absent(fs, to).await?;
            match fs.rename(from, to).await {
                Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {
                    // Another disk cannot be renamed into: copy, then remove the original.
                    if let Err(err) = copy_all(fs, from, to).await {
                        // Whatever got copied is not the move that was asked for.
                        let _ = fs.remove(to).await;
                        return Err(err.into());
                    }
                    Ok(fs.remove(from).await?)
                }
                result => Ok(result?),
            }
        }
    }
}

/// Tells about the items a paste could not handle, one line each.
fn report_problems(problems: Vec<String>, window: &mut Window, cx: &mut App) {
    if problems.is_empty() {
        return;
    }
    let title = match problems.len() {
        1 => "An item could not be pasted.".to_owned(),
        count => format!("{count} items could not be pasted."),
    };
    confirm(
        window,
        cx,
        Prompt::new(title)
            .kind(Kind::Danger)
            .items(problems)
            .without_cancel(),
    )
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

    #[cfg(unix)]
    #[test]
    fn a_folder_is_not_copied_into_a_link_that_leads_back_to_it() {
        use futures::executor::block_on;

        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        let local = vireo_fs::local();
        std::fs::create_dir(root.join("a")).expect("a folder");
        std::fs::write(root.join("a/file.txt"), "text").expect("a file");
        std::os::unix::fs::symlink(root.join("a"), root.join("link")).expect("a link");

        let copied = block_on(run_op(
            local.as_ref(),
            Op::Copy {
                from: root.join("a"),
                to: root.join("link/a"),
            },
        ));
        assert!(matches!(copied, Err(OpError::Io(_))));
        assert!(!root.join("a/a").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_inside_a_copied_folder_is_left_out() {
        use futures::executor::block_on;

        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        let local = vireo_fs::local();
        std::fs::create_dir(root.join("a")).expect("a folder");
        std::fs::write(root.join("a/file.txt"), "text").expect("a file");
        std::os::unix::fs::symlink(root, root.join("a/up")).expect("a link");

        let copied = block_on(run_op(
            local.as_ref(),
            Op::Copy {
                from: root.join("a"),
                to: root.join("b"),
            },
        ));
        assert!(copied.is_ok());
        assert!(root.join("b/file.txt").is_file());
        assert!(!root.join("b/up").exists());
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

    /// Plans and runs a paste of `paths` into `dest` the way the panel does, keeping
    /// both of the items whose names clash.
    fn paste_files(paths: &[&Path], dest: &Path, mode: Mode, how: Resolution) -> Vec<Landing> {
        let local = vireo_fs::local();
        let paths = paths.iter().map(|path| path.to_path_buf()).collect();
        let survey = block_on(survey(local.as_ref(), paths, dest));
        let plan = paste::plan(
            &survey.sources,
            dest,
            mode,
            survey.existing,
            Rules::new(false),
        );
        let landings = plan.resolve(how);
        for landing in &landings {
            block_on(run_landing(local.as_ref(), mode, landing)).expect("lands");
        }
        landings
    }

    #[test]
    fn copying_a_folder_brings_everything_in_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        fs::create_dir_all(root.join("src/ui")).expect("mkdir");
        fs::write(root.join("src/ui/a.rs"), "a").expect("write");
        fs::create_dir(root.join("out")).expect("mkdir");

        paste_files(
            &[&root.join("src")],
            &root.join("out"),
            Mode::Copy,
            Resolution::Skip,
        );

        assert_eq!(
            fs::read_to_string(root.join("out/src/ui/a.rs")).expect("copied"),
            "a"
        );
        assert!(root.join("src/ui/a.rs").is_file(), "the original stays");
    }

    #[test]
    fn moving_a_folder_takes_it_from_where_it_was() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        fs::create_dir_all(root.join("src/ui")).expect("mkdir");
        fs::write(root.join("src/ui/a.rs"), "a").expect("write");
        fs::create_dir(root.join("out")).expect("mkdir");

        paste_files(
            &[&root.join("src")],
            &root.join("out"),
            Mode::Move,
            Resolution::Skip,
        );

        assert!(root.join("out/src/ui/a.rs").is_file());
        assert!(!root.join("src").exists());
    }

    #[test]
    fn pasting_a_folder_into_itself_changes_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        fs::create_dir_all(root.join("src/ui")).expect("mkdir");

        for (mode, dest) in [
            (Mode::Copy, root.join("src")),
            (Mode::Move, root.join("src/ui")),
        ] {
            let landings = paste_files(&[&root.join("src")], &dest, mode, Resolution::Replace);
            assert_eq!(landings, []);
        }
        assert!(root.join("src/ui").is_dir());
        assert!(!root.join("src/src").exists() && !root.join("src/ui/src").exists());
    }

    #[test]
    fn a_name_clash_is_replaced_or_kept_as_asked() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        fs::create_dir(root.join("out")).expect("mkdir");
        fs::write(root.join("a.txt"), "new").expect("write");
        fs::write(root.join("out/a.txt"), "old").expect("write");

        paste_files(
            &[&root.join("a.txt")],
            &root.join("out"),
            Mode::Copy,
            Resolution::Skip,
        );
        assert_eq!(
            fs::read_to_string(root.join("out/a.txt")).expect("kept"),
            "old"
        );

        paste_files(
            &[&root.join("a.txt")],
            &root.join("out"),
            Mode::Copy,
            Resolution::KeepBoth,
        );
        assert_eq!(
            fs::read_to_string(root.join("out/a.txt")).expect("kept"),
            "old"
        );
        assert_eq!(
            fs::read_to_string(root.join("out/a copy.txt")).expect("copy"),
            "new"
        );

        paste_files(
            &[&root.join("a.txt")],
            &root.join("out"),
            Mode::Move,
            Resolution::Replace,
        );
        assert_eq!(
            fs::read_to_string(root.join("out/a.txt")).expect("replaced"),
            "new"
        );
        assert!(!root.join("a.txt").exists(), "a move takes the original");
    }

    #[test]
    fn items_that_are_gone_are_left_out() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        fs::create_dir(root.join("out")).expect("mkdir");
        fs::write(root.join("b.txt"), "b").expect("write");

        let landings = paste_files(
            &[&root.join("gone.txt"), &root.join("b.txt")],
            &root.join("out"),
            Mode::Copy,
            Resolution::Skip,
        );
        assert_eq!(landings.len(), 1);
        assert!(root.join("out/b.txt").is_file());
    }
}
