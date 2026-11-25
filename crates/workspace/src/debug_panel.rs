//! The Run and Debug view in the sidebar: the launch configuration and the button that
//! starts it, and while the program is debugged its variables, the expressions watched, its
//! call stacks and the breakpoints.
//!
//! The panel owns what is known of the session ([`crate::debug::model`]) and draws it; asking
//! the adapter is up to the workspace, which the panel tells through [`DebugEvent`] and which
//! answers by filling the panel in.

use std::collections::HashSet;
use std::path::PathBuf;

use vireo_dap::Breakpoints;
use vireo_dap::protocol::Variable;
use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
};
use vireo_ui::scrolled;
use vireo_ui::zoom::zoomed;

use crate::debug::model::{
    Phase, Place, ScopeInfo, TargetRow, ThreadInfo, Variables, Watch, Watched,
};

mod sections;

/// What the panel asks of the workspace.
pub(crate) enum DebugEvent {
    /// Start the configuration that is chosen, or continue a stopped program.
    Start,
    /// End the session.
    Stop,
    /// Choose another configuration.
    PickConfig,
    /// Open `.vireo/launch.json`, creating it first.
    EditLaunch,
    /// Add a starting point to `.vireo/launch.json`, which is chosen from a list.
    AddLaunch,
    /// Read the variables that `reference` stands for.
    Variables(i64),
    /// Look at a frame of a thread.
    SelectFrame { thread: i64, frame: i64 },
    /// Look at the call stack of a thread.
    SelectThread(i64),
    /// Look at another program of the session, which the adapter started besides the first.
    SelectTarget(u64),
    /// Change what a variable holds: the variable `name` of what `parent` stands for, which
    /// holds `value` now.
    EditVariable {
        parent: i64,
        name: String,
        value: String,
    },
    /// Watch an expression.
    AddWatch(String),
    /// Stop watching the expression at this position.
    RemoveWatch(usize),
    /// Show a place in a file; lines and columns count from one.
    Open(Place),
    /// Take the breakpoint away.
    RemoveBreakpoint { path: PathBuf, line: usize },
    /// Turn the breakpoint on or off.
    EnableBreakpoint {
        path: PathBuf,
        line: usize,
        enabled: bool,
    },
    /// Turn a kind of exception, which the adapter names, on or off.
    ToggleException(String),
    /// Take every breakpoint away.
    RemoveAllBreakpoints,
    /// Turn every breakpoint on or off.
    EnableAllBreakpoints(bool),
}

/// The parts of the view that fold away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
enum Section {
    Variables,
    Watch,
    CallStack,
    Breakpoints,
}

/// A breakpoint, as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BreakpointRow {
    pub path: PathBuf,
    pub line: usize,
    pub enabled: bool,
    pub kind: vireo_dap::Kind,
    pub verification: vireo_dap::Verification,
    /// The condition, hit count or message, as one line.
    pub detail: Option<String>,
}

impl BreakpointRow {
    /// The rows for `breakpoints`, by file and line.
    pub(crate) fn of(breakpoints: &Breakpoints) -> Vec<Self> {
        breakpoints
            .all()
            .map(|(path, entry)| {
                let breakpoint = &entry.breakpoint;
                let detail = match (
                    &breakpoint.log_message,
                    &breakpoint.condition,
                    &breakpoint.hit_condition,
                ) {
                    (Some(message), ..) => Some(format!("log: {message}")),
                    (None, Some(condition), Some(hits)) => Some(format!("{condition}, hit {hits}")),
                    (None, Some(condition), None) => Some(condition.clone()),
                    (None, None, Some(hits)) => Some(format!("hit {hits}")),
                    (None, None, None) => None,
                };
                Self {
                    path: path.to_path_buf(),
                    line: breakpoint.line,
                    enabled: breakpoint.enabled,
                    kind: breakpoint.kind(),
                    verification: entry.verification.clone(),
                    detail,
                }
            })
            .collect()
    }
}

/// A kind of exception the program can stop on, as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExceptionRow {
    /// What the adapter calls it.
    pub filter: String,
    pub label: String,
    pub enabled: bool,
}

pub(crate) struct DebugPanel {
    phase: Phase,
    /// Why the program is stopped, or what the session is doing.
    status: Option<String>,
    /// The name of the configuration chosen.
    config: Option<String>,
    root: Option<PathBuf>,
    variables: Variables,
    /// The programs of the session, when it has more than one.
    targets: Vec<TargetRow>,
    focused_target: u64,
    /// Whether the adapter can change the value of a variable.
    can_edit: bool,
    threads: Vec<ThreadInfo>,
    selected_thread: Option<i64>,
    selected_frame: Option<i64>,
    watches: Vec<Watch>,
    watch_input: Entity<InputState>,
    adding_watch: bool,
    breakpoints: Vec<BreakpointRow>,
    exceptions: Vec<ExceptionRow>,
    folded: HashSet<Section>,
    /// How far the sections are scrolled.
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
    _watch_input_events: Subscription,
}

impl EventEmitter<DebugEvent> for DebugPanel {}

impl Focusable for DebugPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl DebugPanel {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let watch_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Expression to watch"));
        let events = cx.subscribe_in(
            &watch_input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.commit_watch(window, cx),
                InputEvent::Blur if input.read(cx).value().is_empty() => {
                    this.adding_watch = false;
                    cx.notify();
                }
                _ => {}
            },
        );
        Self {
            phase: Phase::Idle,
            status: None,
            config: None,
            root: None,
            variables: Variables::default(),
            targets: Vec::new(),
            focused_target: 0,
            can_edit: false,
            threads: Vec::new(),
            selected_thread: None,
            selected_frame: None,
            watches: Vec::new(),
            watch_input,
            adding_watch: false,
            breakpoints: Vec::new(),
            exceptions: Vec::new(),
            folded: HashSet::new(),
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _watch_input_events: events,
        }
    }

    /// Shows the session as being in `phase`, for `status` when it says why.
    pub(crate) fn set_phase(
        &mut self,
        phase: Phase,
        status: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.phase = phase;
        self.status = status;
        if phase != Phase::Stopped {
            self.clear_stack();
        }
        if phase == Phase::Idle {
            for watch in &mut self.watches {
                watch.value = Watched::Unknown;
            }
        }
        cx.notify();
    }

    /// The folder the view is about, and its breakpoints.
    pub(crate) fn set_root(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.root = root;
        cx.notify();
    }

    /// The name of the configuration that starting uses.
    pub(crate) fn set_config(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.config = name;
        cx.notify();
    }

    /// The programs of the session, and which is looked at.
    pub(crate) fn set_targets(
        &mut self,
        rows: Vec<TargetRow>,
        focused: u64,
        cx: &mut Context<Self>,
    ) {
        self.targets = rows;
        self.focused_target = focused;
        cx.notify();
    }

    /// Whether the value of a variable can be changed.
    pub(crate) fn set_can_edit(&mut self, can_edit: bool, cx: &mut Context<Self>) {
        if self.can_edit != can_edit {
            self.can_edit = can_edit;
            cx.notify();
        }
    }

    pub(crate) fn set_exceptions(&mut self, rows: Vec<ExceptionRow>, cx: &mut Context<Self>) {
        self.exceptions = rows;
        cx.notify();
    }

    /// Words the status line anew, while the program is stopped.
    pub(crate) fn set_status(&mut self, status: String, cx: &mut Context<Self>) {
        if self.phase == Phase::Stopped {
            self.status = Some(status);
            cx.notify();
        }
    }

    pub(crate) fn set_breakpoints(&mut self, rows: Vec<BreakpointRow>, cx: &mut Context<Self>) {
        self.breakpoints = rows;
        cx.notify();
    }

    /// The program stopped, or another thread or frame was chosen: shows `threads` with
    /// `thread` and `frame` selected.
    pub(crate) fn set_stack(
        &mut self,
        threads: Vec<ThreadInfo>,
        thread: Option<i64>,
        frame: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        self.threads = threads;
        self.selected_thread = thread;
        self.selected_frame = frame;
        cx.notify();
    }

    /// The program runs on: what it showed is out of date.
    fn clear_stack(&mut self) {
        self.threads.clear();
        self.selected_thread = None;
        self.selected_frame = None;
        self.variables.reset();
    }

    /// Takes the scopes of the frame looked at, and asks for what they hold.
    pub(crate) fn set_scopes(&mut self, scopes: Vec<ScopeInfo>, cx: &mut Context<Self>) {
        self.variables.reset();
        self.variables.set_scopes(scopes);
        self.fetch_missing(cx);
        cx.notify();
    }

    /// Takes the variables `reference` stands for.
    pub(crate) fn set_variables(
        &mut self,
        reference: i64,
        variables: Option<Vec<Variable>>,
        cx: &mut Context<Self>,
    ) {
        match variables {
            Some(variables) => self.variables.set(reference, variables),
            None => self.variables.failed(reference),
        }
        self.fetch_missing(cx);
        cx.notify();
    }

    /// Asks for the variables that are open and not read.
    fn fetch_missing(&mut self, cx: &mut Context<Self>) {
        for reference in self.variables.missing() {
            cx.emit(DebugEvent::Variables(reference));
        }
    }

    fn toggle_row(&mut self, key: &str, cx: &mut Context<Self>) {
        self.variables.toggle(key);
        self.fetch_missing(cx);
        cx.notify();
    }

    /// What the watched expressions are worth now.
    pub(crate) fn watches(&self) -> &[Watch] {
        &self.watches
    }

    pub(crate) fn set_watch_value(&mut self, index: usize, value: Watched, cx: &mut Context<Self>) {
        if let Some(watch) = self.watches.get_mut(index) {
            watch.value = value;
            cx.notify();
        }
    }

    pub(crate) fn add_watch(&mut self, expression: String, cx: &mut Context<Self>) {
        if self
            .watches
            .iter()
            .any(|watch| watch.expression == expression)
        {
            return;
        }
        let value = if self.phase == Phase::Stopped {
            Watched::Pending
        } else {
            Watched::Unknown
        };
        self.watches.push(Watch { expression, value });
        cx.notify();
    }

    pub(crate) fn remove_watch(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.watches.len() {
            self.watches.remove(index);
            cx.notify();
        }
    }

    fn remove_all_watches(&mut self, cx: &mut Context<Self>) {
        self.watches.clear();
        cx.notify();
    }

    /// Opens the box that takes a new expression to watch.
    pub(crate) fn begin_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.folded.remove(&Section::Watch);
        self.adding_watch = true;
        let handle = self.watch_input.focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    fn commit_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.watch_input.read(cx).value().trim().to_owned();
        self.watch_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.adding_watch = false;
        if !text.is_empty() {
            cx.emit(DebugEvent::AddWatch(text));
        }
        cx.notify();
    }

    fn toggle_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if !self.folded.remove(&section) {
            self.folded.insert(section);
        }
        cx.notify();
    }

    fn is_open(&self, section: Section) -> bool {
        !self.folded.contains(&section)
    }
}

impl Render for DebugPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex()
            .track_focus(&self.focus_handle)
            .size_full()
            .text_size(zoomed(13.0))
            .text_color(theme.sidebar_foreground)
            .child(self.render_launch(cx))
            .child(
                scrolled(
                    v_flex()
                        .id("debug-sections")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .px_1()
                        .pb_2()
                        .child(self.render_variables(cx))
                        .child(self.render_watch(cx))
                        .child(self.render_call_stack(cx))
                        .child(self.render_breakpoints(cx)),
                    &self.scroll,
                )
                .flex_1(),
            )
    }
}

impl DebugPanel {
    /// The block at the top: what the session is doing, the configuration, and the buttons
    /// that start and stop it.
    fn render_launch(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let active = self.phase.is_active();
        let start = if active {
            Button::new("debug-stop", "Stop")
                .kind(ButtonKind::Danger)
                .icon(IconName::Square)
                .tooltip("Stop Debugging")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(DebugEvent::Stop)))
        } else {
            Button::new("debug-start", "Start Debugging")
                .kind(ButtonKind::Primary)
                .icon(IconName::Play)
                .disabled(self.root.is_none())
                .tooltip("Start Debugging")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(DebugEvent::Start)))
        };
        let config = self
            .config
            .clone()
            .unwrap_or_else(|| "No launch configuration".to_owned());
        let edit_launch = IconButton::new("debug-edit-launch", IconName::Settings)
            .size(FieldSize::Small)
            .disabled(self.root.is_none())
            .tooltip("Open launch.json")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DebugEvent::EditLaunch)));
        let add_launch = IconButton::new("debug-add-launch", IconName::Plus)
            .size(FieldSize::Small)
            .disabled(active || self.root.is_none())
            .tooltip("Add Launch Configuration")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DebugEvent::AddLaunch)));
        v_flex()
            .mx_3()
            .mt_2()
            .mb_1()
            .gap_1p5()
            .child(self.render_status(&theme, [add_launch, edit_launch]))
            .child(
                Button::new("debug-config", config)
                    .kind(ButtonKind::Secondary)
                    .icon(IconName::Bug)
                    .size(FieldSize::Small)
                    .disabled(active || self.root.is_none())
                    .tooltip("Choose the Launch Configuration")
                    .full_width()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DebugEvent::PickConfig))),
            )
            .child(start.size(FieldSize::Small).full_width())
            .into_any_element()
    }

    /// The line that says what the session is doing, with the button that opens the launch file.
    fn render_status(&self, theme: &Theme, launch: [IconButton; 2]) -> impl IntoElement + use<> {
        let (color, text) = match self.phase {
            Phase::Idle => (theme.muted_foreground, "Ready".to_owned()),
            Phase::Starting => (theme.primary, "Starting\u{2026}".to_owned()),
            Phase::Running => (theme.success, "Running".to_owned()),
            Phase::Stopped => (
                theme.warning,
                self.status.clone().unwrap_or_else(|| "Paused".to_owned()),
            ),
        };
        h_flex()
            .px_0p5()
            .gap_1p5()
            .items_center()
            .text_size(zoomed(12.0))
            .child(
                div()
                    .size(zoomed(8.0))
                    .flex_none()
                    .rounded_full()
                    .bg(color)
                    .when(self.phase == Phase::Idle, |dot| {
                        dot.bg(color.opacity(0.0)).border_1().border_color(color)
                    }),
            )
            .child(
                // What an exception says may need a second line.
                div()
                    .flex_1()
                    .min_w_0()
                    .line_clamp(2)
                    .font_weight(FontWeight::MEDIUM)
                    .child(text),
            )
            .children(launch)
    }
}

/// The note that stands where a section has nothing to list.
fn note(theme: &Theme, text: &str) -> impl IntoElement + use<> {
    div()
        .px_3()
        .py_1()
        .text_size(zoomed(12.0))
        .text_color(theme.muted_foreground)
        .child(text.to_owned())
}

/// The text field of the box that takes a new watch.
fn watch_field(input: &Entity<InputState>) -> impl IntoElement + use<> {
    TextField::new("debug-watch-input", input).size(FieldSize::Small)
}
