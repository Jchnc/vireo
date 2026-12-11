//! The integrated terminal: a shell drawn in a panel below the editor.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use futures::StreamExt as _;
use futures::channel::mpsc;
use vireo_remote::RemoteFs;
use vireo_terminal::{
    Key, Modifiers, OutputReader, SelectionKind, Snapshot, TermColor, Terminal, TerminalError,
    TerminalEvent, TerminalOptions, ViewportPoint,
};
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, Font,
    FontStyle, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyBinding, KeyDownEvent,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, NoAction,
    ParentElement as _, Pixels, Render, ScrollDelta, ScrollEvent, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, StrikethroughStyle, Styled, StyledText, Task, TextRun,
    UnderlineStyle, Window, canvas, div, font, px, rgb,
};
use vireo_ui::list::{TabItem, TabShape};
use vireo_ui::menu::{ContextMenuExt as _, MenuHandle};
use vireo_ui::{ActiveVireoTheme as _, color};

use crate::bottom_tabs;
use crate::settings::{TerminalClipboardWrite, TerminalSettings};

mod blocks;
mod chips;
mod clipboard;
mod drag;
mod find;
mod header;
mod links;
mod logs;
mod menu;
mod metrics;
mod overlays;
mod programs;
mod remote;
mod tasks;

use find::FindBar;
use header::Level;
use links::HoverLink;
pub(crate) use logs::printable;
use metrics::{Metrics, cell_pixels};
use vireo_ui::zoom::{crisp, zoomed};

const KEY_CONTEXT: &str = "Terminal";

/// The space round the grid, above and below it, and at its sides until the shell has shown
/// that it has the integration that makes blocks of it.
const PADDING: f32 = 8.0;

/// The space at the sides of the grid and of the blocks of a shell with the integration, which
/// stays the same when a program takes the whole screen, so that the shell keeps its size.
const INSET: f32 = 16.0;

/// Workspace shortcuts on Ctrl that shells use for line editing; inside
/// the terminal they reach the shell instead.
const SHELL_KEYS: [&str; 9] = [
    "ctrl-b", "ctrl-g", "ctrl-k", "ctrl-n", "ctrl-o", "ctrl-p", "ctrl-s", "ctrl-w", "ctrl-f4",
];

pub(crate) fn init(cx: &mut App) {
    if cfg!(not(target_os = "macos")) {
        cx.bind_keys(
            SHELL_KEYS
                .into_iter()
                .map(|keys| KeyBinding::new(keys, NoAction, Some(KEY_CONTEXT))),
        );
    }
    find::init(cx);
}

/// The most rows of output read for the addresses of servers at a time; a program that prints
/// more than this at once has none that matters in the rest.
const SERVER_SCAN_ROWS: usize = 400;

/// What the panel asks of the workspace.
pub(crate) enum TerminalPanelEvent {
    /// The kill button was used: the shell should end.
    Close,
    /// A file named in the output was opened: `line` and `column` are
    /// one-based.
    OpenFile {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
    },
    /// The task `key` printed `lines`. `restarted` when the reader lost its
    /// place and lines seen before come again.
    TaskOutput {
        key: String,
        lines: Vec<String>,
        restarted: bool,
    },
    /// The task `key` ended, with its exit code when known; it printed no
    /// more than was reported.
    TaskExited { key: String, code: Option<i32> },
    /// A server of this computer announced itself in the output of a terminal.
    ServerStarted(vireo_webview::dev_server::DevServer),
    /// The tab of the task `key` was closed, which ended it.
    TaskClosed { key: String },
    /// The task `key` was asked to run again from its terminal.
    TaskRerun { key: String },
    /// A program asked to put the text on the clipboard, which the settings say to offer first.
    ClipboardOffer(String),
}

/// Where a shell on a host was started.
struct Started {
    host: RemoteFs,
    /// The folder it started in.
    folder: PathBuf,
}

/// One shell of the panel.
struct Session {
    id: u64,
    terminal: Option<Terminal>,
    title: Option<String>,
    /// Set once the shell ended, with its exit code when known.
    exited: bool,
    exit_code: Option<i32>,
    /// Why the shell could not be started, when it could not.
    failure: Option<String>,
    /// Grid size the shell was last told.
    size: (u16, u16),
    /// Where the shell runs, when that is on a host.
    started: Option<Started>,
    /// The task the session runs, if it is not a shell.
    task: Option<tasks::TaskSession>,
    /// What the session shows, when it is the text of a program that runs elsewhere and not a
    /// shell: the key of the log.
    log: Option<String>,
    /// What the session is called when it runs a program of a debugger, whatever the program
    /// titles its window.
    label: Option<SharedString>,
    /// How far the output was read for the addresses of servers.
    servers: OutputReader,
    /// How the commands of the shell are shown as blocks.
    blocks: blocks::State,
    _events: Task<()>,
}

impl Session {
    fn title(&self) -> SharedString {
        if let Some(run) = &self.task {
            return run.task.label().into();
        }
        if let Some(label) = &self.label {
            return label.clone();
        }
        match (&self.title, self.exited, self.exit_code) {
            (_, true, Some(code)) => format!("Exited ({code})").into(),
            (_, true, None) => "Exited".into(),
            (Some(title), false, _) => short_title(title).into(),
            (None, false, _) => "Terminal".into(),
        }
    }
}

pub(crate) struct TerminalPanel {
    sessions: Vec<Session>,
    active: usize,
    next_id: u64,
    options: TerminalOptions,
    /// The hosts whose folders sessions run on, those of the folders on one.
    hosts: Vec<RemoteFs>,
    /// The settings of the window the panel is in.
    settings: TerminalSettings,
    focus_handle: FocusHandle,
    /// What the buttons of a block open its menu with: the one of the body of the panel.
    block_menu: MenuHandle,
    /// Where the cell grid was drawn last frame, for mouse input and sizing.
    grid_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    metrics: Metrics,
    size: (u16, u16),
    selecting: bool,
    /// Where the pointer was last seen while text is being selected, wherever that is.
    drag_position: Option<vireo_ui::gpui::Point<Pixels>>,
    /// What is left of the scrolling of a selection that is held beyond the edge, less than a line.
    drag_carry: f32,
    /// Scrolls the view while a selection is held beyond its edge, also when the pointer rests.
    drag_ticks: Task<()>,
    problem_count: usize,
    /// Whether the panel fills the window's body, for the header's button.
    maximized: bool,
    /// Where the pointer was last seen over the panel.
    pointer: Option<vireo_ui::gpui::Point<Pixels>>,
    /// The link under the pointer while the open key is held.
    hover: Option<HoverLink>,
    /// The find bar, while it is open.
    find: Option<FindBar>,
    /// Whether the panel is the one that putting the window's layout back made, with its one shell
    /// not typed into since: where that shell runs is no choice of the person's yet, so it follows
    /// the folder the window opens, which may be on a host.
    fresh: bool,
    /// Scrolls the shells' chips in the header when there are more than fit.
    chips: ScrollHandle,
    /// The active shell and its label when the chips were last scrolled to show it, so that
    /// scrolling them by hand is left alone; a shell is named by its program some moments after it
    /// starts, which widens its chip.
    revealed: RefCell<Option<(usize, SharedString)>>,
    /// How wide the panel was drawn last frame, at a zoom of one, which decides how much of the
    /// header's shells and buttons it has room for.
    width: Rc<Cell<f32>>,
}

impl EventEmitter<TerminalPanelEvent> for TerminalPanel {}

impl Focusable for TerminalPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TerminalPanel {
    pub(crate) fn new(
        working_dir: Option<PathBuf>,
        hosts: Vec<RemoteFs>,
        settings: TerminalSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (family, font_size) = Metrics::wanted(settings.font_size, window, cx);
        let mut this = Self {
            sessions: Vec::new(),
            active: 0,
            next_id: 0,
            options: TerminalOptions {
                working_dir,
                ..TerminalOptions::default()
            },
            hosts,
            settings,
            fresh: false,
            focus_handle: cx.focus_handle(),
            block_menu: MenuHandle::default(),
            grid_bounds: Rc::new(Cell::new(None)),
            metrics: Metrics::measure(family, font_size, window),
            size: (0, 0),
            selecting: false,
            drag_position: None,
            drag_carry: 0.0,
            drag_ticks: Task::ready(()),
            problem_count: 0,
            maximized: false,
            pointer: None,
            hover: None,
            find: None,
            chips: ScrollHandle::new(),
            revealed: RefCell::new(None),
            width: Rc::new(Cell::new(f32::INFINITY)),
        };
        this.add_session(cx);
        this
    }

    fn session(&self) -> Option<&Session> {
        self.sessions.get(self.active)
    }

    fn active_terminal(&self) -> Option<&Terminal> {
        self.session().and_then(|session| session.terminal.as_ref())
    }

    fn exited(&self) -> bool {
        self.session().is_some_and(|session| session.exited)
    }

    /// What the footer of a finished shell says.
    fn exit_notice(&self) -> SharedString {
        if let Some(session) = self.session()
            && let Some(run) = &session.task
        {
            return tasks::exit_notice(run, session);
        }
        if let Some(session) = self.session()
            && let Some(label) = &session.label
        {
            return programs::exit_notice(label, session);
        }
        match self
            .session()
            .and_then(|session| session.failure.as_deref())
        {
            Some(failure) => {
                let mut chars = failure.chars();
                let sentence: String = chars
                    .next()
                    .map(|first| first.to_uppercase().chain(chars).collect())
                    .unwrap_or_default();
                format!(
                    "{sentence}. Check terminal.shell in the settings, or press Enter to try again."
                )
                .into()
            }
            None => "Press Enter to start a new shell.".into(),
        }
    }

    /// Notes that putting the window's layout back made this panel, with one shell nobody asked
    /// for: see [`TerminalPanel::follow_folder`].
    pub(crate) fn restored(&mut self) {
        self.fresh = true;
    }

    /// Moves the one shell of a panel that putting the layout back made, which nobody has typed
    /// into, to the folder `dir` when that is on a host: the layout is put back before a folder
    /// of a host is, which takes a connection, and the shell it started was for this computer.
    /// Shells the person started, or used, stay where they are.
    pub(crate) fn follow_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let plain = |session: &Session| {
            session.started.is_none()
                && session.task.is_none()
                && session.label.is_none()
                && session.log.is_none()
        };
        if !self.fresh || self.sessions.len() != 1 || !plain(&self.sessions[0]) {
            return;
        }
        let options = TerminalOptions {
            working_dir: Some(dir.clone()),
            ..self.session_options()
        };
        if self.host_for(&options).is_none() {
            return;
        }
        self.options.working_dir = Some(dir);
        let fresh = self.spawn_with(&options, cx);
        // The shell this computer started goes away with the session that held it.
        self.sessions[0] = fresh;
        self.active = 0;
        self.refresh_find(true, cx);
        cx.notify();
    }

    /// Starts another shell and shows it.
    pub(crate) fn add_session(&mut self, cx: &mut Context<Self>) {
        self.fresh = false;
        let session = self.spawn(cx);
        self.sessions.push(session);
        self.active = self.sessions.len() - 1;
        self.refresh_find(true, cx);
        cx.notify();
    }

    /// Starts another shell in `dir` and shows it. Shells started later
    /// still begin in the panel's own folder.
    pub(crate) fn add_session_in(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.fresh = false;
        let options = TerminalOptions {
            working_dir: Some(dir),
            ..self.session_options()
        };
        let session = self.spawn_with(&options, cx);
        self.sessions.push(session);
        self.active = self.sessions.len() - 1;
        self.refresh_find(true, cx);
        cx.notify();
    }

    fn select_session(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index < self.sessions.len() {
            self.active = index;
            self.selecting = false;
            self.refresh_find(true, cx);
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    /// Ends a shell; the last one closes the panel.
    fn close_session(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.sessions.len() {
            return;
        }
        let mut session = self.sessions.remove(index);
        if let Some(terminal) = session.terminal.as_mut() {
            terminal.kill();
        }
        Self::task_closed(&session, cx);
        if self.sessions.is_empty() {
            cx.emit(TerminalPanelEvent::Close);
            return;
        }
        if self.active >= index && self.active > 0 {
            self.active -= 1;
        }
        self.refresh_find(true, cx);
        cx.notify();
    }

    /// How a new shell is started: the panel's folder and the settings.
    fn session_options(&self) -> TerminalOptions {
        let config = self.settings.clone();
        let shell = config.shell.trim();
        TerminalOptions {
            shell: (!shell.is_empty()).then(|| PathBuf::from(shell)),
            args: config.shell_args,
            scrollback: config.scrollback,
            cursor: config.cursor_style.shape(),
            prompt: Some(config.prompt.style()),
            ..self.options.clone()
        }
    }

    /// Applies the settings running shells follow; the font is read as the
    /// panel is drawn.
    pub(crate) fn apply_settings(&mut self, settings: TerminalSettings, cx: &mut Context<Self>) {
        self.settings = settings;
        let shape = self.settings.cursor_style.shape();
        for session in &self.sessions {
            if let Some(terminal) = &session.terminal {
                terminal.set_cursor_shape(shape);
            }
        }
        cx.notify();
    }

    /// Starts a shell in the panel's folder.
    fn spawn(&mut self, cx: &mut Context<Self>) -> Session {
        let options = self.session_options();
        self.spawn_with(&options, cx)
    }

    /// Starts a shell as `options` say.
    fn spawn_with(&mut self, options: &TerminalOptions, cx: &mut Context<Self>) -> Session {
        self.spawn_session(options, None, None, cx)
    }

    /// The host the program `options` describe runs on, when its folder is on one.
    fn host_for(&self, options: &TerminalOptions) -> Option<RemoteFs> {
        let dir = options.working_dir.as_deref()?;
        self.hosts
            .iter()
            .find(|host| host.to_remote(dir).is_some())
            .cloned()
    }

    /// Makes the sessions to come run on the folders of `hosts`, and only on this machine
    /// everywhere else. Those running are left as they are.
    pub(crate) fn set_hosts(&mut self, hosts: Vec<RemoteFs>) {
        self.hosts = hosts;
    }

    /// The connection `session` to a host was replaced by a new one, after it was lost. The
    /// shells on it that ended with it are started again in their folders, each with a note
    /// that it is new, since what they ran is gone. Tasks are left for the person to run again.
    pub(crate) fn host_reconnected(
        &mut self,
        session: &vireo_remote::Session,
        cx: &mut Context<Self>,
    ) {
        let lost: Vec<usize> = self
            .sessions
            .iter()
            .enumerate()
            .filter(|(_, shell)| lost_shell(shell, session))
            .map(|(at, _)| at)
            .collect();
        for at in lost {
            let Some(started) = self.sessions[at].started.as_ref() else {
                continue;
            };
            let host = started.host.session().host().alias.clone();
            let options = TerminalOptions {
                working_dir: Some(started.folder.clone()),
                ..self.session_options()
            };
            let note = format!(
                "Connected to {host} again. This is a new shell: the one before ended with the connection."
            );
            let fresh = self.spawn_session(&options, None, Some(&note), cx);
            self.sessions[at] = fresh;
        }
        cx.notify();
    }

    /// Starts a shell as `options` say. A cargo task on a host passes the file its JSON messages
    /// are kept in as `json`.
    /// `intro` is a note shown above what a shell on a host prints.
    fn spawn_session(
        &mut self,
        options: &TerminalOptions,
        json: Option<PathBuf>,
        intro: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Session {
        let (sender, receiver) = mpsc::unbounded();
        let on_event = move |event| {
            let _ = sender.unbounded_send(event);
        };
        let host = self.host_for(options);
        let started = host.clone().zip(options.working_dir.clone());
        let spawned = match host {
            Some(host) => remote::start(&host, options, json, intro, on_event),
            None => Terminal::spawn(options, on_event),
        };
        self.seat_session(spawned, receiver, started, cx)
    }

    /// The session for `spawned`, the terminal that was started or why it was not, which the
    /// events in `receiver` are about. `started` is where it runs when that is on a host.
    fn seat_session(
        &mut self,
        spawned: Result<Terminal, TerminalError>,
        mut receiver: mpsc::UnboundedReceiver<TerminalEvent>,
        started: Option<(RemoteFs, PathBuf)>,
        cx: &mut Context<Self>,
    ) -> Session {
        let id = self.next_id;
        self.next_id += 1;
        let mut session = Session {
            id,
            terminal: None,
            title: None,
            exited: false,
            exit_code: None,
            failure: None,
            size: (0, 0),
            started: started.map(|(host, folder)| Started { host, folder }),
            task: None,
            log: None,
            label: None,
            servers: OutputReader::default(),
            blocks: blocks::State::default(),
            _events: Task::ready(()),
        };
        match spawned {
            Ok(terminal) => {
                let colors = &cx.vireo_theme().colors;
                let rgb_of = |c: vireo_theme::Color| [c.r, c.g, c.b];
                terminal.set_default_colors(
                    rgb_of(colors.editor_foreground),
                    rgb_of(colors.editor_background),
                );
                if self.size != (0, 0) {
                    terminal.resize(
                        self.size.0,
                        self.size.1,
                        cell_pixels(self.metrics.cell_width),
                        cell_pixels(self.metrics.line_height),
                    );
                    session.size = self.size;
                }
                session.servers = terminal.output_reader();
                session.terminal = Some(terminal);
            }
            Err(err) => {
                tracing::warn!("cannot start the terminal: {err}");
                session.failure = Some(err.to_string());
                session.exited = true;
            }
        }
        let events = cx.spawn(async move |this, cx| {
            while let Some(event) = receiver.next().await {
                let alive = this.update(cx, |this, cx| {
                    let shown = this.session().is_some_and(|session| session.id == id);
                    let Some(session) = this.sessions.iter_mut().find(|s| s.id == id) else {
                        return;
                    };
                    let output = matches!(event, TerminalEvent::Wakeup);
                    let mut happened = output.then_some(tasks::Happened::Output);
                    match event {
                        TerminalEvent::Wakeup | TerminalEvent::Bell => {}
                        TerminalEvent::Title(title) => session.title = Some(title),
                        TerminalEvent::ResetTitle => session.title = None,
                        TerminalEvent::ClipboardStore(text) => {
                            match this.settings.clipboard_write {
                                TerminalClipboardWrite::Always => {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                                }
                                TerminalClipboardWrite::Ask => {
                                    cx.emit(TerminalPanelEvent::ClipboardOffer(text));
                                }
                                TerminalClipboardWrite::Never => {}
                            }
                        }
                        TerminalEvent::Exited(code) => {
                            session.exited = true;
                            session.exit_code = code;
                            happened = Some(tasks::Happened::Exited(code));
                        }
                    }
                    if output {
                        for server in this.announced_servers(id) {
                            cx.emit(TerminalPanelEvent::ServerStarted(server));
                        }
                    }
                    if output && shown {
                        this.schedule_find_refresh(cx);
                    }
                    if let Some(happened) = happened {
                        this.task_event(id, happened, cx);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        Session {
            _events: events,
            ..session
        }
    }

    /// The servers of this computer that session `id` has printed the address of since it was
    /// last asked.
    fn announced_servers(&mut self, id: u64) -> Vec<vireo_webview::dev_server::DevServer> {
        let Some(session) = self.sessions.iter_mut().find(|session| session.id == id) else {
            return Vec::new();
        };
        let Some(terminal) = &session.terminal else {
            return Vec::new();
        };
        let output = terminal.read_output(&mut session.servers, SERVER_SCAN_ROWS, false);
        output
            .lines
            .iter()
            .flat_map(|line| vireo_webview::dev_server::find(line))
            .collect()
    }

    /// Replaces the shown shell with a fresh one; a task runs again.
    fn restart(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.shown_task() {
            cx.emit(TerminalPanelEvent::TaskRerun { key });
            return;
        }
        let fresh = self.spawn(cx);
        if let Some(session) = self.sessions.get_mut(self.active) {
            if let Some(terminal) = session.terminal.as_mut() {
                terminal.kill();
            }
            *session = fresh;
        } else {
            self.sessions.push(fresh);
            self.active = self.sessions.len() - 1;
        }
        self.refresh_find(true, cx);
        cx.notify();
    }

    /// Fits the shell to the space the panel was given.
    fn fit(&mut self) {
        let Some(bounds) = self.grid_bounds.get() else {
            return;
        };
        let columns = (bounds.size.width.as_f32() / self.metrics.cell_width)
            .floor()
            .max(2.0);
        let rows = (bounds.size.height.as_f32() / self.metrics.line_height)
            .floor()
            .max(1.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "small positive"
        )]
        let size = (columns as u16, rows as u16);
        self.size = size;
        // Only the shown shell is fitted; another catches up when shown.
        if let Some(session) = self.sessions.get_mut(self.active)
            && session.size != size
        {
            session.size = size;
            if let Some(terminal) = &session.terminal {
                terminal.resize(
                    size.0,
                    size.1,
                    cell_pixels(self.metrics.cell_width),
                    cell_pixels(self.metrics.line_height),
                );
            }
        }
    }

    /// The line of the terminal, counted from the oldest, and the column of the cell under
    /// `position`, if it is on text the terminal draws.
    fn row_cell_at(&self, position: vireo_ui::gpui::Point<Pixels>) -> Option<(usize, u16)> {
        if self.blocks_shown() {
            return self.block_cell(position);
        }
        let (line, column) = self.cell_inside(position)?;
        Some((self.active_terminal()?.top_row() + line, column))
    }

    fn cell_at(&self, position: vireo_ui::gpui::Point<Pixels>) -> Option<ViewportPoint> {
        let bounds = self.grid_bounds.get()?;
        let x = (position.x - bounds.left()).as_f32().max(0.0);
        let y = (position.y - bounds.top()).as_f32().max(0.0);
        #[expect(clippy::cast_possible_truncation, reason = "a screen's worth of cells")]
        Some(ViewportPoint {
            line: ((y / self.metrics.line_height) as i32).min(i32::from(self.size.1) - 1),
            column: ((x / self.metrics.cell_width) as i32).min(i32::from(self.size.0) - 1),
        })
    }

    /// The line and column of the cell at `position`, if it is on the grid.
    fn cell_inside(&self, position: vireo_ui::gpui::Point<Pixels>) -> Option<(usize, u16)> {
        let bounds = self.grid_bounds.get().filter(|b| b.contains(&position))?;
        let x = (position.x - bounds.left()).as_f32();
        let y = (position.y - bounds.top()).as_f32();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "inside the grid"
        )]
        let (line, column) = (
            (y / self.metrics.line_height) as usize,
            (x / self.metrics.cell_width) as u16,
        );
        (line < usize::from(self.size.1) && column < self.size.0).then_some((line, column))
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Keys typed in the find field bubble up to here; they are not the
        // shell's.
        if !self.focus_handle.is_focused(window) {
            return;
        }
        // The shell is typed into from here on, so it stays where it is.
        self.fresh = false;
        if self.find_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.clipboard_key(event, cx) {
            cx.stop_propagation();
            return;
        }
        let keystroke = &event.keystroke;
        let mods = &keystroke.modifiers;
        // A finished shell restarts on Enter, as other terminals offer.
        if self.exited() {
            if keystroke.key == "enter" {
                if self
                    .session()
                    .is_some_and(|session| session.label.is_some())
                {
                    // What a debugger ran has nothing to start again: the tab goes.
                    self.close_session(self.active, cx);
                } else {
                    self.restart(cx);
                }
            }
            cx.stop_propagation();
            return;
        }
        if self.blocks_key(event, cx) {
            cx.stop_propagation();
            return;
        }
        let Some(terminal) = self.active_terminal() else {
            return;
        };
        if mods.platform {
            // Command shortcuts belong to the application on macOS.
            return;
        }
        let modifiers = Modifiers {
            ctrl: mods.control,
            alt: mods.alt,
            shift: mods.shift,
        };
        let bytes = match key_for(&keystroke.key) {
            Some(key) => terminal.encode_key(key, modifiers),
            None if !mods.control && !mods.alt => keystroke
                .key_char
                .as_ref()
                .map(|text| text.as_bytes().to_vec()),
            None => keystroke
                .key
                .chars()
                .next()
                .filter(|_| keystroke.key.chars().count() == 1)
                .and_then(|c| terminal.encode_key(Key::Char(c), modifiers)),
        };
        if let Some(bytes) = bytes {
            terminal.clear_selection();
            terminal.write(&bytes);
            self.blocks_typed();
            cx.stop_propagation();
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if event.modifiers.secondary(cx) && self.open_link_at(event.position, cx) {
            return;
        }
        if self.blocks_mouse_down(event, cx) {
            return;
        }
        let (Some(terminal), Some(point)) = (self.active_terminal(), self.cell_at(event.position))
        else {
            return;
        };
        let kind = match event.click_count {
            2 => SelectionKind::Word,
            3.. => SelectionKind::Line,
            _ => SelectionKind::Simple,
        };
        if event.click_count == 1 {
            terminal.clear_selection();
        }
        terminal.start_selection(point, kind);
        self.selecting = true;
        self.begin_drag(event.position, cx);
        cx.notify();
    }

    /// Follows the pointer over the panel. A selection being made is not the business of this:
    /// it follows the pointer wherever it goes, which is `drag`'s.
    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.update_hover(Some(event.position), event.modifiers.secondary(cx), cx);
        self.blocks_mouse_move(event, cx);
    }

    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let lines = match event.delta {
            ScrollDelta::Lines(delta) => delta.y * 3.0,
            ScrollDelta::Pixels(delta) => delta.y.as_f32() / self.metrics.line_height,
        };
        #[expect(clippy::cast_possible_truncation, reason = "a wheel step")]
        let lines = lines.round() as i32;
        // A program that wants the wheel has it, whether blocks are drawn or not.
        if lines != 0
            && let (Some(terminal), Some(at)) =
                (self.active_terminal(), self.cell_at(event.position))
            && terminal.wheel(lines, at)
        {
            return;
        }
        if self.blocks_scroll(event, cx) {
            return;
        }
        if let Some(terminal) = self.active_terminal()
            && lines != 0
        {
            terminal.scroll(lines);
            cx.notify();
        }
    }

    /// One shell in the header: its title, a close button on hover.
    fn session_chip(
        index: usize,
        label: SharedString,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        TabItem::new(("terminal-session", index))
            .shape(TabShape::Chip)
            .icon(Lucide::SquareTerminal)
            .label(label)
            .selected(selected)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_session(index, window, cx);
            }))
            .on_close(cx.listener(move |this, (), _, cx| this.close_session(index, cx)))
    }

    /// Lets the strip of chips come to rest on a chip, as [`chips::rest`] says from how the chips
    /// were laid out in the last frame, with `keep` the one that has to show.
    fn rest_chips(&self, keep: Option<usize>) -> chips::Rest {
        let strip = self.chips.bounds();
        let origin = strip.left();
        let spans: Vec<_> = (0..self.chips.children_count())
            .filter_map(|index| self.chips.bounds_for_item(index))
            .map(|bounds| chips::Span {
                left: (bounds.left() - origin).as_f32(),
                right: (bounds.right() - origin).as_f32(),
            })
            .collect();
        let width = strip.size.width.as_f32();
        let scrolled = -self.chips.offset().x.as_f32();
        let rest = if width > 0.0 {
            chips::rest(&spans, width, scrolled, keep)
        } else {
            chips::Rest {
                offset: 0.0,
                padding: 0.0,
            }
        };
        self.chips
            .set_offset(vireo_ui::gpui::point(px(-rest.offset), px(0.0)));
        rest
    }

    /// The strip of the shells' chips, scrolled to rest on a chip, which scrolls when there are
    /// more than fit.
    fn chip_strip(&self, labels: Vec<SharedString>, cx: &mut Context<Self>) -> AnyElement {
        let active = self.active;
        // The chips scroll to the active one when it or its label changes.
        let shown = labels.get(active).map(|label| (active, label.clone()));
        let reveal = *self.revealed.borrow() != shown;
        let measured = self.chips.children_count() == labels.len();
        let rest = self.rest_chips(reveal.then_some(active).filter(|_| measured));
        if reveal {
            if measured {
                *self.revealed.borrow_mut() = shown;
            } else {
                // The chips are measured as they are drawn, which is the next frame for new ones.
                cx.notify();
            }
        }
        let chips: Vec<_> = labels
            .into_iter()
            .enumerate()
            .map(|(index, label)| Self::session_chip(index, label, index == active, cx))
            .collect();
        h_flex()
            .id("terminal-chips")
            .min_w_0()
            .gap_1()
            .overflow_x_scroll()
            .track_scroll(&self.chips)
            // Scrolling by hand lands on a chip, once the next frame is made.
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .pr(px(rest.padding))
            .children(chips)
            .into_any_element()
    }

    /// The buttons that start, restart and kill a shell.
    fn header_buttons(cx: &mut Context<Self>) -> AnyElement {
        let button = |id: &'static str, icon: Lucide, tip: &'static str| {
            IconButton::new(id, icon)
                .size(FieldSize::Small)
                .tooltip(tip)
        };
        h_flex()
            .flex_none()
            .gap_1()
            .child(
                button("terminal-new", Lucide::Plus, "New Terminal (Ctrl+Shift+`)").on_click(
                    cx.listener(|this, _, window, cx| {
                        this.add_session(cx);
                        window.focus(&this.focus_handle, cx);
                    }),
                ),
            )
            .child(
                button("terminal-restart", Lucide::RotateCcw, "Restart")
                    .on_click(cx.listener(|this, _, _, cx| this.restart(cx))),
            )
            .child(
                button("terminal-kill", Lucide::Trash, "Kill Terminal")
                    .on_click(cx.listener(|this, _, _, cx| this.close_session(this.active, cx))),
            )
            .into_any_element()
    }

    /// The header: the panel's tabs, and, as far as the width allows, the chips of the shells and
    /// the buttons that start, restart and kill one, see [`Level`].
    fn render_header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let labels = session_labels(&self.sessions);
        let tabs = bottom_tabs::tabs_width(self.problem_count, window, cx);
        let level = Level::of(self.width.get(), tabs);
        let extra = match level {
            Level::Overflow => self.overflow_button(&labels, cx),
            Level::Strip | Level::Sessions => {
                let sessions = if level == Level::Strip {
                    self.chip_strip(labels, cx)
                } else {
                    self.sessions_button(&labels, cx)
                };
                h_flex()
                    .min_w_0()
                    .gap_1()
                    .child(sessions)
                    .child(div().flex_none().w(zoomed(header::SPACER)))
                    .child(Self::header_buttons(cx))
                    .into_any_element()
            }
        };
        bottom_tabs::header(bottom_tabs::Tab::Terminal, self.problem_count)
            .extra(extra, level.reserve())
            .maximized(self.maximized)
    }

    /// Whether the panel fills the body, which the header's button shows.
    pub(crate) fn set_maximized(&mut self, maximized: bool, cx: &mut Context<Self>) {
        if self.maximized != maximized {
            self.maximized = maximized;
            cx.notify();
        }
    }

    /// The number shown on the Problems tab.
    pub(crate) fn set_problem_count(&mut self, count: usize, cx: &mut Context<Self>) {
        if self.problem_count != count {
            self.problem_count = count;
            cx.notify();
        }
    }
}

impl Drop for TerminalPanel {
    fn drop(&mut self) {
        for session in &mut self.sessions {
            if let Some(terminal) = session.terminal.as_mut() {
                terminal.kill();
            }
        }
    }
}

/// The shells' titles, numbered where several share one.
/// Whether `shell` ran on `session` and ended without saying how, as a program does when the
/// connection under it breaks. A shell the person ended has an exit code.
fn lost_shell(shell: &Session, session: &vireo_remote::Session) -> bool {
    shell.exited
        && shell.exit_code.is_none()
        && shell.task.is_none()
        && shell.label.is_none()
        && shell
            .started
            .as_ref()
            .is_some_and(|started| started.host.session().is_same(session))
}

fn session_labels(sessions: &[Session]) -> Vec<SharedString> {
    let titles: Vec<SharedString> = sessions.iter().map(Session::title).collect();
    number_duplicates(&titles)
}

/// `a, a, b` as `a 1, a 2, b`.
fn number_duplicates(titles: &[SharedString]) -> Vec<SharedString> {
    titles
        .iter()
        .enumerate()
        .map(|(index, title)| {
            let same = titles.iter().filter(|other| *other == title).count();
            if same < 2 {
                return title.clone();
            }
            let nth = titles[..=index]
                .iter()
                .filter(|other| *other == title)
                .count();
            format!("{title} {nth}").into()
        })
        .collect()
}

/// The console sets the title to the full path of the running program;
/// `C:\WINDOWS\...\powershell.exe` reads better as `powershell`.
fn short_title(title: &str) -> String {
    let title = title.trim();
    let (prefix, rest) = match title.split_once(": ") {
        Some((prefix, rest)) if !prefix.contains(['\\', '/']) => (Some(prefix), rest),
        _ => (None, title),
    };
    let is_program = rest.contains(['\\', '/'])
        && Path::new(rest)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
    if !is_program {
        return title.to_owned();
    }
    let name = rest
        .rsplit(['\\', '/'])
        .next()
        .and_then(|file| file.get(..file.len() - 4))
        .unwrap_or(rest);
    match prefix {
        Some(prefix) => format!("{prefix}: {name}"),
        None => name.to_owned(),
    }
}

fn key_for(key: &str) -> Option<Key> {
    Some(match key {
        "enter" => Key::Enter,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "escape" => Key::Escape,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "insert" => Key::Insert,
        "delete" => Key::Delete,
        "space" => Key::Char(' '),
        other => {
            let number = other.strip_prefix('f')?.parse::<u8>().ok()?;
            (1..=12).contains(&number).then_some(Key::F(number))?
        }
    })
}

/// Colors of the theme the terminal draws with.
struct Palette {
    ansi: [Hsla; 16],
    foreground: Hsla,
    background: Hsla,
}

impl Palette {
    fn new(cx: &App) -> Self {
        let theme = cx.vireo_theme();
        Self {
            ansi: theme.terminal.ansi().map(|c| color(c).into()),
            foreground: color(theme.colors.editor_foreground).into(),
            background: color(theme.colors.editor_background).into(),
        }
    }

    fn resolve(&self, term: TermColor) -> Option<Hsla> {
        match term {
            TermColor::DefaultForeground => Some(self.foreground),
            TermColor::DefaultBackground => None,
            TermColor::Named(index) => self.ansi.get(usize::from(index)).copied(),
            TermColor::Indexed(index) => Some(indexed(index, &self.ansi)),
            TermColor::Rgb(r, g, b) => Some(rgb(u32::from_be_bytes([0, r, g, b])).into()),
        }
    }
}

/// The xterm 256-color palette beyond the first sixteen.
fn indexed(index: u8, ansi: &[Hsla; 16]) -> Hsla {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match index {
        0..=15 => ansi[usize::from(index)],
        16..=231 => {
            let n = index - 16;
            let (r, g, b) = (
                LEVELS[usize::from(n / 36)],
                LEVELS[usize::from(n / 6 % 6)],
                LEVELS[usize::from(n % 6)],
            );
            rgb(u32::from_be_bytes([0, r, g, b])).into()
        }
        _ => {
            let level = 8 + (index - 232) * 10;
            rgb(u32::from_be_bytes([0, level, level, level])).into()
        }
    }
}

/// One line of the grid as text with styled runs, gaps filled with spaces.
fn line_text(
    line: &vireo_terminal::SnapshotLine,
    palette: &Palette,
    mono: &Font,
) -> (SharedString, Vec<TextRun>) {
    let mut text = String::new();
    let mut runs = Vec::new();
    let mut column = 0_u16;
    let plain = |len: usize| TextRun {
        len,
        font: mono.clone(),
        color: palette.foreground,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    for run in &line.runs {
        if run.column > column {
            let gap = usize::from(run.column - column);
            text.push_str(&" ".repeat(gap));
            runs.push(plain(gap));
        }
        let mut run_font = mono.clone();
        if run.bold {
            run_font.weight = FontWeight::BOLD;
        }
        if run.italic {
            run_font.style = FontStyle::Italic;
        }
        let mut foreground = palette.resolve(run.fg).unwrap_or(palette.foreground);
        if run.dim {
            foreground = foreground.opacity(0.6);
        }
        let background = palette
            .resolve(run.bg)
            .filter(|bg| *bg != palette.background);
        text.push_str(&run.text);
        runs.push(TextRun {
            len: run.text.len(),
            font: run_font,
            color: foreground,
            background_color: background,
            underline: run.underline.then_some(UnderlineStyle {
                color: Some(foreground),
                thickness: px(1.0),
                wavy: false,
            }),
            strikethrough: run.strikethrough.then_some(StrikethroughStyle {
                thickness: px(1.0),
                color: Some(foreground),
            }),
        });
        column = run.column + run.width;
    }
    runs.retain(|run| run.len > 0);
    (text.into(), runs)
}

/// The lines of the grid as styled text.
fn text_lines(
    snapshot: &Snapshot,
    palette: &Palette,
    mono: &Font,
    line_height: f32,
) -> Vec<AnyElement> {
    snapshot
        .cells
        .iter()
        .map(|line| {
            let (text, runs) = line_text(line, palette, mono);
            div()
                .h(px(line_height))
                .whitespace_nowrap()
                .child(StyledText::new(text).with_runs(runs))
                .into_any_element()
        })
        .collect()
}

impl TerminalPanel {
    /// Measures the cells again when the font or its size changed.
    fn sync_metrics(&mut self, window: &Window, cx: &App) {
        let (family, font_size) = Metrics::wanted(self.settings.font_size, window, cx);
        if !self.metrics.is_for(&family, font_size) {
            self.metrics = Metrics::measure(family, font_size, window);
            // Every shell is told the new cell size when it is next fitted.
            for session in &mut self.sessions {
                session.size = (0, 0);
            }
        }
    }

    /// The cell grid: the text with everything drawn over it.
    fn render_grid(
        &self,
        palette: &Palette,
        mono: &Font,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let snapshot: Option<Snapshot> = self.active_terminal().map(Terminal::snapshot);
        let focused = self.focus_handle.is_focused(window);
        let (overlays, lines) = snapshot.as_ref().map_or_else(
            || (Vec::new(), Vec::new()),
            |snapshot| {
                (
                    self.overlays(
                        snapshot,
                        snapshot
                            .history_size
                            .saturating_sub(snapshot.display_offset),
                        focused,
                        cx,
                    ),
                    text_lines(snapshot, palette, mono, self.metrics.line_height),
                )
            },
        );
        let bounds = Rc::clone(&self.grid_bounds);
        let entity = cx.entity().downgrade();
        // A shell with the integration keeps the inset of its blocks while a program has the
        // whole screen, so that it is not resized as the program starts and ends.
        let across = if self.active_terminal().is_some_and(Terminal::integrated) {
            INSET
        } else {
            PADDING
        };
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .mx(crisp(across))
            .my(crisp(PADDING))
            .overflow_hidden()
            .font(mono.clone())
            .text_size(px(self.metrics.font_size))
            .line_height(px(self.metrics.line_height))
            .text_color(palette.foreground)
            .when(self.hover.is_some(), Styled::cursor_pointer)
            .child(
                canvas(
                    move |area, _, cx| {
                        // Sizes follow the layout: when the space changed,
                        // the next frame refits the shell.
                        if bounds.get() != Some(area) {
                            bounds.set(Some(area));
                            let _ = entity.update(cx, |_, cx| cx.notify());
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(overlays)
            .child(v_flex().children(lines))
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_metrics(window, cx);
        self.fit();
        let palette = Palette::new(cx);
        let theme = cx.theme().clone();
        let mono = Font {
            features: self.settings.font_ligatures.features(),
            ..font(theme.mono_font_family.clone())
        };
        let grid = match self.render_transcript(&palette, &mono, window, cx) {
            Some(blocks) => blocks,
            None => self
                .render_grid(&palette, &mono, window, cx)
                .into_any_element(),
        };
        let panel = cx.entity().downgrade();
        let block_menu = self.block_menu.clone();

        v_flex()
            .id("terminal-panel")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(palette.background)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| window.focus(&this.focus_handle, cx)),
            )
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_scroll(cx.listener(Self::scroll))
            .on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, _, cx| {
                this.update_hover(this.pointer, event.modifiers.secondary(cx), cx);
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered {
                    this.update_hover(None, false, cx);
                    this.blocks_pointer_left(cx);
                }
            }))
            .child(Self::follow_pointer(cx))
            .child(header::measure(self.width.clone(), cx.entity_id()))
            .child(self.render_header(window, cx))
            .child(
                div()
                    .id("terminal-body")
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(grid)
                    .children(self.render_find(cx))
                    .context_menu(move |_, cx| {
                        let selected = panel
                            .read_with(cx, |this, _| this.has_selection())
                            .unwrap_or(false);
                        let text = cx
                            .read_from_clipboard()
                            .is_some_and(|item| item.text().is_some());
                        let alive = panel
                            .read_with(cx, |this, _| !this.exited())
                            .unwrap_or(false);
                        let block = panel
                            .read_with(cx, |this, _| this.hovered_block())
                            .ok()
                            .flatten();
                        Self::build_menu(&panel, selected, text && alive, block)
                    })
                    .handle(&block_menu),
            )
            .when(self.exited(), |el| {
                el.child(
                    div()
                        .px_3()
                        .pb_2()
                        .text_size(zoomed(12.0))
                        .text_color(theme.muted_foreground)
                        .child(self.exit_notice()),
                )
            })
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn shared_titles_are_numbered() {
        let titles: Vec<SharedString> = ["pwsh", "pwsh", "cargo"]
            .into_iter()
            .map(SharedString::from)
            .collect();
        let labels: Vec<String> = number_duplicates(&titles)
            .into_iter()
            .map(|label| label.to_string())
            .collect();
        assert_eq!(labels, ["pwsh 1", "pwsh 2", "cargo"]);
    }

    #[test]
    fn program_paths_shorten_to_their_name() {
        assert_eq!(
            short_title(r"C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe"),
            "powershell"
        );
        assert_eq!(
            short_title(r"Administrator: C:\Program Files\PowerShell\7\pwsh.exe"),
            "Administrator: pwsh"
        );
        assert_eq!(short_title("vim notes.txt"), "vim notes.txt");
        assert_eq!(short_title("~/src: cargo test"), "~/src: cargo test");
    }

    use super::*;

    #[test]
    fn named_keys_and_function_keys() {
        assert!(matches!(key_for("enter"), Some(Key::Enter)));
        assert!(matches!(key_for("f5"), Some(Key::F(5))));
        assert!(key_for("f13").is_none());
        assert!(key_for("a").is_none());
    }

    #[test]
    fn cube_and_gray_ramp() {
        let ansi = [Hsla::default(); 16];
        assert_eq!(indexed(16, &ansi), rgb(0x00_0000).into());
        assert_eq!(indexed(231, &ansi), rgb(0xff_ffff).into());
        assert_eq!(indexed(232, &ansi), rgb(0x08_0808).into());
    }
}
