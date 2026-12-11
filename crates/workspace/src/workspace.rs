mod accent;
mod auto_save;
mod blame;
mod bookmarks;
mod bottom;
mod branches;
mod browser_tab;
mod cloning;
mod code_actions;
mod commands;
mod completion;
mod config_files;
mod connections;
mod copies;
mod crumbs;
mod debug;
mod definition_peek;
mod diff;
mod dnd;
mod documents;
mod editor_area;
mod editor_menu;
mod emmet;
mod empty_space;
mod env_values;
mod exchange;
mod explain;
mod ext_diagnostics;
mod ext_format;
mod ext_inline;
mod ext_language;
mod extension_develop;
mod extension_edits;
mod extension_gallery;
mod extension_manager;
mod extension_requests;
mod extension_schema;
mod extension_sync;
mod focus;
mod folders;
mod folds;
mod format;
mod git;
mod graph_ops;
mod graph_tab;
mod groups;
mod history;
mod hunks;
mod inlays;
mod language_sync;
mod large_file;
mod links;
mod local_history;
mod lsp;
mod luau;
mod manage;
mod menu_bar;
mod nav;
mod navigate;
mod offline_tabs;
mod onboarding;
mod operations;
mod outline;
mod pages;
mod panel;
mod parts;
mod perf;
mod pins;
mod powershell;
mod preferences;
mod preview;
mod problems;
mod profile_ops;
mod project;
mod project_settings;
mod recent;
mod refactor;
mod remote;
mod renames;
mod reopen;
mod requests;
mod restricted;
mod save_conflict;
mod saved_groups;
mod scratch;
mod scratch_chips;
mod scratch_refs;
mod search_index;
mod search_replace;
mod sections;
mod settings_tab;
mod shell_command;
mod shortcuts_tab;
mod sidebar;
mod snippets;
mod stash;
mod state;
mod surface_documents;
mod surface_watch;
mod symbols;
mod sync;
mod tab_drag;
mod tab_groups;
mod tab_list;
mod tasks;
mod testing;
mod text_links;
mod tree_outline;
mod typescript;
mod unsaved;
mod views;
mod visits;
mod welcome;
mod window_border;
mod windowing;
mod zoom;

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use vireo_fs::Fs;

use vireo_editor_core::{Buffer, DiskFacts, Editor, Point};
use vireo_editor_view::{EditorEvent, EditorView};
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, AnyWindowHandle, AppContext as _, Context, Div, Entity, EntityId, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, MouseMoveEvent, ParentElement as _,
    PathPromptOptions, Render, SharedString, Styled as _, Subscription, Window, div,
};

use vireo_ui::confirm::alert;
use vireo_ui::{Press, ResizeHandle};

use self::browser_tab::BrowserTab;
pub(crate) use self::commands::builtin_action;
pub(crate) use self::connections::RemoteBadge;
use self::documents::{Closed, Documents};
pub(crate) use self::empty_space::open_on_double_click;
use self::git::Git;
use self::graph_tab::CommitGraphTab;
use self::groups::EditorArea;
pub(crate) use self::groups::TabKey;
pub(crate) use self::links::init as init_links;
use self::lsp::Lsp;
pub(crate) use self::lsp::{LspSummary, ServerLimit};
use self::outline::Outlines;
use self::project::Project;
pub(crate) use self::project::strip_verbatim;
use self::save_conflict::Saving;
use self::settings_tab::SettingsTab;
use self::shortcuts_tab::ShortcutsTab;
use self::sidebar::Sidebar;
use self::state::Remembered;
pub(crate) use self::tab_groups::RENAME_CONTEXT;
use self::tasks::TaskState;
pub(crate) use self::tasks::{Phase, TaskStatus};
use crate::actions::{
    CloseTab, KEY_CONTEXT, NewFile, NextTab, Open, PreviousTab, Save, SaveAs, TogglePreview,
};
use crate::go_to::GoTo;
use crate::markdown_preview::MarkdownPreview;
use crate::native_menu;
use crate::perf_overlay::PerfOverlay;
use crate::quick_input::QuickInput;
use crate::search_panel::{SearchPanel, SearchPanelEvent};
use crate::session::Session;
use crate::settings::layers::Layers;
use crate::settings::{self, Settings};
use crate::status_bar;
use crate::terminal_panel::TerminalPanel;
use crate::view_state::{
    COMMIT_DETAILS_HEIGHT_DEFAULT, CommitColumns, DIFF_SHARE_DEFAULT, PREVIEW_SHARE,
    PREVIEW_SHARE_DEFAULT,
};
use vireo_ui::title_bar::HEIGHT as TITLE_BAR_HEIGHT;
use vireo_ui::title_bar::{title_part, title_row};
use vireo_ui::zoom::zoomed;

const UNTITLED: &str = "Untitled";

// Continuation run once a save or a confirmation completes. Boxed so that
// chained confirmations (saving several files in turn) have a nameable type.
type Then = Box<dyn FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

// Continuation run once a file is read again, told whether it could be.
type Reloaded = Box<dyn FnOnce(&mut Workspace, bool, &mut Window, &mut Context<Workspace>)>;

/// What a new window opens.
pub(crate) enum Start {
    /// Nothing: the welcome page, laid out as the last window was.
    Blank,
    /// A folder as the project, or a file.
    Path(PathBuf),
    /// What a window had open when the application last closed.
    Restored(Box<Session>),
}

struct Item {
    editor: Entity<EditorView>,
    _events: Subscription,
}

/// What the window said once, and does not say again.
#[derive(Default)]
struct Told {
    /// The documents whose file another program changed that auto save left alone.
    conflicts: std::collections::HashSet<EntityId>,
    /// The documents whose last save by itself failed, which was said.
    save_failures: std::collections::HashSet<EntityId>,
    /// The formatter configurations that are programs, which formatting did not read.
    programs: std::collections::HashSet<PathBuf>,
}

/// Root view of a Vireo window: an optional folder in the sidebar and open
/// files as tabs, between the title and status bars.
pub struct Workspace {
    /// Every open editor, whichever group shows it.
    items: Vec<Item>,
    /// Which views show which document.
    docs: Documents,
    /// The groups of tabs the editors are shown in.
    area: EditorArea,
    /// The folders of the window, in the order the explorer shows them; none
    /// without a folder, one for a window as it was before workspaces.
    projects: Vec<Project>,
    /// The workspace file the folders were opened from or saved to, if any.
    saved_as: Option<folders::SavedWorkspace>,
    /// The folder the user last worked in, which commands that name no file
    /// act on when the active file does not say.
    focused_root: Option<PathBuf>,
    lsp: Lsp,
    /// The snippets of the user, read from their files.
    snippets: snippets::SnippetState,
    /// Tasks found, running and finished, and the problems they reported.
    tasks: TaskState,
    /// Symbols of the open files, for the breadcrumbs.
    outlines: Outlines,
    /// The places the user has been, for Back and Forward.
    nav: nav::NavState,
    git: Git,
    sidebar: Sidebar,
    search_panel: Entity<SearchPanel>,
    go_to: Option<(Entity<GoTo>, Subscription)>,
    /// The editor the go-to picker shows places in, while it is open.
    go_to_preview: Option<preview::Preview>,
    quick_input: Option<(Entity<QuickInput>, Subscription)>,
    /// Pending saves of `auto_save = after_delay`, by document.
    auto_saves: auto_save::Pending,
    /// What the user was told once, so that it is not said again.
    told: Told,
    /// Pending inlay hint requests, by editor; a newer one replaces them.
    inlay_tasks: std::collections::HashMap<EntityId, vireo_ui::gpui::Task<()>>,
    /// Pending folding range requests, by editor; a newer one replaces them.
    fold_tasks: std::collections::HashMap<EntityId, vireo_ui::gpui::Task<()>>,
    /// Set while a session is reopened, so it is not saved half done.
    restoring: bool,
    /// The folders the welcome page offers, read in the background.
    recent: recent::Recent,
    /// What the welcome page keeps between frames.
    welcome: welcome::Welcome,
    /// The clone that is running, if any.
    clone_job: Option<cloning::CloneJob>,
    /// The first-run setup, while its card is open.
    onboarding: Option<vireo_ui::gpui::WeakEntity<onboarding::Onboarding>>,
    /// Where the keyboard is in the breadcrumbs.
    crumbs: crumbs::Crumbs,
    /// How files were left, kept for the next time they open.
    remembered: Remembered,
    /// The editor whose file was last noted as visited.
    visited: Option<vireo_ui::gpui::WeakEntity<EditorView>>,
    /// What the window keeps for extensions: status items, marks, event timers.
    extensions: extension_sync::ExtensionState,
    /// What the window keeps of the questions it asked language providers of extensions.
    ext_language: ext_language::ExtLanguage,
    /// The suggestions after the cursor and the code lenses.
    ext_inline: ext_inline::Inline,
    /// What extensions reported with `vireo.diagnostics`.
    extension_diagnostics: ext_diagnostics::ExtensionDiagnostics,
    terminal: Option<(Entity<TerminalPanel>, Subscription)>,
    /// Which view the bottom panel shows, when it is open.
    bottom: Option<crate::bottom_tabs::Tab>,
    problems: (Entity<crate::problems_panel::ProblemsPanel>, Subscription),
    /// The Test Explorer.
    testing: testing::Testing,
    /// Breakpoints, launch configurations and the debugging session.
    debug: debug::DebugState,
    /// The scratchpad: its list in the sidebar and its tabs.
    scratch: scratch::ScratchState,
    /// The request tabs and what they share.
    requests: requests::RequestsState,
    panel: panel::Panel,
    preview: Option<Entity<MarkdownPreview>>,
    /// The panel that explains a diagnostic, beside the focused group's editor.
    explain: Option<explain::ExplainState>,
    /// The bookmarks of the folders, and the sidebar view that lists them.
    bookmarks: bookmarks::BookmarkState,
    /// Share of the editor area the preview takes, and whether its edge is
    /// being dragged.
    preview_share: f32,
    preview_resizing: bool,
    /// The share of the side-by-side comparison its older side takes.
    diff_share: f32,
    /// The open comparison, shown while its tab is active.
    diff: Option<(Entity<crate::diff_view::DiffView>, Subscription)>,
    /// The editor that was opened only to show the comparison: it closes with the comparison,
    /// unless the file is edited or the user goes on in it.
    diff_tab: Option<Entity<EditorView>>,
    /// The file the go-to picker is choosing the other side of a comparison for.
    comparing: Option<PathBuf>,
    /// The settings tab, after the files' tabs, while it is open.
    settings: Option<SettingsTab>,
    /// The keyboard shortcuts tab, while it is open.
    shortcuts: Option<ShortcutsTab>,
    /// The browser tabs, in the order they were opened.
    browsers: Vec<BrowserTab>,
    /// When each server a terminal announced was last offered, by port.
    offered_servers: std::collections::HashMap<u16, std::time::Instant>,
    /// The settings of this window: the user's with those of its folder over
    /// them, and what a menu or a button changed since.
    window_settings: Settings,
    /// The color that tells this window from the others, which its settings give it.
    accent: accent::Shown,
    /// The border the system draws around the window, in the accent's color.
    border: window_border::Native,
    /// What the settings files make of this window's settings, to tell when
    /// they change for it.
    files_settings: Settings,
    /// The folders whose settings this window holds a layer for: those of
    /// its folders that are on this computer.
    settings_folders: Vec<PathBuf>,
    /// The workspace file whose settings this window holds a layer for.
    held_workspace_file: Option<PathBuf>,
    /// The Commits tab, while it is open.
    commit_graph: Option<CommitGraphTab>,
    /// How tall the pane of a commit's details is, which the tab is opened with.
    commit_details_height: f32,
    /// How wide the columns of the Commits tab are, which the tab is opened with.
    commit_columns: CommitColumns,
    remote_status: Option<String>,
    /// The saved connections: their view in the sidebar and how each stands.
    remote: connections::RemoteState,
    /// The tabs of files on hosts that are not connected, which wait for them.
    offline: offline_tabs::OfflineTabs,
    extensions_ui: extension_manager::ExtensionsState,
    /// The developer panel of frame times and the like, while it is shown.
    perf_overlay: Option<Entity<PerfOverlay>>,
    focus_handle: FocusHandle,
    /// The menus in the title bar.
    menu_bar: Entity<vireo_ui::menu::MenuBar>,
    /// The views that draw the title bar's content, the rail, the sidebar and the status bar.
    parts: parts::Parts,
    _search_events: Subscription,
    close_confirmed: bool,
    /// What the window keeps of Restricted Mode.
    restricted: restricted::Restricted,
    /// The window this workspace is shown in.
    window: AnyWindowHandle,
}

impl Workspace {
    /// Creates the workspace, opening what `start` says: a directory opens
    /// as the project folder, anything else as a file.
    ///
    /// A file path that does not exist yet opens as an empty file saved
    /// there.
    /// Opens what the search panel asks to open and replaces what it asks to replace.
    fn watch_search_panel(
        panel: &Entity<SearchPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            panel,
            window,
            |this, _, event: &SearchPanelEvent, window, cx| match event {
                SearchPanelEvent::Open { path, line, range } => {
                    this.open_at(path, *line, range.clone(), window, cx);
                }
                SearchPanelEvent::Replace(request) => {
                    this.replace_in_files(request.clone(), window, cx);
                }
            },
        )
    }

    pub(crate) fn new(start: Start, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::watch_window(window, cx);
        let search_panel = cx.new(|cx| SearchPanel::new(window, cx));
        let search_events = Self::watch_search_panel(&search_panel, window, cx);

        let problems = Self::new_problems_panel(window, cx);
        let debug = Self::new_debug(window, cx);
        let bookmarks = Self::new_bookmarks(window, cx);
        let focus_handle = cx.focus_handle();
        let menu_bar = Self::new_menu_bar(focus_handle.clone(), window, cx);
        let mut this = Self {
            items: Vec::new(),
            docs: Documents::default(),
            area: EditorArea::default(),
            projects: Vec::new(),
            saved_as: None,
            focused_root: None,
            lsp: Lsp::default(),
            snippets: snippets::SnippetState::default(),
            tasks: TaskState::default(),
            outlines: Outlines::default(),
            nav: nav::NavState::default(),
            git: Git::default(),
            sidebar: Sidebar::new(cx),
            search_panel,
            go_to: None,
            go_to_preview: None,
            quick_input: None,
            auto_saves: auto_save::Pending::new(),
            told: Told::default(),
            inlay_tasks: std::collections::HashMap::new(),
            fold_tasks: std::collections::HashMap::new(),
            restoring: false,
            recent: recent::Recent::default(),
            welcome: welcome::Welcome::new(cx),
            clone_job: None,
            onboarding: None,
            crumbs: crumbs::Crumbs::new(window, cx),
            remembered: Remembered::default(),
            visited: None,
            extensions: extension_sync::ExtensionState::default(),
            ext_language: ext_language::ExtLanguage::default(),
            ext_inline: ext_inline::Inline::default(),
            extension_diagnostics: ext_diagnostics::ExtensionDiagnostics::default(),
            terminal: None,
            bottom: None,
            problems,
            testing: testing::Testing::default(),
            debug,
            scratch: Self::new_scratch(window, cx),
            requests: Self::new_requests(window, cx),
            panel: panel::Panel::default(),
            preview: None,
            explain: None,
            bookmarks,
            preview_share: PREVIEW_SHARE_DEFAULT,
            preview_resizing: false,
            diff_share: DIFF_SHARE_DEFAULT,
            diff: None,
            diff_tab: None,
            comparing: None,
            settings: None,
            shortcuts: None,
            browsers: Vec::new(),
            offered_servers: std::collections::HashMap::new(),
            window_settings: settings::settings(cx),
            accent: accent::Shown::default(),
            border: window_border::Native::default(),
            files_settings: settings::settings(cx),
            settings_folders: Vec::new(),
            held_workspace_file: None,
            commit_graph: None,
            commit_details_height: COMMIT_DETAILS_HEIGHT_DEFAULT,
            commit_columns: CommitColumns::default(),
            remote_status: None,
            remote: Self::new_remote(window, cx),
            offline: offline_tabs::OfflineTabs::default(),
            extensions_ui: Self::new_extensions(window, cx),
            perf_overlay: None,
            _search_events: search_events,
            focus_handle,
            menu_bar,
            parts: parts::Parts::new(cx),
            close_confirmed: false,
            restricted: restricted::Restricted::default(),
            window: window.window_handle(),
        };
        this.start_background_jobs(window, cx);
        // Only the first window of the run walks through the setup.
        if Self::is_first_run() && crate::windows::count(cx) == 1 {
            Self::show_onboarding_soon(window, cx);
        }
        this.apply_window_fonts(window, cx);
        this.open_start(start, window, cx);
        this.show_overlay_if_asked(cx);
        this.sync_window_title(window, cx);
        this.save_session(cx);
        this
    }

    /// Reports the problems of the keys and settings the window starts with,
    /// and watches the settings file for changes.
    fn watch_settings(window: &mut Window, cx: &mut Context<Self>) {
        Self::report_key_problems(window, cx);
        Self::report_startup_settings(window, cx);
        Self::watch_user_settings(window, cx);
    }

    /// Starts what a window keeps doing in the background: reporting the
    /// problems of the settings and watching them, fetching the repositories,
    /// watching the snippets, and listing the recent folders.
    fn start_background_jobs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Self::try_screen_scale(window);
        Self::watch_settings(window, cx);
        self.start_autofetch(cx);
        self.watch_snippets(window, cx);
        Self::load_recent_folders(cx);
        Self::start_tip_rotation(cx);
    }

    /// Opens what a new window starts with.
    fn open_start(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>) {
        match start {
            Start::Path(path) if crate::workspace_file::is_workspace_file(&path) => {
                self.open_workspace_here(path, window, cx);
                self.restore_folder_start_layout(window, cx);
                self.focus_active(window, cx);
            }
            Start::Path(path) if path.is_dir() => {
                self.set_project(path, window, cx);
                self.restore_folder_start_layout(window, cx);
                self.focus_active(window, cx);
            }
            Start::Path(path) => self.open_path(path, window, cx),
            Start::Restored(session) => {
                self.restore_session(Some(&session), window, cx);
                self.focus_active(window, cx);
            }
            Start::Blank => {
                if settings::settings(cx).window.restore_session {
                    self.restore_session(None, window, cx);
                }
                self.focus_active(window, cx);
            }
        }
    }

    /// Lists the window among the application's, notes when it is used,
    /// saves on leaving it when auto save asks for it, applies settings
    /// another window changed, and asks before the window closes.
    fn watch_window(window: &mut Window, cx: &mut Context<Self>) {
        let workspace = cx.entity().downgrade();
        crate::windows::register(window.window_handle(), workspace.clone(), cx);
        // Work behind the window, such as indexing a folder, goes at full speed until a key
        // is pressed, and again whenever another program is in front.
        cx.intercept_keystrokes(|_, _, _| vireo_platform::attention::note_input())
            .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            vireo_platform::attention::set_in_front(window.is_window_active());
            // The border of the window dims while it is not the one in use.
            cx.notify();
            if window.is_window_active() {
                crate::windows::activated(window.window_handle(), cx);
                // Another window may have opened folders meanwhile.
                Self::load_recent_folders(cx);
                // Other programs may have changed files that are not watched.
                this.reload_changed_files(window, cx);
                // A while away is a while in which a release may have come out.
                crate::updates::window_activated(cx);
            } else {
                this.auto_save_window_left(window, cx);
            }
        })
        .detach();
        // The element that had the focus left the window, such as the welcome page or a
        // dialog that closed: with nothing focused no workspace shortcut would reach us.
        cx.on_focus_lost(window, |this, window, cx| this.focus_active(window, cx))
            .detach();
        cx.observe_global_in::<Layers>(window, Self::layers_changed)
            .detach();
        // The saved connections are listed anew when another run of Vireo changed them.
        crate::connections::on_change(cx, Self::sync_remote).detach();
        Self::watch_updates(window, cx);
        cx.on_release(Self::release_settings_folder).detach();
        window.on_window_should_close(cx, move |window, cx| {
            workspace
                .update(cx, |this, cx| this.should_close(window, cx))
                .unwrap_or(true)
        });
    }

    // --- Items -----------------------------------------------------------

    /// The editor showing in the focused group, none while the settings
    /// tab does.
    fn active_editor(&self) -> Option<&Entity<EditorView>> {
        self.group_editor(self.focused_group())
    }

    /// Reacts to what an editor reports.
    fn editor_event(
        &mut self,
        editor: &Entity<EditorView>,
        event: EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.inline_event(editor, &event, window, cx) {
            return;
        }
        match event {
            EditorEvent::Changed => self.editor_changed(editor, window, cx),
            EditorEvent::Saved => self.editor_saved(editor, window, cx),
            EditorEvent::FocusLost => self.auto_save_editor_left(editor, window, cx),
            EditorEvent::RetryLoading => self.retry_reading_of(editor, window, cx),
            EditorEvent::ChipClicked { words, alternate } => {
                self.note_chip_clicked(editor, &words, alternate, window, cx);
            }
            EditorEvent::SelectionsChanged | EditorEvent::FoldsChanged => {
                self.selections_moved(editor, cx);
            }
            EditorEvent::Revealed => self.reveal_editor_area(cx),
            EditorEvent::FontZoomRequested { inward } => Self::zoom_editor_font(inward, window, cx),
            EditorEvent::Scrolled => {
                self.remember_soon(cx);
                self.inlay_viewport_moved(editor, window, cx);
            }
            EditorEvent::CompletionRequested { offset, trigger } => {
                self.lsp_complete(editor, offset, trigger, window, cx);
            }
            EditorEvent::CompletionResolveRequested { key, immediate } => {
                self.lsp_resolve_completion(editor, key, immediate, window, cx);
            }
            EditorEvent::CompletionDocsToggled { visible } => {
                self.completion_docs_toggled(visible, window, cx);
            }
            EditorEvent::HoverRequested { offset } => {
                self.hover_requested(editor, offset, window, cx);
            }
            EditorEvent::BreakpointRequested { line, change } => {
                self.breakpoint_requested(editor, line, change, window, cx);
            }
            EditorEvent::BookmarkRequested { line } => self.bookmark_requested(editor, line, cx),
            EditorEvent::ExplainRequested { diagnostic } => {
                self.explain_diagnostic(editor, &diagnostic, window, cx);
            }
            event @ (EditorEvent::LinkClicked { .. }
            | EditorEvent::PathLinkProbe { .. }
            | EditorEvent::PathLinkClicked { .. }) => {
                self.link_event(editor, event, window, cx);
            }
            EditorEvent::DefinitionRequested { offset } => {
                self.lsp_definition(editor, offset, window, cx);
            }
            EditorEvent::DefinitionPeekRequested { offset } => {
                self.lsp_definition_peek(editor, offset, window, cx);
            }
            EditorEvent::RenameRequested { offset } => {
                self.lsp_rename(editor, offset, window, cx);
            }
            EditorEvent::ReferencesRequested { offset } => {
                self.lsp_references(editor, offset, window, cx);
            }
            event @ (EditorEvent::FormatRequested
            | EditorEvent::FormatSelectionRequested { .. }
            | EditorEvent::Pasted { .. }) => self.formatting_event(editor, event, window, cx),
            EditorEvent::CodeActionsRequested { start, end } => {
                self.lsp_code_actions(editor, start..end, window, cx);
            }
            EditorEvent::EmmetWrapRequested { range } => self.emmet_wrap(editor, range, window, cx),
            EditorEvent::CodeActionChosen { index } => {
                self.code_action_chosen(editor, index, window, cx);
            }
            EditorEvent::SignatureHelpRequested { offset } => {
                self.lsp_signature_help(editor, offset, window, cx);
            }
            EditorEvent::InlineSuggestionRequested
            | EditorEvent::CodeLensClicked { .. }
            | EditorEvent::BlockClicked { .. } => {}
            event @ (EditorEvent::BlameRequested
            | EditorEvent::CommitDetailsRequested { .. }
            | EditorEvent::CommitChangesRequested { .. }
            | EditorEvent::StageHunks { .. }) => self.git_event(editor, event, window, cx),
            EditorEvent::ChangesRequested => self.show_changes_of(editor, window, cx),
            EditorEvent::HistoryRequested => Self::show_history_of(editor, window, cx),
            EditorEvent::ScratchRequested => self.add_scratch_here(editor, window, cx),
            EditorEvent::ConflictCompareRequested {
                current_label,
                current_text,
                incoming_label,
                incoming_text,
            } => {
                let (current, incoming) = (
                    (current_label, current_text),
                    (incoming_label, incoming_text),
                );
                self.show_conflict_sides(editor, current, incoming, window, cx);
            }
            EditorEvent::RunRequested { runnable, action } => {
                self.run_requested(editor, runnable, action, window, cx);
            }
        }
    }

    /// Handles what an editor asks of the repository: blame, commit details and staging.
    fn git_event(
        &mut self,
        editor: &Entity<EditorView>,
        event: EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            EditorEvent::BlameRequested => self.load_blame(editor, cx),
            EditorEvent::CommitDetailsRequested { id } => {
                Self::load_commit_details(editor, id, cx);
            }
            EditorEvent::CommitChangesRequested { commit } => {
                self.open_blame_commit(editor, &commit, window, cx);
            }
            EditorEvent::StageHunks { version, rows } => {
                self.stage_hunks(editor, version, rows, window, cx);
            }
            _ => {}
        }
    }

    /// The cursors or the folds of `editor` moved: what follows the cursor is brought along.
    fn selections_moved(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        self.cursor_moved(editor, cx);
        self.schedule_lightbulb(editor, cx);
        self.remember_soon(cx);
        self.request_nav_sync(cx);
        cx.notify();
    }

    /// The text of `editor` changed: everything that follows it is brought along.
    fn editor_changed(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keep_diff_tab_if_shown(editor);
        self.note_edited(editor, window, cx);
        self.sync_settings_guard(cx);
        self.sync_config_diagnostics(editor, cx);
        self.schedule_auto_save(editor, window, cx);
        self.lsp_changed(editor, cx);
        self.schedule_lightbulb(editor, cx);
        self.schedule_outline(editor, window, cx);
        self.schedule_inlay_hints(editor, inlays::SETTLE_DELAY, window, cx);
        self.schedule_fold_ranges(editor, inlays::SETTLE_DELAY, window, cx);
        self.schedule_diff(editor, cx);
        self.follow_marked_lines(editor, cx);
        self.extension_text_changed(editor, cx);
        self.ext_text_changed(editor, window, cx);
        self.ext_inline_text_changed(editor, window, cx);
        self.sync_window_title(window, cx);
        cx.notify();
    }

    fn add_item(
        &mut self,
        editor: Editor,
        path: Option<PathBuf>,
        replace_pristine: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.new(|cx| {
            let mut view = EditorView::new(editor, window, cx);
            view.set_path(path, cx);
            view
        });
        let events = Self::watch_editor(&view, window, cx);
        Self::install_menu_context(&view, cx);
        self.docs.open(view.entity_id());
        self.lsp_open(&view, window, cx);
        self.schedule_outline(&view, window, cx);
        self.refresh_ext_features_on_open(&view, window, cx);
        self.load_git_base(&view, cx);
        self.apply_editor_settings(&view, window, cx);
        self.setup_note_editor(&view, cx);
        self.sync_config_diagnostics(&view, cx);
        if !self.extensions_ui.raw_problems.is_empty() {
            self.apply_extension_diagnostics(&view, cx);
        }
        if let Some(path) = view.read(cx).path().map(Path::to_path_buf) {
            crate::extensions::check_extension_of(&path, cx);
        }
        self.restore_file_state(&view, cx);
        self.apply_task_diagnostics(&view, cx);
        self.apply_run_states(&view, cx);
        self.apply_breakpoint_marks(&view, cx);
        self.apply_bookmark_marks(&view, cx);
        self.draw_extension_marks(&view, None, cx);
        self.draw_extension_diagnostics(&view, cx);
        let opened = view.clone();
        let key = TabKey::Editor(view.entity_id());
        let item = Item {
            editor: view,
            _events: events,
        };

        // A fresh untitled tab nobody typed in is replaced rather than kept.
        let pristine = self
            .active_editor()
            .filter(|editor| {
                replace_pristine
                    && is_pristine(editor, cx)
                    && !self.docs.has_other_views(editor.entity_id())
            })
            .cloned();
        self.items.push(item);
        match pristine {
            Some(replaced) => {
                self.lsp_close(&replaced);
                self.docs.close(replaced.entity_id());
                self.items.retain(|item| item.editor != replaced);
                self.area
                    .groups
                    .replace(&TabKey::Editor(replaced.entity_id()), key);
                // The file took the place of the empty tab, not its tab group.
                self.area.groups.ungroup(&key);
            }
            None => self.add_tab(key),
        }
        self.sync_preview(window, cx);
        self.reopen_preview(window, cx);
        self.reveal_editor_area(cx);
        self.focus_active(window, cx);
        self.sync_window_title(window, cx);
        self.save_session(cx);
        self.track_visit(cx);
        // After the tab is the active one, so scripts that read the editor see this file.
        self.emit_extension_event(&opened, false, cx);
        cx.notify();
    }

    /// Brings the rest of the window in line with a file just written.
    fn editor_saved(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = editor.read(cx).path().map(Path::to_path_buf) {
            self.settings_saved(&path, window, cx);
            self.keybindings_saved(&path, window, cx);
            self.snippets_saved(&path, window, cx);
            self.task_files_saved(&path);
            self.scratch_note_saved(&path, cx);
            self.tests_file_saved(&path, window, cx);
            self.debug_file_saved(&path, cx);
            crate::extensions::check_extension_of(&path, cx);
            self.apply_view_settings(window, cx);
        }
        self.emit_extension_event(editor, true, cx);
        self.bookmarks_saved(editor, cx);
        self.lsp_saved(editor, window, cx);
        self.refresh_git(cx);
        if editor.read(cx).has_blame() {
            self.load_blame(editor, cx);
        }
        self.sync_window_title(window, cx);
        cx.notify();
    }

    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_with_default_editor(&path, window, cx) {
            return;
        }
        self.open_path_as_text(path, window, cx);
    }

    /// Opens `path` in the text editor, whatever editors extensions offer for its type.
    fn open_path_as_text(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.open_editor(&path, cx) {
            self.activate_editor(&editor, window, cx);
            return;
        }
        if let Some(fs) = self.remote_fs(&path) {
            Self::open_remote(&fs, path, window, cx);
            return;
        }
        // A remote path must never reach the local file system: on Windows
        // it would make the system look for a network server.
        if vireo_remote::is_remote_path(&path) {
            alert(
                window,
                cx,
                "The file could not be opened.",
                "Its host is not connected. Connect to it again to open its files.",
            );
            return;
        }
        if is_large(&path) {
            Self::open_large(path, window, cx);
            return;
        }
        match load(&path).map(Editor::new) {
            Ok(editor) => self.add_item(editor, Some(path), true, window, cx),
            Err(message) => alert(window, cx, "The file could not be opened.", &message),
        }
    }

    /// Reads a file over the network and opens it once it arrives.
    fn open_remote(fs: &Arc<dyn Fs>, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let fs = Arc::clone(fs);
        cx.spawn_in(window, async move |this, cx| {
            // Looked at before the file is read: what changes while it is read
            // then reads as a change. The host decides what the file is, so a device or a
            // file of any size is not read into memory.
            let metadata = fs.metadata(&path).await.ok();
            let facts = metadata.as_ref().map(disk_facts);
            let bytes = match metadata.as_ref().and_then(unreadable_over_connection) {
                Some(reason) => Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    reason,
                )),
                None => fs.read(&path).await,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                // Opened twice while the first read was in flight.
                if let Some(editor) = this.open_editor(&path, cx) {
                    this.activate_editor(&editor, window, cx);
                } else {
                    let editor = match bytes {
                        Ok(bytes) => {
                            Editor::from_bytes(&bytes, &path, facts).map_err(|err| err.to_string())
                        }
                        // A new file in a remote folder starts empty, like locally;
                        // that it appears meanwhile is a change.
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                            let mut buffer = Buffer::default();
                            buffer.note_disk(&path, None);
                            Ok(Editor::new(buffer))
                        }
                        Err(err) => Err(err.to_string()),
                    };
                    match editor {
                        Ok(editor) => this.add_item(editor, Some(path.clone()), true, window, cx),
                        Err(message) => {
                            alert(window, cx, "The file could not be opened.", &message);
                        }
                    }
                }
                this.file_arrived(&path, window, cx);
            });
        })
        .detach();
    }

    /// The view of the file at `path`, when it is open: the one in the
    /// focused group if it has one there, else the first by group and tab.
    pub(super) fn open_editor(
        &self,
        path: &Path,
        cx: &Context<Self>,
    ) -> Option<Entity<EditorView>> {
        let shows = |editor: &&Entity<EditorView>| editor.read(cx).path() == Some(path);
        self.group_editors_ref(self.focused_group())
            .find(shows)
            .or_else(|| self.tabs().find(shows))
            .cloned()
    }

    fn remove_item(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.items.iter().position(|item| item.editor == *editor) else {
            return;
        };
        // Taken before the preview goes, which the state says was open.
        self.remember_file(editor, cx);
        self.remember_soon(cx);
        self.forget_untitled(editor);
        self.leave_visit(editor, cx);
        self.forget_blame(editor);
        self.remove_tab(TabKey::Editor(editor.entity_id()));
        match self.docs.close(editor.entity_id()) {
            // Another view keeps the document open. The host stays, out of
            // sight, when it was the one closed: it holds what the window
            // knows of the document.
            Closed::View { host } if host == editor.entity_id() => {}
            Closed::View { .. } => {
                self.items.remove(index);
            }
            Closed::Document { host } => self.release_document(host, editor),
        }
        if self
            .preview
            .as_ref()
            .is_some_and(|preview| preview.read(cx).source() == editor)
        {
            self.preview = None;
        }
        self.sync_diff(window, cx);
        self.sync_settings_guard(cx);
        self.save_session(cx);
        self.sync_preview(window, cx);
        self.focus_active(window, cx);
        self.sync_window_title(window, cx);
        self.track_visit(cx);
        cx.notify();
    }

    /// Forgets what the window knew of a document, once its last view is
    /// closed: `host` held it, `last` was the view closed.
    fn release_document(&mut self, host: EntityId, last: &Entity<EditorView>) {
        let host = self
            .items
            .iter()
            .find(|item| item.editor.entity_id() == host)
            .map_or_else(|| last.clone(), |item| item.editor.clone());
        self.lsp_close(&host);
        self.outlines.forget(host.entity_id());
        self.forget_git(&host);
        self.auto_saves.cancel(host.entity_id());
        self.told.conflicts.remove(&host.entity_id());
        self.told.save_failures.remove(&host.entity_id());
        self.items
            .retain(|item| item.editor != host && item.editor != *last);
    }

    pub(crate) fn close_item(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = editor.clone();
        let batch = self.area.closed.begin();
        self.confirm_discard(
            editor,
            window,
            cx,
            Box::new(move |this, window, cx| this.close_remembering(batch, &target, window, cx)),
        );
    }

    /// Focuses what the active tab shows, or the panel while that hides it.
    fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel_fills() {
            self.focus_bottom(window, cx);
            return;
        }
        // The tabs under a visit of the welcome page do not take the keys.
        if self.is_visiting_welcome() {
            window.focus(self.welcome.focus_handle(), cx);
            return;
        }
        if let Some(settings) = self.active_settings() {
            let handle = settings.focus_handle(cx);
            window.focus(&handle, cx);
            return;
        }
        if let Some(graph) = self.active_commit_graph() {
            let handle = graph.focus_handle(cx);
            window.focus(&handle, cx);
            return;
        }
        if let Some(handle) = self.active_scratch_focus(cx) {
            window.focus(&handle, cx);
            return;
        }
        if let Some(handle) = self.active_request_focus(cx) {
            window.focus(&handle, cx);
            return;
        }
        if let Some(handle) = self.active_surface_focus(cx) {
            window.focus(&handle, cx);
            return;
        }
        if let Some(shortcuts) = self.active_shortcuts() {
            let handle = shortcuts.focus_handle(cx);
            window.focus(&handle, cx);
            return;
        }
        if let Some(diff) = self.active_diff(cx) {
            let handle = diff.focus_handle(cx);
            window.focus(&handle, cx);
            return;
        }
        if let Some(browser) = self.active_browser() {
            let handle = browser.focus_handle(cx);
            window.focus(&handle, cx);
            return;
        }
        match self.active_editor() {
            Some(editor) => {
                let handle = editor.focus_handle(cx);
                window.focus(&handle, cx);
            }
            None if self.shows_welcome() => window.focus(self.welcome.focus_handle(), cx),
            None => window.focus(&self.focus_handle, cx),
        }
    }

    /// Every open editor, group by group in the order of their tabs.
    pub(crate) fn tabs(&self) -> impl Iterator<Item = &Entity<EditorView>> {
        self.area
            .groups
            .groups()
            .into_iter()
            .flat_map(|group| group.tabs.iter())
            .filter_map(|key| self.editor_for(*key))
    }

    /// Whether the Markdown preview is showing.
    pub(crate) fn preview_open(&self) -> bool {
        self.preview.is_some()
    }

    /// `path` relative to the folder that holds it, with `/` separators.
    pub(crate) fn relative_to_project(&self, path: &Path) -> Option<String> {
        let relative = path.strip_prefix(self.root_for(path)?).ok()?;
        Some(
            relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
        )
    }

    /// Whether `path` lives on a remote host rather than this machine.
    pub(crate) fn is_remote_file(path: &Path) -> bool {
        vireo_remote::is_remote_path(path)
    }

    /// Brings the window title, the edited marker and the file tree
    /// highlight in line with the active tab.
    fn sync_window_title(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_scratch_shown(cx);
        self.sync_requests_shown(cx);
        // The tabs under a visit of the welcome page are not what the window shows.
        let shown = self.active_editor().filter(|_| !self.is_visiting_welcome());
        let path = shown.and_then(|editor| editor.read(cx).path().map(Path::to_path_buf));
        let mut parts = Vec::new();
        if let Some(editor) = shown {
            parts.push(file_name(editor.read(cx).path()).to_string());
        } else if self.is_visiting_welcome() {
            // Nothing of the tabs underneath is named.
        } else if self.settings_active() {
            parts.push("Settings".to_owned());
        } else if self.commit_graph_active() {
            parts.push("Commits".to_owned());
        } else if self.shortcuts_active() {
            parts.push("Keyboard Shortcuts".to_owned());
        } else if let Some(browser) = self.active_browser() {
            parts.push(browser.read(cx).title());
        }
        if let Some(name) = self.folder_name() {
            parts.push(name);
        }
        parts.push("Vireo".to_owned());
        window.set_window_title(&parts.join(" - "));
        window.set_window_edited(self.items.iter().any(|item| is_dirty(&item.editor, cx)));
        for project in &self.projects {
            project
                .panel
                .update(cx, |panel, cx| panel.set_active_file(path.as_deref(), cx));
        }
    }

    /// Opens `path` and selects `range`, byte offsets within 0-based `line`.
    fn open_at(
        &mut self,
        path: &Path,
        line: u32,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_path(path.to_path_buf(), window, cx);
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        if editor.read(cx).path() != Some(path) {
            return;
        }
        editor.update(cx, |view, cx| {
            let buffer = view.editor().buffer();
            let row = line as usize;
            let start = buffer.point_to_offset(Point {
                row,
                column: range.start,
            });
            let end = buffer.point_to_offset(Point {
                row,
                column: range.end,
            });
            drop(buffer);
            view.select_range(start..end, window, cx);
        });
    }

    /// Focuses the search query, seeded with the editor selection when it
    /// is a short single-line piece of text.
    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seed = self.active_editor().and_then(|editor| {
            let editor = editor.read(cx).editor();
            let range = editor.selections().newest().range();
            let text = editor.buffer().slice(range).to_string();
            (!text.is_empty() && !text.contains('\n') && text.len() <= 200).then_some(text)
        });
        self.search_panel.update(cx, |panel, cx| {
            if let Some(seed) = &seed {
                panel.set_query(seed, window, cx);
            }
            panel.focus_query(true, window, cx);
        });
        // A query field that has never been drawn does not take focus, so
        // it is focused again once the panel is on screen.
        let panel = self.search_panel.clone();
        window.on_next_frame(move |window, cx| {
            panel.update(cx, |panel, cx| panel.focus_query(false, window, cx));
        });
    }

    fn render_search(&self) -> AnyElement {
        self.search_panel.clone().into_any_element()
    }

    fn toggle_preview(&mut self, _: &TogglePreview, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview.take().is_some() {
            self.remember_soon(cx);
            cx.notify();
            return;
        }
        if let Some(editor) = self
            .active_editor()
            .cloned()
            .filter(|editor| is_markdown(editor, cx))
        {
            self.open_preview(&editor, window, cx);
        }
    }

    /// Shows the preview of `editor` beside it.
    fn open_preview(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let preview = cx.new(|cx| MarkdownPreview::new(editor.clone(), window, cx));
        cx.subscribe_in(&preview, window, |this, _, event, window, cx| {
            let crate::markdown_preview::PreviewEvent::OpenFile(path) = event;
            this.open_path(path.clone(), window, cx);
        })
        .detach();
        self.preview = Some(preview);
        self.remember_soon(cx);
        cx.notify();
    }

    /// Reacts to a press on the preview's edge: a drag starts, a double
    /// click restores the default share.
    fn press_preview_edge(&mut self, press: Press, cx: &mut Context<Self>) {
        match press {
            Press::Drag => self.preview_resizing = true,
            Press::Reset => {
                self.preview_share = PREVIEW_SHARE_DEFAULT;
                if let Some(preview) = &self.preview {
                    preview.update(cx, MarkdownPreview::resync);
                }
            }
        }
        cx.notify();
    }

    /// Follows the pointer while the edge of the preview is dragged.
    fn resize_preview(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.preview_resizing {
            return;
        }
        if event.dragging() {
            // The preview takes a share of the group it sits in.
            let body = self
                .area
                .measured
                .get(&groups::Spot::Group(self.focused_group()));
            let (right, area) = body.map_or_else(
                || (window.viewport_size().width, window.viewport_size().width),
                |body| (body.right(), body.size.width),
            );
            self.preview_share = ((right - event.position.x).as_f32() / area.as_f32().max(1.0))
                .clamp(*PREVIEW_SHARE.start(), *PREVIEW_SHARE.end());
            if let Some(preview) = &self.preview {
                preview.update(cx, MarkdownPreview::resync);
            }
        } else {
            self.preview_resizing = false;
        }
        cx.notify();
    }

    /// Points the preview at the active tab when that is Markdown too.
    fn sync_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_diff(window, cx);
        let Some(preview) = self.preview.clone() else {
            return;
        };
        if let Some(editor) = self
            .active_editor()
            .cloned()
            .filter(|editor| is_markdown(editor, cx))
        {
            preview.update(cx, |preview, cx| preview.set_source(editor, window, cx));
        }
    }

    // --- Actions ---------------------------------------------------------

    fn new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        // A new file is always a new tab, even next to an empty one.
        self.add_item(Editor::new(Buffer::default()), None, false, window, cx);
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    fn open(&mut self, _: &Open, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                for path in paths {
                    this.open_path(path, window, cx);
                }
            });
        })
        .detach();
    }

    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        if self.save_active_surface(window, cx) {
            return;
        }
        if let Some(editor) = self.active_editor().cloned() {
            self.save_then(&editor, window, cx, Box::new(|_, _, _| {}));
        }
    }

    fn save_as(&mut self, _: &SaveAs, window: &mut Window, cx: &mut Context<Self>) {
        let remote = self.active_editor().cloned().and_then(|editor| {
            let remote = self.remote_mapping(editor.read(cx).path()?)?;
            Some((editor, remote))
        });
        if let Some((editor, remote)) = remote {
            self.save_remote_as(editor, remote, window, cx);
            return;
        }
        if let Some(editor) = self.active_editor().cloned()
            && !Self::refuse_to_save_partial(&editor, false, window, cx)
        {
            Self::save_as_then(&editor, window, cx, Box::new(|_, _, _| {}));
        }
    }

    fn close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_active() {
            self.close_settings(window, cx);
        } else if self.commit_graph_active() {
            self.close_commit_graph(window, cx);
        } else if self.shortcuts_active() {
            self.close_shortcuts(window, cx);
        } else if let Some(id) = self.active_browser().map(Entity::entity_id) {
            self.close_browser(id, window, cx);
        } else if let Some(id) = self.active_request().map(|view| view.entity_id()) {
            self.close_request_asking(id, window, cx);
        } else if let Some(id) = self.active_surface_id() {
            self.close_surface_asking(id, window, cx);
        } else if let Some(editor) = self.active_editor().cloned() {
            self.close_item(&editor, window, cx);
        }
    }

    fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.step_tab(true, window, cx);
    }

    fn previous_tab(&mut self, _: &PreviousTab, window: &mut Window, cx: &mut Context<Self>) {
        self.step_tab(false, window, cx);
    }

    /// Moves to the next or previous tab of the focused group, wrapping
    /// around. Tabs of a collapsed tab group are passed over.
    fn step_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let group = self.area.groups.focused_group();
        if let Some(next) = group.step(forward) {
            self.activate_tab(group.id, next, window, cx);
        }
    }

    // --- Saving and confirmation -----------------------------------------

    // Runs `then` once the file is safely on disk; it is dropped if the user
    // cancels the save dialog or the write fails.
    fn save_then(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        self.save_with(editor, Saving::Asked, window, cx, then);
    }

    /// Saves like [`Workspace::save_then`], with what `saving` says of how far
    /// the person is asked for things on the way.
    fn save_with(
        &mut self,
        editor: &Entity<EditorView>,
        saving: Saving,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        // Only the start of the file is here: saving it would lose the rest.
        if Self::refuse_to_save_partial(editor, saving == Saving::Auto, window, cx) {
            return;
        }
        // Formatting first, when asked for and something can, then the save. A save that nobody
        // asked for writes the text as it is.
        let format_on_save = self
            .editor_settings(editor, cx)
            .settings
            .files
            .format_on_save;
        if saving
            .steps(format_on_save, editor.read(cx).path().is_some())
            .format
        {
            let target = editor.clone();
            self.format_document(
                editor,
                window,
                cx,
                Some(Box::new(move |this, window, cx| {
                    this.save_now(&target, saving, window, cx, then);
                })),
            );
            return;
        }
        self.save_now(editor, saving, window, cx, then);
    }

    /// Writes the file now, after the save-time tidying.
    fn save_now(
        &mut self,
        editor: &Entity<EditorView>,
        saving: Saving,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let resolved = self.editor_settings(editor, cx);
        let files = &resolved.settings.files;
        let tidy = saving.steps(false, false).tidy;
        editor.update(cx, |view, cx| {
            // Tidying the text changes it under the cursor, which is for a save asked for.
            if tidy {
                view.prepare_for_save(
                    files.trim_trailing_whitespace,
                    files.insert_final_newline,
                    window,
                    cx,
                );
            }
            // What .editorconfig asks of the bytes written, without a
            // change of the text.
            if let Some(ending) = resolved.line_ending
                && view.editor().buffer().line_ending() != ending
            {
                view.editor_mut(cx).set_line_ending(ending);
            }
            if let Some(mark) = resolved.byte_order_mark
                && view.editor().buffer().has_bom() != mark
            {
                view.editor_mut(cx).set_bom(mark);
            }
        });
        self.save_unless_changed(editor, saving, window, cx, then);
    }

    /// Writes the file of `editor` on this machine, replacing what is there.
    fn save_local(
        &mut self,
        editor: &Entity<EditorView>,
        saving: Saving,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        self.keep_before_save(editor, cx);
        match editor.update(cx, EditorView::save) {
            // A file without a name is for the person to name, which a save by itself never asks.
            None if saving == Saving::Auto => {}
            None => Self::save_as_then(editor, window, cx, then),
            Some(Ok(())) => {
                self.auto_save_recovered(editor);
                then(self, window, cx);
            }
            Some(Err(err)) => self.save_failed(editor, saving, &err.to_string(), window, cx),
        }
    }

    fn save_as_then(
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let current = editor.read(cx).path().map(Path::to_path_buf);
        let directory = current
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(std::env::home_dir)
            .unwrap_or_default();
        let name = file_name(current.as_deref());
        let chosen = cx.prompt_for_new_path(&directory, Some(&name));
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                editor.update(cx, |view, cx| view.set_path(Some(path), cx));
                this.save_then(&editor, window, cx, then);
                this.sync_window_title(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    // Asks to save unsaved changes in `editor` before `then` discards it. A
    // document other views still show is not discarded by closing one.
    fn confirm_discard(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let items = self.dirty_of(std::slice::from_ref(editor), &[], cx);
        self.resolve_unsaved(items, window, cx, then);
    }

    // Saves each editor in turn, then runs `then`; stops if any save is
    // cancelled or fails.
    fn save_all_then(
        &mut self,
        mut editors: Vec<Entity<EditorView>>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        if editors.is_empty() {
            then(self, window, cx);
            return;
        }
        let editor = editors.remove(0);
        self.activate_editor(&editor, window, cx);
        self.save_then(
            &editor,
            window,
            cx,
            Box::new(move |this, window, cx| this.save_all_then(editors, window, cx, then)),
        );
    }

    /// Whether the window may close now. With unsaved files it asks first
    /// and closes the window itself once they are dealt with.
    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Files that were about to save themselves are not asked about.
        self.flush_auto_saves(window, cx);
        self.flush_settings(cx);
        self.flush_scratch(cx);
        // The requests as they stand, edited since the last time the tabs changed.
        self.save_session(cx);
        self.remember_before_close(cx);
        if self.close_confirmed {
            return true;
        }
        let close: Then = Box::new(|this, window, cx| {
            this.close_confirmed = true;
            crate::windows::closing(window.window_handle(), cx);
            window.remove_window();
        });
        // The requests of the tabs are kept for the next start only with the last window.
        let lost = !crate::windows::reopened_on_close(cx);
        if self.ask_to_close(window, cx, lost, close).is_some() {
            crate::windows::closing(window.window_handle(), cx);
            return true;
        }
        false
    }

    /// Asks about the unsaved files before the application quits, then
    /// runs `then`; nothing runs when the answer is Cancel. The window
    /// stays open, since quitting closes them all.
    pub(crate) fn confirm_quit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Box<dyn FnOnce(&mut vireo_ui::gpui::App)>,
    ) {
        self.flush_auto_saves(window, cx);
        self.flush_settings(cx);
        self.flush_scratch(cx);
        // The requests as they stand, edited since the last time the tabs changed.
        self.save_session(cx);
        self.remember_before_close(cx);
        if self.hosts().any(|editor| is_dirty(editor, cx)) {
            window.activate_window();
        }
        let proceed: Then = Box::new(move |_, _, cx| then(cx));
        // Quitting keeps the window as it is for the next start, with the requests of its tabs
        // as they stand, so only files that are not saved are asked about.
        if let Some(proceed) = self.ask_to_close(window, cx, false, proceed) {
            proceed(self, window, cx);
        }
    }

    /// Asks what to do with the unsaved files and runs `then` once each is
    /// saved or given up. With `requests` the requests of the tabs that were
    /// changed are asked about too, for a window whose session is not kept.
    /// With nothing to ask it gives `then` back, unrun.
    fn ask_to_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        requests: bool,
        then: Then,
    ) -> Option<Then> {
        let mut dirty: Vec<_> = self
            .hosts()
            .filter(|editor| is_dirty(editor, cx))
            .cloned()
            .map(unsaved::Dirty::Editor)
            .collect();
        if requests {
            dirty.extend(
                self.request_tab_keys()
                    .into_iter()
                    .filter_map(|key| self.request_for(key))
                    .filter(|view| view.read(cx).is_dirty(cx))
                    .cloned()
                    .map(unsaved::Dirty::Request),
            );
        }
        if dirty.is_empty() {
            return Some(then);
        }
        self.resolve_unsaved(dirty, window, cx, then);
        None
    }

    // --- Rendering -------------------------------------------------------

    /// What the title bar holds: the logo, the menus, the history buttons, the name of the
    /// folder and the file, with the dot of the window's accent before it, and the gear.
    fn render_title(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let nav = self.render_nav_buttons(cx);
        let folder = self.folder_name();
        // The path inside the folder tells apart files of the same name.
        let file = self.active_editor().map_or_else(
            || {
                self.settings_active()
                    .then(|| SharedString::from("Settings"))
                    .or_else(|| {
                        self.commit_graph_active()
                            .then(|| SharedString::from("Commits"))
                    })
                    .or_else(|| {
                        self.shortcuts_active()
                            .then(|| SharedString::from("Keyboard Shortcuts"))
                    })
            },
            |editor| {
                let path = editor.read(cx).path();
                Some(
                    path.and_then(|path| self.picked_path(path))
                        .map_or_else(|| file_name(path), SharedString::from),
                )
            },
        );
        // A visit of the welcome page covers the tabs, so no file is named.
        let file = file.filter(|_| !self.is_visiting_welcome());
        let layout = menu_bar::fitted_layout(
            settings::menu_bar_style(cx).layout(),
            window.viewport_size().width.as_f32(),
        );
        self.menu_bar
            .update(cx, |bar, cx| bar.set_layout(layout, cx));
        let folder = folder.map(|folder| self.title_folder(folder.into(), window, cx));
        let theme = cx.theme();
        let view = cx.entity().downgrade();
        let room = self.parts.title_room();
        let shown = room.is_enough();
        // With room for one part only, the folder keeps it, and the file is left out.
        let parts = usize::from(folder.is_some()) + usize::from(file.is_some());
        let file = file.filter(|_| room.is_enough_for(parts));
        let title = title_row(room, move |cx| {
            let _ = view.update(cx, |_, cx| cx.notify());
        })
        .when(shown, |row| {
            row.children(folder).when_some(file, |row, file| {
                row.child(title_part(file).text_color(theme.muted_foreground))
            })
        });
        h_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            // What does not fit is cut, and never drawn under the window controls.
            .overflow_hidden()
            .items_center()
            .gap(zoomed(6.0))
            .child(Self::render_logo(cx))
            .when(!native_menu::IS_NATIVE, |bar| bar.child(self.menu_bar.clone()))
            .child(nav)
            .child(title)
            .children(crate::updates::pill(cx))
            .child(manage::manage_button())
    }
}

impl Workspace {
    /// The editor area for the focused group's tab, or the empty state without one.
    fn render_main(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let editor_area = window.viewport_size().width.as_f32()
            - sidebar::rail::scaled_width(cx)
            - if self.sidebar.visible {
                vireo_ui::zoom::scale(self.sidebar_width(window, cx).as_f32())
            } else {
                0.0
            };
        self.render_area(editor_area, window, cx)
    }

    /// The status bar for the focused group's tab, with the editor it shows and what it shows
    /// of it, or the one without a file when there is none.
    fn render_status(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<(Entity<EditorView>, status_bar::Shown)>) {
        let Some(editor) = self
            .active_editor()
            .filter(|_| !self.is_visiting_welcome())
            .cloned()
        else {
            return (self.empty_status(cx), None);
        };
        let view = editor.read(cx);
        let language = view.language().map(|language| language.name());
        let shown = status_bar::Shown::of(view.editor(), language);
        let mut summary = self.lsp_summary();
        summary.extra = self.extension_status_items(language, cx);
        summary.branch = self.branch_summary(cx);
        summary.task = self.task_status();
        if let Some(activity) = self.remote_activity() {
            summary.activity = Some(activity.to_string());
        }
        summary.remote = self.remote_badge();
        summary.restricted = self.is_restricted(cx);
        let width = window.viewport_size().width;
        let bar = status_bar::render(&shown, &summary, width, window, cx).into_any_element();
        (bar, Some((editor, shown)))
    }

    /// The status bar shown with no file in view.
    fn empty_status(&self, cx: &Context<Self>) -> AnyElement {
        status_bar::render_empty(
            &LspSummary {
                activity: self.remote_activity().map(|activity| activity.to_string()),
                branch: self.branch_summary(cx),
                task: self.task_status(),
                remote: self.remote_badge(),
                restricted: self.is_restricted(cx),
                // With no editor, the items that are not for one language still show, and with
                // them the progress of what an extension is doing.
                extra: self.extension_status_items(None, cx),
                ..self.lsp_summary()
            },
            cx,
        )
        .into_any_element()
    }
}

impl Workspace {
    /// What the pointer does in the window: the buttons of the mouse that go back and forward,
    /// and the drags that resize the preview, the groups and the tab list. Every press and
    /// scroll tells the work behind the window that somebody is using it.
    fn pointer_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.capture_any_mouse_down(cx.listener(Self::navigation_buttons))
            .capture_any_mouse_down(|_, _, _| vireo_platform::attention::note_input())
            .on_scroll(|_, _, _| vireo_platform::attention::note_input())
            .on_mouse_move(cx.listener(Self::resize_preview))
            .on_mouse_move(cx.listener(Self::resize_groups))
            .on_mouse_move(cx.listener(Self::resize_tab_list))
    }

    /// Handlers of the commands about the application itself: what it is, its updates and the
    /// command it puts in a terminal.
    fn application_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::show_about))
            .on_action(cx.listener(Self::check_for_updates))
            .on_action(cx.listener(Self::restart_to_update))
            .on_action(cx.listener(Self::show_update))
            .on_action(cx.listener(Self::install_shell_command))
            .on_action(cx.listener(Self::uninstall_shell_command))
    }

    /// Handlers of the workspace's own commands.
    fn workbench_actions(root: Div, cx: &mut Context<Self>) -> Div {
        Self::application_actions(root, cx)
            .on_action(cx.listener(Self::new_file))
            .on_action(cx.listener(Self::trust_folder))
            .on_action(cx.listener(Self::keep_restricted))
            .on_action(cx.listener(Self::manage_trust))
            .on_action(cx.listener(Self::show_restrictions))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::open_folder))
            .on_action(cx.listener(Self::open_folder_in_new_window))
            .on_action(cx.listener(Self::add_folder_to_workspace))
            .on_action(cx.listener(Self::remove_folder_from_workspace))
            .on_action(cx.listener(Self::save_workspace_as))
            .on_action(cx.listener(Self::open_workspace_file_action))
            .on_action(cx.listener(Self::new_window))
            .on_action(cx.listener(Self::close_window))
            .on_action(cx.listener(Self::switch_window))
            .on_action(cx.listener(Self::choose_accent))
            .on_action(cx.listener(Self::random_accent))
            .on_action(cx.listener(Self::auto_accent))
            .on_action(cx.listener(Self::reset_accent))
            .on_action(cx.listener(Self::clone_repository))
            .on_action(cx.listener(Self::cancel_clone_action))
            .on_action(cx.listener(Self::show_onboarding))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::save_as))
            .on_action(cx.listener(Self::save_all))
            .on_action(cx.listener(Self::toggle_auto_save))
            .on_action(cx.listener(Self::toggle_minimap))
            .on_action(cx.listener(Self::toggle_sticky_scroll))
            .on_action(cx.listener(Self::exit))
            .on_action(cx.listener(Self::close_tab))
            .on_action(cx.listener(Self::new_browser_tab))
            .on_action(cx.listener(Self::open_in_browser))
            .on_action(cx.listener(Self::open_with))
            .on_action(cx.listener(Self::undo_document))
            .on_action(cx.listener(Self::redo_document))
            .on_action(cx.listener(Self::open_web_panel_devtools))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(Self::previous_tab))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::toggle_word_wrap))
            .on_action(cx.listener(Self::toggle_breadcrumbs))
            .on_action(cx.listener(Self::focus_breadcrumbs))
            .on_action(cx.listener(Self::toggle_inlay_hints))
            .on_action(cx.listener(Self::toggle_env_values))
            .on_action(cx.listener(Self::restart_language_servers))
            .on_action(cx.listener(Self::show_explorer))
            .on_action(cx.listener(Self::collapse_all_folders))
            .on_action(cx.listener(Self::refresh_explorer))
            .on_action(cx.listener(Self::reveal_active_file))
            .on_action(cx.listener(Self::show_search))
            .on_action(cx.listener(Self::show_replace))
            .on_action(cx.listener(Self::show_source_control))
            .on_action(cx.listener(Self::go_to_file))
            .on_action(cx.listener(Self::compare_active_file_with))
            .on_action(cx.listener(Self::navigate_back))
            .on_action(cx.listener(Self::navigate_forward))
            .on_action(cx.listener(Self::connect_to_host))
            .on_action(cx.listener(Self::toggle_preview))
            .on_action(cx.listener(Self::explain_error))
            .on_action(cx.listener(Self::toggle_performance_overlay))
            .on_action(cx.listener(Self::open_changes))
            .on_action(cx.listener(Self::show_local_history))
            .on_action(cx.listener(Self::command_palette))
            .on_action(cx.listener(Self::export_settings))
            .on_action(cx.listener(Self::import_settings))
            .on_action(cx.listener(Self::reset_settings))
            .on_action(cx.listener(Self::clear_command_history))
            .on_action(cx.listener(Self::reset_dismissed_notices))
            .on_action(cx.listener(Self::go_to_line))
            .on_action(cx.listener(Self::go_to_symbol_in_file))
            .on_action(cx.listener(Self::go_to_symbol_in_workspace))
            .on_action(cx.listener(Self::select_language))
            .on_action(cx.listener(Self::select_indentation))
            .on_action(cx.listener(Self::configure_snippets))
            .on_action(cx.listener(Self::insert_snippet))
            .on_action(cx.listener(Self::select_line_ending))
            .on_action(cx.listener(Self::close_other_tabs))
            .on_action(cx.listener(Self::close_tabs_to_right))
            .on_action(cx.listener(Self::close_all_tabs))
            .on_action(cx.listener(Self::select_theme))
            .on_action(cx.listener(Self::select_icon_theme))
            .on_action(cx.listener(Self::open_extensions_folder))
            .on_action(cx.listener(Self::reload_extensions))
            .on_action(cx.listener(Self::run_extension_action))
            .on_action(cx.listener(Self::open_extension_file))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::open_settings_json))
            .on_action(cx.listener(Self::open_folder_settings_json))
            .on_action(cx.listener(Self::open_keybindings_file))
            .on_action(cx.listener(Self::show_keybindings))
            .on_action(cx.listener(Self::next_problem))
            .on_action(cx.listener(Self::previous_problem))
            .on_action(cx.listener(Self::zoom_in))
            .on_action(cx.listener(Self::zoom_out))
            .on_action(cx.listener(Self::reset_zoom))
            .on_action(cx.listener(Self::close_folder))
    }
}

/// A picker floating at the top of the window, under the title bar.
fn picker_overlay(picker: impl IntoElement) -> Div {
    div()
        .absolute()
        .top(zoomed(TITLE_BAR_HEIGHT + 8.0))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(picker)
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(overlay) = &self.perf_overlay {
            overlay.read(cx).frame_started();
        }
        // Sizes in rems, such as the padding and gaps of the rows, follow the zoom.
        window.set_rem_size(vireo_ui::zoom::rem_size());
        vireo_ui::zoom::set_screen_scale(window.scale_factor());
        self.sync_panel(cx);
        self.sync_bookmarks_visibility(cx);
        self.sync_ref_roots(cx);
        self.hide_unseen_browsers(cx);
        self.hide_unseen_panels(cx);
        self.crumbs.measure_with(window);
        self.watch_layout(cx);
        let (title, rail, sidebar, status) = self.parts.chrome(
            settings::view_rail(cx),
            self.sidebar.visible.then(|| self.sidebar_width(window, cx)),
        );

        let main = self.render_main(window, cx);
        let (body, _) = panel::body_of(window.viewport_size().height.as_f32());
        let bottom_view = self.bottom_view(cx);
        let reveal = self.parts.panel_reveal(bottom_view.is_some());
        let bottom = bottom_view.map(|view| self.render_panel(view, body, reveal, cx));
        let dragging = self.dragged_edge();
        let fills = self.panel_fills();

        let root = Self::remote_actions(
            Self::bookmark_actions(
                Self::workbench_actions(
                    Self::group_actions(
                        Self::layout_actions(
                            Self::debug_actions(
                                Self::testing_actions(
                                    Self::task_actions(
                                        Self::stash_actions(
                                            Self::git_actions(
                                                Self::scratch_actions(
                                                    Self::extension_actions(v_flex(), cx),
                                                    cx,
                                                ),
                                                cx,
                                            ),
                                            cx,
                                        ),
                                        cx,
                                    ),
                                    cx,
                                ),
                                cx,
                            ),
                            cx,
                        ),
                        cx,
                    ),
                    cx,
                ),
                cx,
            ),
            cx,
        );
        let root = Self::pointer_actions(root, cx);
        let border = self.window_border(window, cx);
        let theme = cx.theme();
        root.key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::cancel_drag_on_escape))
            .capture_key_down(cx.listener(Self::menu_bar_key_down))
            .on_modifiers_changed(cx.listener(Self::menu_bar_modifiers))
            .relative()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(title)
            .children(self.trust_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .children(rail)
                    .children(sidebar)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .when(!fills, |el| el.child(div().flex_1().min_h_0().child(main)))
                            .children(bottom),
                    ),
            )
            .child(status)
            .children(border)
            .when_some(dragging, |el, edge| el.child(ResizeHandle::overlay(edge)))
            .children(self.render_debug_toolbar(window, cx))
            .when_some(self.quick_input.as_ref(), |el, (input, _)| {
                el.child(picker_overlay(input.clone()))
            })
            .when_some(self.go_to.as_ref(), |el, (picker, _)| {
                el.child(picker_overlay(picker.clone()))
            })
            .children(self.perf_overlay.clone())
    }
}

/// What a file system said of a file, as the editor notes it.
/// Why the file `metadata` describes is not read over a connection, when it is not.
fn unreadable_over_connection(metadata: &vireo_fs::Metadata) -> Option<&'static str> {
    if metadata.kind != vireo_fs::FileKind::File {
        Some("It is not a regular file.")
    } else if metadata.len > vireo_remote::LARGEST_READ {
        Some("It is too large to open from another computer.")
    } else {
        None
    }
}

fn disk_facts(metadata: &vireo_fs::Metadata) -> DiskFacts {
    DiskFacts {
        modified: metadata.modified,
        len: metadata.len,
    }
}

pub(crate) fn file_name(path: Option<&Path>) -> SharedString {
    path.and_then(Path::file_name).map_or_else(
        || UNTITLED.into(),
        |name| name.to_string_lossy().into_owned().into(),
    )
}

pub(crate) fn is_dirty(editor: &Entity<EditorView>, cx: &vireo_ui::gpui::App) -> bool {
    editor.read(cx).editor().is_dirty()
}

pub(crate) fn is_markdown(editor: &Entity<EditorView>, cx: &vireo_ui::gpui::App) -> bool {
    editor
        .read(cx)
        .language()
        .is_some_and(|language| language.name() == "Markdown")
}

fn is_pristine(editor: &Entity<EditorView>, cx: &vireo_ui::gpui::App) -> bool {
    let view = editor.read(cx);
    view.path().is_none() && view.editor().buffer().is_empty() && !view.editor().is_dirty()
}

/// Files from this size on are read off the UI thread; below it the read
/// takes a few milliseconds and the file is there for the next frame.
const LARGE_FILE_BYTES: u64 = 4 << 20;

fn is_large(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.len() >= LARGE_FILE_BYTES)
}

/// Reads a file into a buffer, which can cross threads where an editor, with
/// its shared text, cannot.
fn load(path: &Path) -> Result<Buffer, String> {
    if !path.exists() {
        // To be created: that the file appears meanwhile is a change.
        let mut buffer = Buffer::default();
        buffer.note_disk(path, None);
        return Ok(buffer);
    }
    Buffer::open(path).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata(kind: vireo_fs::FileKind, len: u64) -> vireo_fs::Metadata {
        vireo_fs::Metadata {
            kind,
            len,
            modified: None,
            readonly: false,
        }
    }

    #[test]
    fn only_regular_files_of_a_sensible_size_are_read_over_a_connection() {
        use vireo_fs::FileKind;

        assert_eq!(
            unreadable_over_connection(&metadata(FileKind::File, 1024)),
            None
        );
        assert!(unreadable_over_connection(&metadata(FileKind::Other, 0)).is_some());
        assert!(unreadable_over_connection(&metadata(FileKind::Dir, 0)).is_some());
        let too_large = vireo_remote::LARGEST_READ + 1;
        assert!(unreadable_over_connection(&metadata(FileKind::File, too_large)).is_some());
    }
}
