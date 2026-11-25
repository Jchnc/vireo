//! Debugging in the window: breakpoints and launch configurations, the panels that show a
//! session, and the commands that drive it. Starting a session is in `launch`, and what a
//! running one does in `session`.

mod launch;
mod session;

pub(super) use self::launch::launch_for;

use std::path::{Path, PathBuf};

use vireo_dap::{Breakpoint, Breakpoints, Kind, LaunchConfig, Verification};
use vireo_editor_view::{
    BreakpointChange, BreakpointKind, BreakpointMark, BreakpointState, EditorView,
};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{
    AnyElement, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement as _,
    Subscription, Window,
};
use vireo_ui::toast::Toast;

use self::launch::{Launch, Pending};
use self::session::Session;
use super::Workspace;
use super::tasks::notify;
use crate::actions::{
    AddWatchExpression, ConfigureLaunch, RemoveAllBreakpoints, SelectLaunchConfiguration,
    ShowDebug, ToggleBreakpoint, ToggleDebugConsole,
};
use crate::debug::config;
use crate::debug::model::Phase;
use crate::debug_console::{ConsoleEvent, DebugConsole};
use crate::debug_panel::{BreakpointRow, DebugEvent, DebugPanel};
use crate::quick_input::{QuickInputOptions, QuickItem};

/// What the window knows of debugging.
pub(super) struct DebugState {
    pub(super) panel: Entity<DebugPanel>,
    pub(super) console: Entity<DebugConsole>,
    _events: [Subscription; 2],
    /// The breakpoints of the open folder, which survive sessions.
    breakpoints: Breakpoints,
    /// The entries of `.vireo/launch.json`.
    configs: Vec<LaunchConfig>,
    /// What can be debugged without a launch file: the programs of a Rust project.
    programs: Vec<Launch>,
    /// The name of the configuration that starting uses.
    selected: Option<String>,
    session: Option<Session>,
    next_session: u64,
    /// A build or task the session waits for before it starts.
    pending: Option<Pending>,
    /// What was started last, which restarting starts again.
    last: Option<Launch>,
}

impl Workspace {
    pub(super) fn new_debug(window: &mut Window, cx: &mut Context<Self>) -> DebugState {
        let panel = cx.new(|cx| DebugPanel::new(window, cx));
        let console = cx.new(|cx| DebugConsole::new(window, cx));
        let panel_events = cx.subscribe_in(&panel, window, |this, _, event, window, cx| {
            this.handle_debug_event(event, window, cx);
        });
        let console_events = cx.subscribe_in(&console, window, |this, _, event, window, cx| {
            let ConsoleEvent::Evaluate(expression) = event;
            this.debug_repl(expression.clone(), window, cx);
        });
        DebugState {
            panel,
            console,
            _events: [panel_events, console_events],
            breakpoints: Breakpoints::default(),
            configs: Vec::new(),
            programs: Vec::new(),
            selected: None,
            session: None,
            next_session: 0,
            pending: None,
            last: None,
        }
    }

    /// Registers the debugging commands on the workspace's root element.
    pub(super) fn debug_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::show_debug))
            .on_action(cx.listener(Self::start_debugging))
            .on_action(cx.listener(Self::stop_debugging))
            .on_action(cx.listener(Self::restart_debugging))
            .on_action(cx.listener(Self::pause_debugging))
            .on_action(cx.listener(Self::step_over))
            .on_action(cx.listener(Self::step_into))
            .on_action(cx.listener(Self::step_out))
            .on_action(cx.listener(Self::toggle_breakpoint))
            .on_action(cx.listener(Self::remove_all_breakpoints_action))
            .on_action(cx.listener(Self::toggle_debug_console))
            .on_action(cx.listener(Self::configure_launch))
            .on_action(cx.listener(Self::select_launch_configuration))
            .on_action(cx.listener(Self::add_watch_expression))
    }

    // --- Commands --------------------------------------------------------

    fn show_debug(&mut self, _: &ShowDebug, window: &mut Window, cx: &mut Context<Self>) {
        self.show_debug_view(window, cx);
    }

    fn toggle_breakpoint(&mut self, _: &ToggleBreakpoint, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, EditorView::toggle_breakpoint_at_cursor);
        }
    }

    fn remove_all_breakpoints_action(
        &mut self,
        _: &RemoveAllBreakpoints,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remove_all_breakpoints(cx);
    }

    fn toggle_debug_console(
        &mut self,
        _: &ToggleDebugConsole,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.bottom == Some(crate::bottom_tabs::Tab::DebugConsole)
            && self.console_has_focus(window, cx)
        {
            self.close_bottom_panel(&crate::actions::CloseBottomPanel, window, cx);
        } else {
            self.show_debug_console(window, cx);
        }
    }

    fn add_watch_expression(
        &mut self,
        _: &AddWatchExpression,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_debug_view(window, cx);
        self.debug
            .panel
            .update(cx, |panel, cx| panel.begin_watch(window, cx));
    }

    /// Opens `.vireo/launch.json`, creating it with a starting point first when the folder has
    /// none.
    fn configure_launch(
        &mut self,
        _: &ConfigureLaunch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.task_root(window, cx) else {
            return;
        };
        let path = root.join(crate::tasks::config::DIR).join(config::FILE);
        cx.spawn_in(window, async move |this, cx| {
            let target = path.clone();
            let created = cx
                .background_spawn(async move {
                    crate::tasks::config::create_with(&target, config::TEMPLATE)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match created {
                Ok(()) => this.open_path(path, window, cx),
                Err(err) => window.push_notification(
                    Toast::error(err.to_string()).title("The launch file could not be made"),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Asks which launch configuration starting uses.
    fn select_launch_configuration(
        &mut self,
        _: &SelectLaunchConfiguration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let names = self.launch_names();
        if names.is_empty() {
            notify(
                window,
                cx,
                "No launch configurations yet. Configure Launch adds some; a Rust project can \
                 also be debugged from the Debug command of the play buttons.",
            );
            return;
        }
        let items: Vec<QuickItem> = names
            .iter()
            .map(|(name, source)| QuickItem {
                label: name.clone().into(),
                detail: (*source).into(),
                ..QuickItem::default()
            })
            .collect();
        let highlighted = self
            .debug
            .selected
            .as_ref()
            .and_then(|chosen| names.iter().position(|(name, _)| name == chosen));
        let options = QuickInputOptions {
            title: Some("Launch configuration".into()),
            placeholder: "Pick what to debug".into(),
            items,
            highlighted,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, _, cx| {
            if let Some((name, _)) = item.and_then(|at| names.get(at)) {
                this.debug.selected = Some(name.clone());
                this.sync_debug_panel(cx);
            }
        });
    }

    /// The names of what can be started, with where each comes from.
    fn launch_names(&self) -> Vec<(String, &'static str)> {
        let file = self
            .debug
            .configs
            .iter()
            .map(|config| (config.name.clone(), "launch.json"));
        let programs = self
            .debug
            .programs
            .iter()
            .map(|launch| (launch.name(), "cargo"));
        file.chain(programs).collect()
    }

    // --- Views -----------------------------------------------------------

    /// Shows the Run and Debug view in the sidebar.
    pub(super) fn show_debug_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_sidebar_view(super::sidebar::SidebarView::Debug, window, cx);
    }

    /// Shows the Debug Console in the bottom panel, with the focus in its input.
    pub(super) fn show_debug_console(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bottom = Some(crate::bottom_tabs::Tab::DebugConsole);
        self.focus_bottom(window, cx);
        cx.notify();
    }

    fn console_has_focus(&self, window: &Window, cx: &Context<Self>) -> bool {
        use vireo_ui::gpui::Focusable as _;
        self.debug
            .console
            .focus_handle(cx)
            .contains_focused(window, cx)
    }

    /// Hands the panel what it shows of the folder: the configuration chosen, the breakpoints.
    pub(super) fn sync_debug_panel(&mut self, cx: &mut Context<Self>) {
        let names = self.launch_names();
        let chosen = self
            .debug
            .selected
            .clone()
            .filter(|chosen| names.iter().any(|(name, _)| name == chosen))
            .or_else(|| names.first().map(|(name, _)| name.clone()));
        self.debug.selected.clone_from(&chosen);
        let rows = BreakpointRow::of(&self.debug.breakpoints);
        let root = self.project.as_ref().map(|project| project.root.clone());
        self.debug.panel.update(cx, |panel, cx| {
            panel.set_root(root, cx);
            panel.set_config(chosen, cx);
            panel.set_breakpoints(rows, cx);
        });
    }

    /// The folder was opened or closed: the breakpoints and launch configurations are its
    /// own, and a session of the one before ends.
    pub(super) fn reset_debug(&mut self, cx: &mut Context<Self>) {
        self.end_debug_session(false, cx);
        self.debug.pending = None;
        self.debug.configs.clear();
        self.debug.programs.clear();
        self.debug.selected = None;
        self.debug.last = None;
        let root = self
            .project
            .as_ref()
            .map(|project| project.root.clone())
            .filter(|root| !vireo_remote::is_remote_path(root));
        self.debug.breakpoints = root
            .as_ref()
            .map(|root| self.remembered_breakpoints(root))
            .unwrap_or_default();
        self.sync_breakpoint_marks(cx);
        self.sync_debug_panel(cx);
        if let Some(root) = root {
            Self::read_launch_file(root, cx);
        }
    }

    /// Reads `.vireo/launch.json` and the programs of a Cargo project in the background.
    fn read_launch_file(root: PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let at = root.clone();
            let (text, programs) = cx
                .background_spawn(async move {
                    let text = std::fs::read_to_string(
                        at.join(crate::tasks::config::DIR).join(config::FILE),
                    )
                    .ok();
                    (text, launch::programs_of(&at))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                // Another folder was opened meanwhile.
                if this.project.as_ref().map(|project| &project.root) != Some(&root) {
                    return;
                }
                let parsed = text.as_deref().map(config::parse).unwrap_or_default();
                for problem in &parsed.problems {
                    tracing::warn!(%problem, "launch.json");
                }
                this.debug.configs = parsed.configs;
                this.debug.programs = programs;
                this.sync_debug_panel(cx);
            });
        })
        .detach();
    }

    /// A file was saved: the launch file is read again.
    pub(super) fn debug_file_saved(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(root) = self.project.as_ref().map(|project| project.root.clone()) else {
            return;
        };
        if path == root.join(crate::tasks::config::DIR).join(config::FILE) {
            Self::read_launch_file(root, cx);
        }
    }

    // --- The panel and the console ---------------------------------------

    fn handle_debug_event(
        &mut self,
        event: &DebugEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            DebugEvent::Start => self.start_or_continue(window, cx),
            DebugEvent::Stop => self.end_debug_session(true, cx),
            DebugEvent::PickConfig => {
                self.select_launch_configuration(&SelectLaunchConfiguration, window, cx);
            }
            DebugEvent::EditLaunch => self.configure_launch(&ConfigureLaunch, window, cx),
            DebugEvent::Variables(reference) => self.debug_read_variables(*reference, cx),
            DebugEvent::SelectFrame { thread, frame } => {
                self.debug_select_frame(*thread, *frame, window, cx);
            }
            DebugEvent::SelectThread(thread) => self.debug_select_thread(*thread, window, cx),
            DebugEvent::AddWatch(expression) => self.debug_add_watch(expression.clone(), cx),
            DebugEvent::RemoveWatch(at) => {
                self.debug
                    .panel
                    .update(cx, |panel, cx| panel.remove_watch(*at, cx));
            }
            DebugEvent::Open(place) => {
                let (line, column) = (u32::try_from(place.line), u32::try_from(place.column));
                self.open_file_at(&place.path, line.ok(), column.ok(), window, cx);
            }
            DebugEvent::RemoveBreakpoint { path, line } => {
                self.debug.breakpoints.remove(path, *line);
                self.breakpoints_changed(path, cx);
            }
            DebugEvent::EnableBreakpoint {
                path,
                line,
                enabled,
            } => {
                self.debug.breakpoints.set_enabled(path, *line, *enabled);
                self.breakpoints_changed(path, cx);
            }
            DebugEvent::RemoveAllBreakpoints => self.remove_all_breakpoints(cx),
            DebugEvent::EnableAllBreakpoints(enabled) => {
                self.debug.breakpoints.set_all_enabled(*enabled);
                let files: Vec<PathBuf> = self
                    .debug
                    .breakpoints
                    .files()
                    .map(Path::to_path_buf)
                    .collect();
                for file in files {
                    self.breakpoints_changed(&file, cx);
                }
            }
        }
    }

    // --- Breakpoints -----------------------------------------------------

    /// The editor asked to change the breakpoint on its 0-based `line`.
    pub(super) fn breakpoint_requested(
        &mut self,
        editor: &Entity<EditorView>,
        line: usize,
        change: BreakpointChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            notify(window, cx, "Save the file to put breakpoints in it.");
            return;
        };
        let line = line + 1;
        let known = self
            .debug
            .breakpoints
            .at(&path, line)
            .map(|entry| entry.breakpoint.clone());
        match change {
            BreakpointChange::Toggle => {
                self.debug.breakpoints.toggle(&path, line);
            }
            BreakpointChange::SetEnabled(enabled) => {
                self.debug.breakpoints.set_enabled(&path, line, enabled);
            }
            BreakpointChange::EditCondition => {
                let current = known.and_then(|breakpoint| breakpoint.condition);
                self.ask_breakpoint_text(&path, line, Field::Condition, current, window, cx);
                return;
            }
            BreakpointChange::EditHitCount => {
                let current = known.and_then(|breakpoint| breakpoint.hit_condition);
                self.ask_breakpoint_text(&path, line, Field::HitCount, current, window, cx);
                return;
            }
            BreakpointChange::EditLogMessage => {
                let current = known.and_then(|breakpoint| breakpoint.log_message);
                self.ask_breakpoint_text(&path, line, Field::LogMessage, current, window, cx);
                return;
            }
        }
        self.breakpoints_changed(&path, cx);
    }

    /// Asks for the condition, hit count or message of the breakpoint on `line` of `path`
    /// (counted from one), which is made when there is none. An empty answer clears it.
    fn ask_breakpoint_text(
        &mut self,
        path: &Path,
        line: usize,
        field: Field,
        current: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, placeholder) = field.prompt();
        let options = QuickInputOptions {
            title: Some(format!("{title} \u{2014} line {line}").into()),
            placeholder: placeholder.into(),
            initial: current.unwrap_or_default(),
            ..QuickInputOptions::default()
        };
        let path = path.to_path_buf();
        self.show_quick_input(options, window, cx, move |this, text, _, _, _, cx| {
            let text = text.trim();
            let mut breakpoint = this
                .debug
                .breakpoints
                .at(&path, line)
                .map_or_else(|| Breakpoint::new(line), |entry| entry.breakpoint.clone());
            let value = (!text.is_empty()).then(|| text.to_owned());
            match field {
                Field::Condition => breakpoint.condition = value,
                Field::HitCount => breakpoint.hit_condition = value,
                Field::LogMessage => breakpoint.log_message = value,
            }
            this.debug.breakpoints.set(&path, breakpoint);
            this.breakpoints_changed(&path, cx);
        });
    }

    fn remove_all_breakpoints(&mut self, cx: &mut Context<Self>) {
        let files: Vec<PathBuf> = self
            .debug
            .breakpoints
            .files()
            .map(Path::to_path_buf)
            .collect();
        self.debug.breakpoints.clear();
        for file in files {
            self.breakpoints_changed(&file, cx);
        }
    }

    /// The breakpoints of `path` changed: the editors, the panel, the adapter and the saved
    /// state all learn it.
    pub(super) fn breakpoints_changed(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.sync_breakpoint_marks(cx);
        self.sync_debug_panel(cx);
        self.send_breakpoints(path, cx);
        if let Some(root) = self.project.as_ref().map(|project| project.root.clone()) {
            self.remember_breakpoints(&root, &self.debug.breakpoints.clone(), cx);
        }
    }

    /// The pointer rests on the text at `offset`: shows what the program holds there while it
    /// is stopped, and what the language server knows otherwise.
    pub(super) fn hover_requested(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.debug_hover(editor, offset, window, cx) {
            self.lsp_hover(editor, offset, window, cx);
        }
    }

    /// The toolbar that floats over the editors while a program is debugged.
    pub(super) fn render_debug_toolbar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let phase = self.debug.phase();
        if !phase.is_active() {
            return None;
        }
        let left = super::sidebar::rail::width(cx)
            + if self.sidebar.visible {
                self.sidebar.width.as_f32()
            } else {
                0.0
            };
        // Under the tabs and the breadcrumbs, which the toolbar leaves readable.
        let top = super::TITLE_BAR_HEIGHT + crate::tab_bar::height(cx) + BREADCRUMBS_HEIGHT + 8.0;
        Some(crate::debug_toolbar::toolbar(phase, (left, top), cx).into_any_element())
    }

    /// Shows the breakpoints in every editor.
    pub(super) fn sync_breakpoint_marks(&self, cx: &mut Context<Self>) {
        let editors: Vec<_> = self.hosts().cloned().collect();
        for editor in &editors {
            self.apply_breakpoint_marks(editor, cx);
        }
    }

    /// Shows the breakpoints of the file of `editor`, and where the program is stopped in it.
    pub(super) fn apply_breakpoint_marks(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let marks = marks_of(&self.debug.breakpoints, &path);
        let execution = self.execution_mark(&path);
        editor.update(cx, |view, cx| {
            view.set_breakpoints(marks, cx);
            view.set_execution(execution, cx);
        });
    }

    /// An editor's text changed: the breakpoints it shows moved with it, and so do those kept.
    pub(super) fn follow_breakpoints(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let shifts = editor.read(cx).breakpoint_moves();
        if shifts.iter().all(|(line, now)| *now == Some(*line)) {
            return;
        }
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let moved = self.debug.breakpoints.retarget(&path, |line| {
            shifts
                .iter()
                .find(|(was, _)| was + 1 == line)
                .and_then(|(_, now)| *now)
                .map(|now| now + 1)
        });
        if moved {
            self.breakpoints_changed(&path, cx);
        }
    }
}

/// About how tall the breadcrumbs are, under the tabs.
const BREADCRUMBS_HEIGHT: f32 = 24.0;

/// What a breakpoint's prompt changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Condition,
    HitCount,
    LogMessage,
}

impl Field {
    /// The title of the prompt and what its field asks for.
    fn prompt(self) -> (&'static str, &'static str) {
        match self {
            Self::Condition => (
                "Stop only when this is true",
                "An expression, such as i > 10. Empty for no condition",
            ),
            Self::HitCount => (
                "Stop after this many hits",
                "A count, such as 5, or a test, such as >5 or %2. Empty for none",
            ),
            Self::LogMessage => (
                "Log a message instead of stopping",
                "Text, with {expressions} in braces. Empty for a plain breakpoint",
            ),
        }
    }
}

/// How the editor draws the breakpoints of `path`.
fn marks_of(breakpoints: &Breakpoints, path: &Path) -> Vec<BreakpointMark> {
    breakpoints
        .of(path)
        .iter()
        .map(|entry| {
            let breakpoint = &entry.breakpoint;
            let state = match (&entry.verification, breakpoint.enabled) {
                (_, false) => BreakpointState::Disabled,
                (Verification::Unverified(_), true) => BreakpointState::Unverified,
                _ => BreakpointState::Active,
            };
            let note = match (&entry.verification, breakpoint.kind()) {
                (Verification::Unverified(Some(why)), _) if breakpoint.enabled => Some(why.clone()),
                (_, Kind::Log) => breakpoint.log_message.clone(),
                (_, Kind::Conditional) => breakpoint.condition.clone().or_else(|| {
                    breakpoint
                        .hit_condition
                        .as_ref()
                        .map(|hits| format!("hit {hits}"))
                }),
                (_, Kind::Stop) => None,
            };
            BreakpointMark {
                line: breakpoint.line - 1,
                kind: match breakpoint.kind() {
                    Kind::Stop => BreakpointKind::Stop,
                    Kind::Conditional => BreakpointKind::Conditional,
                    Kind::Log => BreakpointKind::Log,
                },
                state,
                note,
            }
        })
        .collect()
}

impl DebugState {
    /// How far the session has come.
    pub(super) fn phase(&self) -> Phase {
        self.session.as_ref().map_or_else(
            || {
                if self.pending.is_some() {
                    Phase::Starting
                } else {
                    Phase::Idle
                }
            },
            Session::phase,
        )
    }
}
