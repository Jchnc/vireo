mod bottom;
mod branches;
mod commands;
mod diff;
mod extension_requests;
mod folds;
mod git;
mod history;
mod inlays;
mod lsp;
mod operations;
mod outline;
mod preferences;
mod project;
mod refactor;
mod remote;
mod search_replace;
mod settings_tab;
mod sidebar;
mod state;
mod symbols;
mod sync;

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use vireo_fs::Fs;

use vireo_editor_core::{Buffer, Editor, Point};
use vireo_editor_view::{EditorEvent, EditorView};
use vireo_ui::gpui::component::{ActiveTheme as _, TitleBar, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, AppContext as _, Context, CursorStyle, Entity, FocusHandle, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, MouseButton, MouseMoveEvent,
    ParentElement as _, PathPromptOptions, Pixels, PromptLevel, Render, SharedString, Styled as _,
    Subscription, Window, div, px, relative,
};

use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::FieldSize;
use vireo_ui::list::LinkRow;

use self::git::Git;
use self::lsp::Lsp;
pub(crate) use self::lsp::LspSummary;
use self::outline::Outlines;
use self::project::{Project, ProjectSource};
use self::settings_tab::SettingsTab;
use self::sidebar::Sidebar;
use self::state::Remembered;
use crate::actions::{
    CloseTab, CommandPalette, ConnectToHost, GoToFile, KEY_CONTEXT, NewFile, NextTab, Open,
    OpenFolder, PreviousTab, Save, SaveAs, ShowSearch, TogglePreview,
};
use crate::breadcrumbs;
use crate::file_finder::{FileFinder, FileFinderEvent};
use crate::keybindings::shortcut;
use crate::markdown_preview::MarkdownPreview;
use crate::quick_input::QuickInput;
use crate::search_panel::{SearchPanel, SearchPanelEvent};
use crate::terminal_panel::TerminalPanel;
use crate::view_state::PREVIEW_SHARE;
use crate::{status_bar, tab_bar};

const UNTITLED: &str = "Untitled";
// Where the quick-open panel hangs from: just below the title bar.
const TITLE_BAR_HEIGHT: f32 = 34.0;

// Continuation run once a save or a confirmation completes. Boxed so that
// chained confirmations (saving several files in turn) have a nameable type.
type Then = Box<dyn FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

struct Item {
    editor: Entity<EditorView>,
    _events: Subscription,
}

/// Root view of a Vireo window: an optional folder in the sidebar and open
/// files as tabs, between the title and status bars.
pub struct Workspace {
    items: Vec<Item>,
    active: usize,
    /// Scroll of the tab strip, and the tab last scrolled into view.
    pub(crate) tab_strip: tab_bar::TabStrip,
    project: Option<Project>,
    lsp: Lsp,
    /// Symbols of the open files, for the breadcrumbs.
    outlines: Outlines,
    git: Git,
    sidebar: Sidebar,
    search_panel: Entity<SearchPanel>,
    finder: Option<(Entity<FileFinder>, Subscription)>,
    quick_input: Option<(Entity<QuickInput>, Subscription)>,
    recent_commands: Vec<&'static str>,
    /// Pending saves of `auto_save = after_delay`, by editor.
    auto_saves: std::collections::HashMap<vireo_ui::gpui::EntityId, vireo_ui::gpui::Task<()>>,
    /// Pending inlay hint requests, by editor; a newer one replaces them.
    inlay_tasks: std::collections::HashMap<vireo_ui::gpui::EntityId, vireo_ui::gpui::Task<()>>,
    /// Pending folding range requests, by editor; a newer one replaces them.
    fold_tasks: std::collections::HashMap<vireo_ui::gpui::EntityId, vireo_ui::gpui::Task<()>>,
    /// Set while a session is reopened, so it is not saved half done.
    restoring: bool,
    /// How files were left, kept for the next time they open.
    remembered: Remembered,
    /// Status bar texts set by extensions, by extension and key.
    extension_status: std::collections::BTreeMap<(String, String), String>,
    terminal: Option<(Entity<TerminalPanel>, Subscription)>,
    /// Which view the bottom panel shows, when it is open.
    bottom: Option<crate::bottom_tabs::Tab>,
    problems: (Entity<crate::problems_panel::ProblemsPanel>, Subscription),
    scm: (Entity<crate::scm_panel::ScmPanel>, Subscription),
    terminal_height: Pixels,
    preview: Option<Entity<MarkdownPreview>>,
    /// Share of the editor area the preview takes, and whether its edge is
    /// being dragged.
    preview_share: f32,
    preview_resizing: bool,
    /// The open comparison, shown while its tab is active.
    diff: Option<(Entity<crate::diff_view::DiffView>, Subscription)>,
    /// The settings tab, after the files' tabs, while it is open.
    settings: Option<SettingsTab>,
    remote_status: Option<String>,
    focus_handle: FocusHandle,
    _search_events: Subscription,
    close_confirmed: bool,
}

impl Workspace {
    /// Creates the workspace, opening `path` when given: a directory opens
    /// as the project folder, anything else as a file.
    ///
    /// A file path that does not exist yet opens as an empty file saved
    /// there.
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.save_all_on_blur(window, cx);
            }
        })
        .detach();
        let workspace = cx.entity().downgrade();
        crate::extensions::set_target(window.window_handle(), workspace.clone(), cx);
        window.on_window_should_close(cx, move |window, cx| {
            workspace
                .update(cx, |this, cx| this.should_close(window, cx))
                .unwrap_or(true)
        });

        let search_panel = cx.new(|cx| SearchPanel::new(window, cx));
        let search_events = cx.subscribe_in(
            &search_panel,
            window,
            |this, _, event: &SearchPanelEvent, window, cx| match event {
                SearchPanelEvent::Open { path, line, range } => {
                    this.open_at(path, *line, range.clone(), window, cx);
                }
                SearchPanelEvent::Replace(request) => {
                    this.replace_in_files(request.clone(), window, cx);
                }
            },
        );

        let problems = Self::new_problems_panel(window, cx);
        let scm_panel = cx.new(|cx| crate::scm_panel::ScmPanel::new(window, cx));
        let scm_events =
            cx.subscribe_in(
                &scm_panel,
                window,
                |this, _, event, window, cx| match event {
                    crate::scm_panel::ScmEvent::OpenFile(path) => {
                        this.open_path(path.clone(), window, cx);
                    }
                    crate::scm_panel::ScmEvent::OpenChanges { path, staged } => {
                        this.open_scm_diff(path, *staged, window, cx);
                    }
                    crate::scm_panel::ScmEvent::Changed => this.refresh_git(cx),
                },
            );
        let scm = (scm_panel, scm_events);
        let mut this = Self {
            items: Vec::new(),
            active: 0,
            project: None,
            tab_strip: tab_bar::TabStrip::default(),
            lsp: Lsp::default(),
            outlines: Outlines::default(),
            git: Git::default(),
            sidebar: Sidebar::default(),
            search_panel,
            finder: None,
            quick_input: None,
            recent_commands: Vec::new(),
            auto_saves: std::collections::HashMap::new(),
            inlay_tasks: std::collections::HashMap::new(),
            fold_tasks: std::collections::HashMap::new(),
            restoring: false,
            remembered: Remembered::default(),
            extension_status: std::collections::BTreeMap::new(),
            terminal: None,
            bottom: None,
            problems,
            scm,
            terminal_height: px(260.0),
            preview: None,
            preview_share: 0.5,
            preview_resizing: false,
            diff: None,
            settings: None,
            remote_status: None,
            _search_events: search_events,
            focus_handle: cx.focus_handle(),
            close_confirmed: false,
        };
        Self::report_key_problems(window, cx);
        this.start_autofetch(cx);
        match path {
            Some(path) if path.is_dir() => {
                this.set_project(path, window, cx);
                this.focus_active(window, cx);
            }
            Some(path) => this.open_path(path, window, cx),
            None => {
                let started = std::time::Instant::now();
                this.restore_session(window, cx);
                tracing::debug!(
                    took_ms = started.elapsed().as_secs_f64() * 1000.0,
                    "session restored"
                );
                this.focus_active(window, cx);
            }
        }
        this.sync_window_title(window, cx);
        this
    }

    // --- Items -----------------------------------------------------------

    /// The editor showing, none while the settings tab does.
    fn active_editor(&self) -> Option<&Entity<EditorView>> {
        if self.settings_active() {
            return None;
        }
        self.items.get(self.active).map(|item| &item.editor)
    }

    fn index_of(&self, editor: &Entity<EditorView>) -> Option<usize> {
        self.items.iter().position(|item| &item.editor == editor)
    }

    fn add_item(
        &mut self,
        editor: Editor,
        path: Option<PathBuf>,
        replace_pristine: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_settings();
        let view = cx.new(|cx| {
            let mut view = EditorView::new(editor, window, cx);
            view.set_path(path, cx);
            view
        });
        let events = cx.subscribe_in(&view, window, |this, editor, event, window, cx| match event
            .clone()
        {
            EditorEvent::Changed => {
                this.sync_settings_guard(cx);
                this.schedule_auto_save(editor, window, cx);
                this.lsp_changed(editor, cx);
                this.schedule_outline(editor, window, cx);
                this.schedule_inlay_hints(editor, inlays::SETTLE_DELAY, window, cx);
                this.schedule_fold_ranges(editor, inlays::SETTLE_DELAY, window, cx);
                this.schedule_diff(editor, cx);
                this.sync_window_title(window, cx);
                cx.notify();
            }
            EditorEvent::Saved => this.editor_saved(editor, window, cx),
            EditorEvent::SelectionsChanged | EditorEvent::FoldsChanged => {
                this.remember_soon(cx);
                cx.notify();
            }
            EditorEvent::Scrolled => {
                this.remember_soon(cx);
                this.inlay_viewport_moved(editor, window, cx);
            }
            EditorEvent::CompletionRequested { offset, trigger } => {
                this.lsp_complete(editor, offset, trigger, window, cx);
            }
            EditorEvent::HoverRequested { offset } => {
                this.lsp_hover(editor, offset, window, cx);
            }
            EditorEvent::LinkClicked { target } => {
                this.open_editor_link(editor, &target, window, cx);
            }
            EditorEvent::DefinitionRequested { offset } => {
                this.lsp_definition(editor, offset, window, cx);
            }
            EditorEvent::RenameRequested { offset } => {
                this.lsp_rename(editor, offset, window, cx);
            }
            EditorEvent::ReferencesRequested { offset } => {
                this.lsp_references(editor, offset, window, cx);
            }
            EditorEvent::FormatRequested => this.lsp_format(editor, window, cx, None),
            EditorEvent::CodeActionsRequested { start, end } => {
                this.lsp_code_actions(editor, start..end, window, cx);
            }
            EditorEvent::SignatureHelpRequested { offset } => {
                this.lsp_signature_help(editor, offset, window, cx);
            }
        });
        self.lsp_open(&view, window, cx);
        self.schedule_outline(&view, window, cx);
        self.load_git_base(&view, cx);
        Self::apply_editor_settings(&view, window, cx);
        self.restore_file_state(&view, cx);
        Self::emit_extension_event(&view, false, cx);
        let item = Item {
            editor: view,
            _events: events,
        };

        // A fresh untitled tab nobody typed in is replaced rather than kept.
        if replace_pristine
            && self
                .active_editor()
                .is_some_and(|editor| is_pristine(editor, cx))
        {
            let replaced = self.items[self.active].editor.clone();
            self.lsp_close(&replaced);
            self.items[self.active] = item;
        } else {
            let index = if self.items.is_empty() {
                0
            } else {
                self.active + 1
            };
            self.items.insert(index, item);
            self.active = index;
        }
        self.sync_preview(window, cx);
        self.reopen_preview(window, cx);
        self.focus_active(window, cx);
        self.sync_window_title(window, cx);
        self.save_session(cx);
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
            if Self::settings_saved(&path, window, cx) {
                self.sync_outlines(window, cx);
                self.settings_file_saved(window, cx);
                self.apply_terminal_settings(cx);
            }
            Self::keybindings_saved(&path, window, cx);
            self.apply_view_settings(window, cx);
            self.apply_saved_inlay_setting(&path, window, cx);
        }
        Self::emit_extension_event(editor, true, cx);
        self.lsp_saved(editor, window, cx);
        self.refresh_git(cx);
        self.sync_window_title(window, cx);
        cx.notify();
    }

    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .items
            .iter()
            .position(|item| item.editor.read(cx).path() == Some(path.as_path()))
        {
            self.activate(index, window, cx);
            return;
        }
        if let Some(fs) = self.remote_fs(&path) {
            Self::open_remote(&fs, path, window, cx);
            return;
        }
        // A remote path must never reach the local file system: on Windows
        // it would make the system look for a network server.
        if vireo_remote::is_remote_path(&path) {
            report(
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
        match load(&path) {
            Ok(editor) => self.add_item(editor, Some(path), true, window, cx),
            Err(message) => report(window, cx, "The file could not be opened.", &message),
        }
    }

    /// Reads a large file in the background and opens it once it is
    /// loaded, so the window keeps responding meanwhile.
    fn open_large(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let reading = cx.background_executor().spawn({
            let path = path.clone();
            async move { load(&path) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let loaded = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Opened twice while the first read was in flight.
                if let Some(index) = this
                    .items
                    .iter()
                    .position(|item| item.editor.read(cx).path() == Some(path.as_path()))
                {
                    this.activate(index, window, cx);
                    return;
                }
                match loaded {
                    Ok(editor) => this.add_item(editor, Some(path), true, window, cx),
                    Err(message) => report(window, cx, "The file could not be opened.", &message),
                }
            });
        })
        .detach();
    }

    /// Reads a file over the network and opens it once it arrives.
    fn open_remote(fs: &Arc<dyn Fs>, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let read = fs.read(&path);
        cx.spawn_in(window, async move |this, cx| {
            let bytes = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Opened twice while the first read was in flight.
                if let Some(index) = this
                    .items
                    .iter()
                    .position(|item| item.editor.read(cx).path() == Some(path.as_path()))
                {
                    this.activate(index, window, cx);
                    return;
                }
                let editor = match bytes {
                    Ok(bytes) => Editor::from_bytes(&bytes, &path).map_err(|err| err.to_string()),
                    // A new file in a remote folder starts empty, like locally.
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        Ok(Editor::new(Buffer::default()))
                    }
                    Err(err) => Err(err.to_string()),
                };
                match editor {
                    Ok(editor) => this.add_item(editor, Some(path), true, window, cx),
                    Err(message) => {
                        report(window, cx, "The file could not be opened.", &message);
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.items.len() {
            return;
        }
        self.leave_settings();
        self.active = index;
        self.sync_preview(window, cx);
        self.focus_active(window, cx);
        self.sync_window_title(window, cx);
        cx.notify();
    }

    fn remove_item(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.index_of(editor) else {
            return;
        };
        // Taken before the preview goes, which the state says was open.
        self.remember_file(editor, cx);
        self.remember_soon(cx);
        self.lsp_close(editor);
        self.outlines.forget(editor.entity_id());
        self.forget_git(editor);
        self.auto_saves.remove(&editor.entity_id());
        self.items.remove(index);
        if self
            .preview
            .as_ref()
            .is_some_and(|preview| preview.read(cx).source() == editor)
        {
            self.preview = None;
        }
        self.sync_diff(cx);
        self.sync_settings_guard(cx);
        self.save_session(cx);
        if index < self.active || self.active >= self.items.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.focus_active(window, cx);
        self.sync_window_title(window, cx);
        cx.notify();
    }

    pub(crate) fn close_item(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = editor.clone();
        self.confirm_discard(
            editor,
            window,
            cx,
            Box::new(move |this, window, cx| this.remove_item(&target, window, cx)),
        );
    }

    fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(settings) = self.active_settings() {
            let handle = settings.focus_handle(cx);
            window.focus(&handle, cx);
            return;
        }
        if let Some(diff) = self.active_diff(cx) {
            let handle = diff.focus_handle(cx);
            window.focus(&handle, cx);
            return;
        }
        match self.active_editor() {
            Some(editor) => {
                let handle = editor.focus_handle(cx);
                window.focus(&handle, cx);
            }
            None => window.focus(&self.focus_handle, cx),
        }
    }

    pub(crate) fn tabs(&self) -> impl Iterator<Item = &Entity<EditorView>> {
        self.items.iter().map(|item| &item.editor)
    }

    /// Whether the Markdown preview is showing.
    pub(crate) fn preview_open(&self) -> bool {
        self.preview.is_some()
    }

    /// `path` relative to the open folder, with `/` separators.
    pub(crate) fn relative_to_project(&self, path: &Path) -> Option<String> {
        let relative = path.strip_prefix(&self.project.as_ref()?.root).ok()?;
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

    pub(crate) fn active_index(&self) -> usize {
        self.active
    }

    /// Brings the window title, the edited marker and the file tree
    /// highlight in line with the active tab.
    fn sync_window_title(&self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self
            .active_editor()
            .and_then(|editor| editor.read(cx).path().map(Path::to_path_buf));
        let mut parts = Vec::new();
        if let Some(editor) = self.active_editor() {
            parts.push(file_name(editor.read(cx).path()).to_string());
        } else if self.settings_active() {
            parts.push("Settings".to_owned());
        }
        if let Some(name) = self.folder_name() {
            parts.push(name);
        }
        parts.push("Vireo".to_owned());
        window.set_window_title(&parts.join(" - "));
        window.set_window_edited(self.items.iter().any(|item| is_dirty(&item.editor, cx)));
        if let Some(project) = &self.project {
            project
                .panel
                .update(cx, |panel, cx| panel.set_active_file(path.as_deref(), cx));
        }
    }

    fn folder_name(&self) -> Option<String> {
        let project = self.project.as_ref()?;
        let root = &project.root;
        let name = root.file_name().map_or_else(
            || root.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        Some(match &project.source {
            ProjectSource::Remote { label, .. } => format!("{name} [{label}]"),
            ProjectSource::Local => name,
        })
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
            let left = if self.sidebar.visible {
                self.sidebar.width
            } else {
                px(0.0)
            };
            let right = window.viewport_size().width;
            let area = (right - left).as_f32().max(1.0);
            self.preview_share = ((right - event.position.x).as_f32() / area)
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
        self.sync_diff(cx);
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

    fn go_to_file(&mut self, _: &GoToFile, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.project else {
            self.open(&Open, window, cx);
            return;
        };
        let paths: Arc<[Arc<str>]> = project
            .index
            .as_ref()
            .map_or_else(|| Arc::from([]), |index| index.paths().into());
        let root = project.root.clone();
        let finder = cx.new(|cx| FileFinder::new(root, paths, window, cx));
        let events = cx.subscribe_in(&finder, window, |this, _, event, window, cx| {
            this.finder = None;
            match event {
                FileFinderEvent::Confirmed(path) => this.open_path(path.clone(), window, cx),
                FileFinderEvent::Dismissed => this.focus_active(window, cx),
            }
            cx.notify();
        });
        let handle = finder.focus_handle(cx);
        window.focus(&handle, cx);
        self.finder = Some((finder, events));
        cx.notify();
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
        if let Some(editor) = self.active_editor().cloned() {
            Self::save_as_then(&editor, window, cx, Box::new(|_, _, _| {}));
        }
    }

    fn close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_active() {
            self.close_settings(window, cx);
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

    /// Moves to the next or previous tab, wrapping around; the settings tab
    /// comes last.
    fn step_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let len = self.items.len() + usize::from(self.settings.is_some());
        if len == 0 {
            return;
        }
        let current = if self.settings_active() {
            self.items.len()
        } else {
            self.active
        };
        let next = if forward {
            (current + 1) % len
        } else {
            (current + len - 1) % len
        };
        if next == self.items.len() {
            self.show_settings(window, cx);
        } else {
            self.activate(next, window, cx);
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
        // Formatting first, when asked for and a server can, then the save.
        if crate::settings::settings(cx).files.format_on_save && editor.read(cx).path().is_some() {
            let target = editor.clone();
            self.lsp_format(
                editor,
                window,
                cx,
                Some(Box::new(move |this, window, cx| {
                    this.save_now(&target, window, cx, then);
                })),
            );
            return;
        }
        self.save_now(editor, window, cx, then);
    }

    /// Writes the file now, after the save-time tidying.
    fn save_now(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let files = crate::settings::settings(cx).files;
        editor.update(cx, |view, cx| {
            view.prepare_for_save(
                files.trim_trailing_whitespace,
                files.insert_final_newline,
                window,
                cx,
            );
        });
        let remote = editor
            .read(cx)
            .path()
            .and_then(|path| Some((self.remote_fs(path)?, path.to_path_buf())));
        if let Some((fs, path)) = remote {
            // Marked saved as the write starts, so edits made while it is in
            // flight read as unsaved; a failed write takes the mark back.
            let bytes = editor.read(cx).editor().encode();
            editor.update(cx, EditorView::mark_saved);
            let write = fs.write(&path, bytes);
            let editor = editor.clone();
            cx.spawn_in(window, async move |this, cx| {
                let result = write.await;
                let _ = this.update_in(cx, |this, window, cx| match result {
                    Ok(()) => then(this, window, cx),
                    Err(err) => {
                        editor.update(cx, EditorView::mark_unsaved);
                        report(window, cx, "The file could not be saved.", &err.to_string());
                    }
                });
            })
            .detach();
            return;
        }
        match editor.update(cx, EditorView::save) {
            None => Self::save_as_then(editor, window, cx, then),
            Some(Ok(())) => then(self, window, cx),
            Some(Err(err)) => report(window, cx, "The file could not be saved.", &err.to_string()),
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

    // Asks to save unsaved changes in `editor` before `then` discards it.
    fn confirm_discard(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        if !is_dirty(editor, cx) {
            then(self, window, cx);
            return;
        }
        if let Some(index) = self.index_of(editor) {
            self.activate(index, window, cx);
        }
        let message = format!(
            "Do you want to save the changes you made to {}?",
            file_name(editor.read(cx).path())
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            Some("Your changes will be lost if you don't save them."),
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| match answer {
                0 => this.save_then(&editor, window, cx, then),
                1 => then(this, window, cx),
                _ => {}
            });
        })
        .detach();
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
        if let Some(index) = self.index_of(&editor) {
            self.activate(index, window, cx);
        }
        self.save_then(
            &editor,
            window,
            cx,
            Box::new(move |this, window, cx| this.save_all_then(editors, window, cx, then)),
        );
    }

    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.flush_settings(cx);
        self.remember_before_close(cx);
        if self.close_confirmed {
            return true;
        }
        let dirty: Vec<_> = self
            .items
            .iter()
            .map(|item| item.editor.clone())
            .filter(|editor| is_dirty(editor, cx))
            .collect();
        let close: Then = Box::new(|this, window, _| {
            this.close_confirmed = true;
            window.remove_window();
        });
        match dirty.as_slice() {
            [] => return true,
            [editor] => {
                let editor = editor.clone();
                self.confirm_discard(&editor, window, cx, close);
            }
            _ => {
                let names = dirty
                    .iter()
                    .map(|editor| file_name(editor.read(cx).path()).to_string())
                    .collect::<Vec<_>>()
                    .join("\n");
                let answer = window.prompt(
                    PromptLevel::Warning,
                    &format!(
                        "Do you want to save the changes to the following {} files?",
                        dirty.len()
                    ),
                    Some(&format!(
                        "{names}\n\nYour changes will be lost if you don't save them."
                    )),
                    &["Save All", "Don't Save", "Cancel"],
                    cx,
                );
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(answer) = answer.await else {
                        return;
                    };
                    let _ = this.update_in(cx, |this, window, cx| match answer {
                        0 => this.save_all_then(dirty, window, cx, close),
                        1 => close(this, window, cx),
                        _ => {}
                    });
                })
                .detach();
            }
        }
        false
    }

    // --- Rendering -------------------------------------------------------

    fn render_title(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let folder = self.folder_name();
        // The path inside the folder tells apart files of the same name.
        let file = self.active_editor().map_or_else(
            || {
                self.settings_active()
                    .then(|| SharedString::from("Settings"))
            },
            |editor| {
                let path = editor.read(cx).path();
                Some(
                    path.and_then(|path| self.relative_to_project(path))
                        .map_or_else(|| file_name(path), SharedString::from),
                )
            },
        );
        TitleBar::new().child(
            h_flex()
                .gap_1p5()
                .text_size(px(12.0))
                .when_some(folder, |el, folder| {
                    el.child(div().text_color(theme.foreground).child(folder))
                })
                .when_some(file, |el, file| {
                    el.child(div().text_color(theme.muted_foreground).child(file))
                }),
        )
    }

    /// Actions offered on the welcome page, as label and action.
    fn start_actions(&self) -> Vec<(&'static str, Box<dyn Action>)> {
        let mut start: Vec<(&'static str, Box<dyn Action>)> = vec![
            ("New File", Box::new(NewFile)),
            ("Open File…", Box::new(Open)),
            ("Open Folder…", Box::new(OpenFolder)),
            ("Connect to Host…", Box::new(ConnectToHost)),
        ];
        if self.project.is_some() {
            start.extend([
                ("Go to File…", Box::new(GoToFile) as Box<dyn Action>),
                ("Search in Folder", Box::new(ShowSearch)),
            ]);
        }
        start.push(("Show All Commands", Box::new(CommandPalette)));
        start
    }

    /// The welcome page shown with no file open: common actions and the
    /// folders opened recently.
    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let start: Vec<_> = self
            .start_actions()
            .into_iter()
            .map(|(label, action)| (label, shortcut(&*action, cx).unwrap_or_default(), action))
            .collect();

        let heading = |text: &'static str| {
            div()
                .pb_1()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(text)
        };
        // The rows sit flush with the heading text, their tint reaching past it.
        let link = |id: SharedString, label: SharedString| {
            LinkRow::new(id, label).mx(px(-FieldSize::Medium.inset()))
        };

        let start_rows = start
            .into_iter()
            .enumerate()
            .map(|(index, (label, keys, action))| {
                link(format!("start-{index}").into(), label.into())
                    .keys(keys)
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(action.boxed_clone(), cx);
                    })
            });
        let recent_rows: Vec<_> = commands::recent_folders()
            .into_iter()
            .take(6)
            .enumerate()
            .map(|(index, folder)| {
                let name = folder.file_name().map_or_else(
                    || folder.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                );
                let parent = folder
                    .parent()
                    .map(|parent| parent.display().to_string())
                    .unwrap_or_default();
                link(format!("recent-{index}").into(), name.into())
                    .detail(parent)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_project(folder.clone(), window, cx);
                    }))
            })
            .collect();

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(vireo_ui::color(cx.vireo_theme().colors.editor_background))
            .child(
                v_flex()
                    .w(px(420.0))
                    .gap_6()
                    .text_size(px(13.0))
                    .child(
                        div()
                            .text_size(px(24.0))
                            .font_weight(FontWeight::LIGHT)
                            .text_color(theme.muted_foreground)
                            .child("Vireo"),
                    )
                    .child(v_flex().child(heading("START")).children(start_rows))
                    .when(!recent_rows.is_empty(), |el| {
                        el.child(v_flex().child(heading("RECENT")).children(recent_rows))
                    }),
            )
    }
}

impl Workspace {
    /// The editor area (tabs, editor, preview) and the status bar for the
    /// active tab, or the empty state without one.
    fn render_main(&mut self, width: Pixels, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        if let Some(settings) = self.active_settings().cloned() {
            let tabs = tab_bar::render(self, cx);
            let main = v_flex()
                .size_full()
                .child(tabs)
                .child(div().flex_1().min_h_0().child(settings))
                .into_any_element();
            return (main, self.empty_status(cx));
        }
        match self.active_editor().cloned() {
            Some(editor) => {
                let tabs = tab_bar::render(self, cx);
                let view = editor.read(cx);
                let language = view.language().map(|language| language.name());
                let mut summary = self.lsp_summary();
                summary.extra = self.extension_status.values().cloned().collect();
                summary.branch = self.branch_summary();
                if let Some(activity) = self.remote_activity() {
                    summary.activity = Some(activity.to_string());
                }
                let status =
                    status_bar::render(view.editor(), language, &summary, cx).into_any_element();
                let border = cx.theme().border;
                let diff = self.active_diff(cx).cloned();
                // The breadcrumbs sit above the editor, beside the preview.
                let editor_width = (width.as_f32()
                    - if self.sidebar.visible {
                        self.sidebar.width.as_f32()
                    } else {
                        0.0
                    })
                    * if self.preview.is_some() {
                        1.0 - self.preview_share
                    } else {
                        1.0
                    };
                let crumbs = diff
                    .is_none()
                    .then(|| breadcrumbs::render(self, editor_width, cx))
                    .flatten();
                let ring = cx.theme().ring;
                let resizing = self.preview_resizing;
                let share = self.preview_share;
                let preview = self.preview.clone().map(|preview| {
                    div()
                        .relative()
                        .flex_none()
                        .w(relative(share))
                        .min_w_0()
                        .h_full()
                        .border_l_1()
                        .border_color(border)
                        .child(preview)
                        // A grab area wider than the border, centered on it.
                        .child(
                            div()
                                .id("preview-resize")
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(-3.0))
                                .w(px(6.0))
                                .cursor(CursorStyle::ResizeLeftRight)
                                .when(resizing, |el| {
                                    el.child(div().mx_auto().w(px(2.0)).h_full().bg(ring))
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.preview_resizing = true;
                                        cx.stop_propagation();
                                    }),
                                ),
                        )
                });
                let main = v_flex()
                    .size_full()
                    .child(tabs)
                    .child(h_flex().flex_1().min_h_0().items_stretch().map(|el| {
                        match diff {
                            Some(diff) => el.child(div().flex_1().min_w_0().h_full().child(diff)),
                            None => el
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .children(crumbs)
                                        .child(div().flex_1().min_h_0().child(editor)),
                                )
                                .children(preview),
                        }
                    }))
                    .into_any_element();
                (main, status)
            }
            None => (
                self.render_empty(cx).into_any_element(),
                self.empty_status(cx),
            ),
        }
    }

    /// The status bar shown with no file in view.
    fn empty_status(&self, cx: &Context<Self>) -> AnyElement {
        status_bar::render_empty(
            &LspSummary {
                activity: self.remote_activity().map(|activity| activity.to_string()),
                branch: self.branch_summary(),
                ..self.lsp_summary()
            },
            cx,
        )
        .into_any_element()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.watch_layout(cx);
        let title = self.render_title(cx);
        let sidebar = self.sidebar.visible.then(|| self.render_sidebar(cx));

        let (main, status) = self.render_main(window.viewport_size().width, cx);

        let root = Self::git_actions(v_flex(), cx);
        let theme = cx.theme();
        root.key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::new_file))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::open_folder))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::save_as))
            .on_action(cx.listener(Self::close_tab))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(Self::previous_tab))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::toggle_word_wrap))
            .on_action(cx.listener(Self::toggle_breadcrumbs))
            .on_action(cx.listener(Self::toggle_inlay_hints))
            .on_action(cx.listener(Self::restart_language_servers))
            .on_action(cx.listener(Self::show_explorer))
            .on_action(cx.listener(Self::show_search))
            .on_action(cx.listener(Self::show_replace))
            .on_action(cx.listener(Self::show_source_control))
            .on_action(cx.listener(Self::go_to_file))
            .on_action(cx.listener(Self::connect_to_host))
            .on_action(cx.listener(Self::toggle_preview))
            .on_action(cx.listener(Self::open_changes))
            .on_action(cx.listener(Self::new_terminal))
            .on_action(cx.listener(Self::command_palette))
            .on_action(cx.listener(Self::go_to_line))
            .on_action(cx.listener(Self::go_to_symbol_in_file))
            .on_action(cx.listener(Self::go_to_symbol_in_workspace))
            .on_action(cx.listener(Self::select_language))
            .on_action(cx.listener(Self::select_indentation))
            .on_action(cx.listener(Self::select_line_ending))
            .on_action(cx.listener(Self::close_other_tabs))
            .on_action(cx.listener(Self::close_tabs_to_right))
            .on_action(cx.listener(Self::close_all_tabs))
            .on_action(cx.listener(Self::toggle_terminal))
            .on_action(cx.listener(Self::toggle_problems))
            .on_action(cx.listener(Self::close_bottom_panel))
            .on_action(cx.listener(Self::select_theme))
            .on_action(cx.listener(Self::open_extensions_folder))
            .on_action(cx.listener(Self::reload_extensions))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::open_settings_json))
            .on_action(cx.listener(Self::open_keybindings_file))
            .on_action(cx.listener(Self::show_keybindings))
            .on_mouse_move(cx.listener(Self::resize_sidebar))
            .on_mouse_move(cx.listener(Self::resize_preview))
            .relative()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(title)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .children(sidebar)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(div().flex_1().min_h_0().child(main))
                            .when_some(self.bottom_view(), |el, view| {
                                el.child(div().flex_none().h(self.terminal_height).child(view))
                            }),
                    ),
            )
            .child(status)
            .when_some(self.quick_input.as_ref(), |el, (input, _)| {
                el.child(
                    div()
                        .absolute()
                        .top(px(TITLE_BAR_HEIGHT + 8.0))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(input.clone()),
                )
            })
            .when_some(self.finder.as_ref(), |el, (finder, _)| {
                el.child(
                    div()
                        .absolute()
                        .top(px(TITLE_BAR_HEIGHT + 8.0))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(finder.clone()),
                )
            })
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

fn load(path: &Path) -> Result<Editor, String> {
    if !path.exists() {
        return Ok(Editor::new(Buffer::default()));
    }
    Editor::open(path).map_err(|err| err.to_string())
}

fn report(window: &mut Window, cx: &mut Context<Workspace>, message: &str, detail: &str) {
    let answer = window.prompt(PromptLevel::Critical, message, Some(detail), &["OK"], cx);
    cx.background_executor()
        .spawn(async move {
            let _ = answer.await;
        })
        .detach();
}
