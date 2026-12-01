//! Remembering how files were left: the state of the open editors is kept
//! while they change, written off the interface thread a moment after
//! things settle, and given back when a file opens again, in a later run or
//! after its tab was closed.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use vireo_dap::Breakpoints;
use vireo_editor_view::EditorView;
use vireo_ui::confirm::{Prompt, confirm};
use vireo_ui::gpui::{App, Context, Entity, Task, Window, px};

use super::project::{Project, ProjectSource};
use super::sidebar::SidebarView;
use super::tasks::notify;
use super::{Workspace, is_markdown};
use crate::actions::{ClearCommandHistory, ResetDismissedNotices};
use crate::bookmarks::Bookmarks;
use crate::bottom_tabs::Tab;
use crate::go_to::frecency::{Ranked, Spot};
use crate::go_to::habits::{Habits, Used};
use crate::group::SavedGroup;
use crate::nav_history::NavHistory;
use crate::sidebar_views::ViewPrefs;
use crate::view_state::{
    BottomPane, FileState, Folded, FolderLayout, Layout, OpenTab, REMOTE_OPEN_FOLDERS, State,
    open_differs,
};

/// Pause after the first change before the state is written.
const SAVE_DELAY: Duration = Duration::from_secs(2);

/// How files were left, read from the disk when first needed. Every
/// window shares it: each writes the whole file, so a copy of its own
/// would drop what another window noted.
static SHARED: OnceLock<Mutex<State>> = OnceLock::new();

fn shared() -> MutexGuard<'static, State> {
    SHARED
        .get_or_init(|| Mutex::new(State::load()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// What a window keeps of how files were left.
#[derive(Default)]
pub(super) struct Remembered {
    /// Whether the shared state holds changes this window made that are
    /// not written yet.
    unsaved: bool,
    /// The layout last seen while drawing, to tell when it changes.
    watched: Option<Layout>,
    /// Counts down to the next write while changes are waiting.
    timer: Option<Task<()>>,
}

impl Workspace {
    /// The state all windows share, locked while the guard lives.
    #[expect(clippy::unused_self, reason = "kept with the other accessors")]
    pub(super) fn remembered_state(&self) -> MutexGuard<'static, State> {
        shared()
    }

    /// The views the rail offers and their order, as every window keeps them.
    pub(super) fn remembered_views(&self) -> ViewPrefs {
        self.remembered_state().views.clone()
    }

    /// Changes which views the rail offers with `change`, which says whether it did anything;
    /// the result is to be written soon, and is the same in every window.
    pub(super) fn change_views(
        &mut self,
        change: impl FnOnce(&mut ViewPrefs) -> bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = change(&mut self.remembered_state().views);
        if changed {
            self.remembered.unsaved = true;
            self.remember_soon(cx);
        }
        changed
    }

    /// Whether the user turned the notice `name` off with "Don't Show Again".
    pub(super) fn hint_dismissed(&self, name: &str) -> bool {
        self.remembered_state().hints.is_dismissed(name)
    }

    /// Brings back every notice that was turned off with "Don't Show Again".
    pub(super) fn reset_dismissed_notices(
        &mut self,
        _: &ResetDismissedNotices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let brought_back = self.remembered_state().hints.reset();
        if brought_back == 0 {
            notify(window, cx, "No notice is turned off.");
            return;
        }
        self.remembered.unsaved = true;
        self.remember_soon(cx);
        notify(
            window,
            cx,
            &match brought_back {
                1 => "1 notice will show again.".to_owned(),
                count => format!("{count} notices will show again."),
            },
        );
    }

    /// Turns the notice `name` off in every window and every run, to be written soon.
    pub(crate) fn dismiss_hint(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.remembered_state().hints.dismiss(name) {
            self.remembered.unsaved = true;
            self.remember_soon(cx);
        }
    }

    /// The keys of the tasks last run in `folder`, the latest first.
    pub(super) fn remembered_tasks(&mut self, folder: &Path) -> Vec<String> {
        self.remembered_state().tasks.get(folder).to_vec()
    }

    /// The tab groups kept in `folder`, the latest first.
    pub(super) fn remembered_groups(&mut self, folder: &Path) -> Vec<SavedGroup> {
        self.remembered_state().saved_groups.get(folder).to_vec()
    }

    /// Keeps a tab group in `folder`, to be written soon.
    pub(super) fn remember_group(
        &mut self,
        folder: &Path,
        group: SavedGroup,
        cx: &mut Context<Self>,
    ) {
        self.remembered_state().saved_groups.save(folder, group);
        self.remembered.unsaved = true;
        self.remember_soon(cx);
    }

    /// Notes that the task `key` was run in `folder`, to be written soon.
    pub(super) fn record_task_run(&mut self, folder: &Path, key: &str, cx: &mut Context<Self>) {
        self.remembered_state().tasks.record(folder, key);
        self.remembered.unsaved = true;
        self.remember_soon(cx);
    }

    /// The breakpoints kept for `folder`.
    pub(super) fn remembered_breakpoints(&mut self, folder: &Path) -> Breakpoints {
        self.remembered_state().breakpoints.get(folder)
    }

    /// Keeps the breakpoints of `folder`, to be written soon.
    pub(super) fn remember_breakpoints(
        &mut self,
        folder: &Path,
        breakpoints: &Breakpoints,
        cx: &mut Context<Self>,
    ) {
        let changed = self
            .remembered_state()
            .breakpoints
            .record(folder, breakpoints);
        if changed {
            self.remembered.unsaved = true;
            self.remember_soon(cx);
        }
    }

    /// The bookmarks kept for `folder`.
    pub(super) fn remembered_bookmarks(&mut self, folder: &Path) -> Bookmarks {
        self.remembered_state().bookmarks.get(folder)
    }

    /// Keeps the bookmarks of `folder`, to be written soon.
    pub(super) fn remember_bookmarks(
        &mut self,
        folder: &Path,
        bookmarks: &Bookmarks,
        cx: &mut Context<Self>,
    ) {
        let changed = self.remembered_state().bookmarks.record(folder, bookmarks);
        if changed {
            self.remembered.unsaved = true;
            self.remember_soon(cx);
        }
    }

    /// The kinds of exceptions chosen for the adapter `adapter` in `folder`, if any were.
    pub(super) fn remembered_exception_filters(
        &mut self,
        folder: &Path,
        adapter: &str,
    ) -> Option<Vec<String>> {
        self.remembered_state()
            .exception_filters
            .get(folder, adapter)
    }

    /// Keeps the kinds of exceptions chosen for the adapter `adapter` in `folder`, to be
    /// written soon.
    pub(super) fn remember_exception_filters(
        &mut self,
        folder: &Path,
        adapter: &str,
        filters: &[String],
        cx: &mut Context<Self>,
    ) {
        let changed = self
            .remembered_state()
            .exception_filters
            .record(folder, adapter, filters);
        if changed {
            self.remembered.unsaved = true;
            self.remember_soon(cx);
        }
    }

    /// Keeps the history `history` of `folder`, to be written soon.
    pub(super) fn remember_nav(&mut self, folder: &Path, history: &NavHistory) {
        let changed = self.remembered_state().navs.record(folder, history);
        self.remembered.unsaved |= changed;
    }

    /// Notes a visit to `spot` of `folder` at `now`, to be written soon.
    pub(super) fn record_visit(
        &mut self,
        folder: &Path,
        spot: Spot<'_>,
        now: u64,
        cx: &mut Context<Self>,
    ) {
        self.remembered_state().frecency.visit(folder, spot, now);
        self.remembered.unsaved = true;
        self.remember_soon(cx);
    }

    /// Notes that the palette ran `used` at `now`, to be written soon. What
    /// is run counts for the user, in every window.
    pub(super) fn record_habit(&mut self, used: &Used, now: u64, cx: &mut Context<Self>) {
        self.remembered_state().habits.note(used, now);
        self.remembered.unsaved = true;
        self.remember_soon(cx);
    }

    /// The commands and tools run from the palette, as they are kept.
    pub(super) fn remembered_habits(&self) -> Habits {
        self.remembered_state().habits.clone()
    }

    /// How many commands and tools run from the palette, and files and places
    /// visited, are remembered.
    pub(super) fn remembered_history(&self) -> (usize, usize) {
        let state = self.remembered_state();
        (state.habits.len(), state.frecency.len())
    }

    /// Forgets the commands and tools run from the palette and the recent
    /// files, for every window, to be written soon; says how many commands
    /// and tools, and files and places, there were.
    pub(super) fn forget_history(&mut self, cx: &mut Context<Self>) -> (usize, usize) {
        let mut state = self.remembered_state();
        let forgotten = (state.habits.len(), state.frecency.len());
        state.habits.clear();
        state.frecency.clear();
        drop(state);
        self.remembered.unsaved = true;
        self.remember_soon(cx);
        forgotten
    }

    /// Asks before forgetting what the palette ranks by: the commands and
    /// tools run from it, and the files and places visited.
    pub(super) fn clear_command_history(
        &mut self,
        _: &ClearCommandHistory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.remembered_history() == (0, 0) {
            notify(window, cx, "The palette has no history to clear.");
            return;
        }
        let answer = confirm(
            window,
            cx,
            Prompt::new("Clear the command, tool and recent file history?")
                .message("The palette forgets the commands and tools you ran and the files you opened, and starts ranking again. You can't undo this action.")
                .destructive()
                .primary("Clear"),
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.accepted() {
                let _ = this.update_in(cx, |this, window, cx| {
                    let (runs, files) = this.forget_history(cx);
                    notify(window, cx, &forgotten_text(runs, files));
                });
            }
        })
        .detach();
    }

    /// The files and places visited in `folder`, best first.
    pub(super) fn remembered_visits(&mut self, folder: &Path, now: u64) -> Vec<Ranked> {
        self.remembered_state().frecency.ranked(folder, now)
    }

    /// Notes that the explorer of the folder `root` changed, which for a folder on another
    /// machine is kept soon after: its open folders are a round trip each to open again, and
    /// the connection can end, by the user or not, before the window is laid out again. Nothing
    /// is done for a folder of this computer, whose explorer is kept with the layout, as it
    /// always was.
    pub(super) fn explorer_changed(&mut self, root: &Path, cx: &mut Context<Self>) {
        let Some(project) = self
            .project_at(root)
            .filter(|project| matches!(project.source, ProjectSource::Remote { .. }))
        else {
            return;
        };
        let mut open = project.panel.read(cx).open_below_root();
        open.truncate(REMOTE_OPEN_FOLDERS);
        let differs = open_differs(self.remembered_state().layout.as_ref(), root, &open);
        if differs {
            self.remembered.unsaved = true;
            self.remember_soon(cx);
        }
    }

    /// Takes the state of the window and has it written now, for what is about to go away: the
    /// folders of a host that is being disconnected keep how their explorer was left.
    pub(super) fn remember_now(&mut self, cx: &mut Context<Self>) {
        if !self.restoring {
            self.remember_all(cx);
            self.write_remembered();
        }
    }

    /// Notes that something worth remembering changed. The state is taken
    /// and written once [`SAVE_DELAY`] has passed, whatever changes meanwhile.
    pub(super) fn remember_soon(&mut self, cx: &mut Context<Self>) {
        if self.remembered.timer.is_some() || self.restoring {
            return;
        }
        self.remembered.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.remembered.timer = None;
                this.remember_all(cx);
                this.write_remembered();
            });
        }));
    }

    /// How `editor` is left, with the path it is kept under; `None` for a
    /// document that has no file.
    fn file_state(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) -> Option<(PathBuf, FileState)> {
        // A tab that waits for its host has an empty buffer, which is nothing of how the file was
        // left: what was kept of it is what it is read back into.
        if self.is_offline(editor.entity_id()) {
            return None;
        }
        let path = editor.read(cx).path()?.to_path_buf();
        let preview = self
            .preview
            .as_ref()
            .is_some_and(|preview| preview.read(cx).source() == editor);
        let state = editor.update(cx, |view, _| {
            let mut state = FileState::of(&view.editor().buffer(), view.editor().selections());
            state.top_line = view.top_line();
            state.folds = view.folded_lines();
            state.preview = preview;
            state
        });
        Some((path, state))
    }

    /// Takes the state of `editor`; whether it differs from what was kept.
    pub(super) fn remember_file(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((path, state)) = self.file_state(editor, cx) else {
            return false;
        };
        let changed = self.remembered_state().files.record(&path, state);
        self.remembered.unsaved |= changed;
        changed
    }

    /// Takes the state of every open file, the active one last so it counts
    /// as the most recently used, and the layout of the window.
    fn remember_all(&mut self, cx: &mut Context<Self>) {
        let active = self.active_editor();
        let editors: Vec<_> = self
            .tabs()
            .filter(|editor| Some(*editor) != active)
            .chain(active)
            .cloned()
            .collect();
        for editor in &editors {
            self.remember_file(editor, cx);
        }
        self.store_nav();
        let roots: Vec<PathBuf> = self.projects.iter().map(|p| p.root.clone()).collect();
        let layout = self.layout(cx);
        let changed = {
            let mut state = self.remembered_state();
            // What other windows left of their folders stays, behind the folders of this one.
            let earlier = state.layout.as_ref().map_or(&[][..], |l| &l.folders);
            let layout = layout.keeping_folders(earlier, &roots);
            let changed = state.layout.as_ref() != Some(&layout);
            if changed {
                state.layout = Some(layout);
            }
            changed
        };
        if changed {
            self.remembered.unsaved = true;
            // The session of the window holds its layout too.
            self.save_session(cx);
        }
    }

    /// How the window is laid out now.
    pub(super) fn layout(&self, cx: &App) -> Layout {
        Layout {
            sidebar_visible: self.sidebar.visible,
            sidebar_width: self.sidebar.width.as_f32(),
            sidebar_pane: self.sidebar.view.into(),
            bottom: self.bottom.map(|tab| match tab {
                Tab::Problems => BottomPane::Problems,
                Tab::Terminal => BottomPane::Terminal,
                Tab::DebugConsole => BottomPane::DebugConsole,
                Tab::Extension(view) => BottomPane::Extension(view),
            }),
            bottom_height: self.panel.height,
            bottom_maximized: self.bottom.is_some() && self.panel.maximized,
            preview_share: self.preview_share,
            diff_share: self.diff_share,
            tab_list_width: self.area.list.width,
            settings: if self.settings_active() {
                OpenTab::Showing
            } else if self.settings_open() {
                OpenTab::Open
            } else {
                OpenTab::Closed
            },
            commits: if self.commit_graph_active() {
                OpenTab::Showing
            } else if self.commit_graph.is_some() {
                OpenTab::Open
            } else {
                OpenTab::Closed
            },
            commit_details_height: self.commit_details_height,
            commit_columns: self.commit_columns.clone(),
            commit_place: self
                .commit_graph_view()
                .map(|view| view.read(cx).place())
                .unwrap_or_default(),
            requests: self.requests_layout(cx),
            welcome_more_recent: self.more_recent_open(),
            folded: self.folded(cx),
            folders: self.folder_layouts(cx),
        }
    }

    /// What the panels of the sidebar have folded away.
    fn folded(&self, cx: &App) -> Folded {
        Folded {
            debug: self.debug.panel.read(cx).folded_names(),
            scratchpad: self.scratch.panel.read(cx).folded_names(),
            remote: self.remote.panel.read(cx).folded_names(),
        }
    }

    /// What each folder of the window keeps in the sidebar, for the folders that keep anything:
    /// the folders its explorer has open, the sections of its changes that are folded away, and
    /// the views in which its own section is folded away. A folder on another machine keeps fewer
    /// open folders, as opening them again is a round trip each.
    fn folder_layouts(&self, cx: &App) -> Vec<FolderLayout> {
        self.projects
            .iter()
            .map(|project| {
                let mut open = project.panel.read(cx).open_below_root();
                if matches!(project.source, ProjectSource::Remote { .. }) {
                    open.truncate(REMOTE_OPEN_FOLDERS);
                }
                FolderLayout {
                    root: project.root.clone(),
                    open,
                    changes: project.scm.panel.read(cx).folded_names(),
                    collapsed: project
                        .collapsed
                        .iter()
                        .map(|view| (*view).into())
                        .collect(),
                }
            })
            .map(FolderLayout::sanitized)
            .filter(|record| !record.is_empty())
            .collect()
    }

    /// Folds away what `folded` says in the panels of the sidebar, and puts back what
    /// `folders` kept of each folder of the window.
    fn restore_folded(
        &mut self,
        folded: &Folded,
        folders: &[FolderLayout],
        cx: &mut Context<Self>,
    ) {
        for project in &mut self.projects {
            let record = folders.iter().find(|record| record.root == project.root);
            Self::restore_folder(project, record, cx);
        }
        self.debug
            .panel
            .update(cx, |panel, cx| panel.fold_names(&folded.debug, cx));
        self.scratch
            .panel
            .update(cx, |panel, cx| panel.fold_names(&folded.scratchpad, cx));
        self.remote
            .panel
            .update(cx, |panel, cx| panel.fold_names(&folded.remote, cx));
    }

    /// Puts back what `record` kept of the folder `project`: the sections of its changes and the
    /// views it is folded away in, which are the defaults without one, and the folders of its
    /// explorer that are open, which are asked of the folder's own file system, a host's too.
    fn restore_folder(
        project: &mut Project,
        record: Option<&FolderLayout>,
        cx: &mut Context<Self>,
    ) {
        let changes = record.map_or(&[][..], |record| &record.changes);
        project
            .scm
            .panel
            .update(cx, |panel, cx| panel.fold_names(changes, cx));
        project.collapsed = record
            .into_iter()
            .flat_map(|record| &record.collapsed)
            .map(|pane| SidebarView::from(*pane))
            .collect();
        let open: Vec<PathBuf> = record
            .into_iter()
            .flat_map(|record| &record.open)
            .map(|dir| project.root.join(dir))
            .collect();
        if !open.is_empty() {
            project
                .panel
                .update(cx, |panel, cx| panel.restore_open(open, cx));
        }
    }

    /// Puts back what was last kept of the folder `root`, which was just opened: how its explorer
    /// and its sections were left, whichever window left them. This is how a folder of a host
    /// comes back, which a restart does not bring up with the window.
    pub(super) fn restore_folder_record(&mut self, root: &Path, cx: &mut Context<Self>) {
        let record = self
            .remembered_state()
            .layout
            .as_ref()
            .and_then(|layout| layout.folders.iter().find(|record| record.root == root))
            .cloned();
        let Some(record) = record else {
            return;
        };
        if let Some(project) = self.project_at_mut(root) {
            Self::restore_folder(project, Some(&record), cx);
        }
    }

    /// Schedules a write when the layout is not the one seen last. Called as
    /// the window is drawn, which is cheaper than telling every place that
    /// changes the layout.
    pub(super) fn watch_layout(&mut self, cx: &mut Context<Self>) {
        let layout = self.layout(cx);
        if self.remembered.watched.as_ref() == Some(&layout) {
            return;
        }
        // What the window opened with was either restored or the default.
        if self.remembered.watched.replace(layout).is_some() {
            self.remember_soon(cx);
        }
    }

    /// Lays the window out as `layout` says; with none, as the window used last was, without the
    /// tabs it had open.
    pub(super) fn restore_layout(
        &mut self,
        layout: Option<Layout>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let remembered = || {
            self.remembered_state()
                .layout
                .clone()
                .map(Layout::without_tabs)
        };
        let Some(layout) = layout.or_else(remembered) else {
            return;
        };
        self.sidebar.visible = layout.sidebar_visible;
        self.sidebar.width = px(layout.sidebar_width);
        self.sidebar.view = layout.sidebar_pane.into();
        self.preview_share = layout.preview_share;
        self.diff_share = layout.diff_share;
        self.restore_requests_layout(layout.requests, cx);
        self.restore_more_recent(layout.welcome_more_recent);
        self.restore_folded(&layout.folded, &layout.folders, cx);
        self.area.list.width = layout.tab_list_width;
        self.panel.height = layout.bottom_height;
        // Only the panel comes back: the shell in it starts afresh.
        match layout.bottom {
            Some(BottomPane::Terminal) => {
                if self.ensure_terminal(window, cx)
                    && let Some((terminal, _)) = &self.terminal
                {
                    // Its shell is only a guess at where the person will work: see
                    // `sync_terminal_hosts`.
                    terminal.update(cx, |panel, _| panel.restored());
                }
                self.bottom = Some(Tab::Terminal);
            }
            Some(BottomPane::Problems) => self.bottom = Some(Tab::Problems),
            Some(BottomPane::DebugConsole) => self.bottom = Some(Tab::DebugConsole),
            // The view is made when the panel is drawn, once the extension has loaded.
            Some(BottomPane::Extension(view)) => self.bottom = Some(Tab::Extension(view)),
            None => {}
        }
        self.panel
            .set_maximized(self.bottom.is_some() && layout.bottom_maximized);
        match layout.settings {
            OpenTab::Closed => {}
            // With no file left to show, the tab is all there is.
            OpenTab::Open if !self.items.is_empty() => self.ensure_settings(window, cx),
            OpenTab::Open | OpenTab::Showing => self.show_settings(window, cx),
        }
        self.commit_details_height = layout.commit_details_height;
        self.commit_columns = layout.commit_columns.clone();
        self.restore_commit_graph(layout.commits, layout.commit_place, window, cx);
        cx.notify();
    }

    /// Lays out a window that started with a folder as the last window used was left: which view
    /// the sidebar showed and how wide it was, what the panels folded away and the bottom panel.
    /// Nothing is put back when the settings say a window does not pick up where it was.
    pub(super) fn restore_folder_start_layout(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !crate::settings::settings(cx).window.restore_session {
            return;
        }
        let layout = self
            .remembered_state()
            .layout
            .clone()
            .map(Layout::for_folder_start);
        if layout.is_some() {
            self.restore_layout(layout, window, cx);
        }
    }

    /// Queues what changed to be written in the background.
    fn write_remembered(&mut self) {
        if !self.remembered.unsaved {
            return;
        }
        let state = self.remembered_state().clone();
        self.remembered.unsaved = false;
        state.save();
    }

    /// Takes everything and has it on disk, as the window closes and
    /// nothing is left to write it later.
    pub(super) fn remember_before_close(&mut self, cx: &mut Context<Self>) {
        if !self.restoring {
            self.remember_all(cx);
            self.write_remembered();
        }
        crate::persist::flush();
    }

    /// Puts back how `editor`'s file was left, once it is open. The
    /// settings must be applied to it already, as turning folding off
    /// leaves nothing to restore.
    pub(super) fn restore_file_state(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let restored = {
            let state = self.remembered_state();
            let Some(saved) = state.files.get(&path) else {
                return;
            };
            saved.fit(&editor.read(cx).editor().buffer())
        };
        editor.update(cx, |view, cx| {
            view.restore_folds(&restored.folds, cx);
            if !restored.selections.is_empty() {
                view.restore_selections(&restored.selections, restored.newest, cx);
            }
            if let Some(line) = restored.top_line {
                view.restore_scroll(line, cx);
            }
        });
    }

    /// Shows the Markdown preview beside the active file when it was open
    /// there when the file was last closed.
    pub(super) fn reopen_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restoring || self.preview.is_some() {
            return;
        }
        let Some(editor) = self
            .active_editor()
            .cloned()
            .filter(|editor| is_markdown(editor, cx))
        else {
            return;
        };
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let wanted = self
            .remembered_state()
            .files
            .get(&path)
            .is_some_and(|state| state.preview);
        if wanted {
            self.open_preview(&editor, window, cx);
        }
    }
}

/// What the toast says after the history was cleared: how many commands and tools were run, and
/// how many files and places were visited.
fn forgotten_text(runs: usize, files: usize) -> String {
    let runs = (runs > 0).then(|| {
        let what = if runs == 1 {
            "command or tool"
        } else {
            "commands and tools"
        };
        format!("{runs} {what}")
    });
    let files = (files > 0).then(|| {
        let what = if files == 1 { "file" } else { "files" };
        format!("{files} recent {what}")
    });
    match (runs, files) {
        (Some(runs), Some(files)) => format!("Forgot {runs} and {files}."),
        (Some(only), None) | (None, Some(only)) => format!("Forgot {only}."),
        (None, None) => "There was nothing to forget.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::forgotten_text;

    #[test]
    fn the_toast_counts_what_was_forgotten() {
        assert_eq!(
            forgotten_text(12, 3),
            "Forgot 12 commands and tools and 3 recent files."
        );
        assert_eq!(
            forgotten_text(1, 1),
            "Forgot 1 command or tool and 1 recent file."
        );
        assert_eq!(forgotten_text(0, 4), "Forgot 4 recent files.");
        assert_eq!(forgotten_text(2, 0), "Forgot 2 commands and tools.");
        assert_eq!(forgotten_text(0, 0), "There was nothing to forget.");
    }
}
