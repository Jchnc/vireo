//! The Run and Debug view in the sidebar: the launch configuration and the button that
//! starts it, and while the program is debugged its variables, the expressions watched, its
//! call stacks and the breakpoints.
//!
//! The panel owns what is known of the session ([`crate::debug::model`]) and draws it; asking
//! the adapter is up to the workspace, which the panel tells through [`DebugEvent`] and which
//! answers by filling the panel in.

use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use vireo_dap::Breakpoints;
use vireo_dap::protocol::{SetVariableBody, Variable};
use vireo_ui::form::{Button, ButtonKind, ChoiceField, FieldSize, IconButton, TextField};
// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Theme, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, actions, canvas, div,
};
use vireo_ui::scrolled;
use vireo_ui::sidebar::{EmptyNote, SummaryLine, controls, toolbar};
use vireo_ui::tip::Tip;
use vireo_ui::zoom::zoomed;

use crate::debug::model::{
    EditSeed, Phase, Place, Row, ScopeInfo, TargetRow, ThreadInfo, Variables, Watch, Watched,
    is_group,
};

mod fit;
mod sections;

/// How wide the panel is taken to be before it was drawn: wide enough for every row to show all it
/// has.
const VIEW_UNKNOWN: f32 = 10_000.0;

/// The context of the panel for key bindings.
const KEY_CONTEXT: &str = "DebugPanel";

/// How long the words of a refusal stay under the variable, unless something else is done
/// first.
const REFUSAL_SHOWN: Duration = Duration::from_secs(6);

/// The context of the panel while the value of a variable is being typed.
const EDIT_CONTEXT: &str = "DebugPanelEdit";

actions!(debug_panel, [EditValue, CancelValueEdit]);

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("f2", EditValue, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", CancelValueEdit, Some(EDIT_CONTEXT)),
    ]);
}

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
    /// Read the watched expressions again, one of which was reworded.
    ReadWatches,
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

impl Section {
    const ALL: [Self; 4] = [
        Self::Variables,
        Self::Watch,
        Self::CallStack,
        Self::Breakpoints,
    ];

    /// The name the sections folded away are kept by.
    fn name(self) -> &'static str {
        match self {
            Self::Variables => "variables",
            Self::Watch => "watch",
            Self::CallStack => "call-stack",
            Self::Breakpoints => "breakpoints",
        }
    }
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

/// The value of a variable that is being typed.
struct ValueEdit {
    /// The key of the row, which is the variable's place in the tree.
    key: String,
    /// What holds the variable, and its name, which `setVariable` takes.
    parent: i64,
    name: String,
}

pub(crate) struct DebugPanel {
    phase: Phase,
    /// Why the program is stopped, or what the session is doing.
    status: Option<String>,
    /// The name of the configuration chosen.
    config: Option<String>,
    root: Option<PathBuf>,
    variables: Variables,
    /// The variable that was clicked last, which the keys act on.
    selected_variable: Option<String>,
    /// The variable whose value is being typed, in the box of its row.
    editing: Option<ValueEdit>,
    value_input: Entity<InputState>,
    /// Why the adapter refused to change the variable with this key, which is said under it.
    refused: Option<(String, String)>,
    /// Takes the words of the refusal away after a while.
    refusal_timer: Option<Task<()>>,
    /// The programs of the session, when it has more than one.
    targets: Vec<TargetRow>,
    focused_target: u64,
    /// Whether the adapter can change the value of a variable.
    can_edit: bool,
    threads: Vec<ThreadInfo>,
    selected_thread: Option<i64>,
    selected_frame: Option<i64>,
    /// The runs of frames of libraries that are open, by the id of their first frame.
    open_runs: HashSet<i64>,
    watches: Vec<Watch>,
    /// The watch that was clicked last, or added, which the keys act on.
    selected_watch: Option<usize>,
    /// The watch whose expression is being typed, in the box that takes its place; a new
    /// watch has none.
    editing_watch: Option<usize>,
    watch_input: Entity<InputState>,
    adding_watch: bool,
    breakpoints: Vec<BreakpointRow>,
    exceptions: Vec<ExceptionRow>,
    folded: HashSet<Section>,
    /// How far the sections are scrolled.
    scroll: ScrollHandle,
    /// How wide the panel was drawn, in pixels, which what its rows show depends on.
    view: Rc<Cell<f32>>,
    focus_handle: FocusHandle,
    _watch_input_events: Subscription,
    _value_input_events: Subscription,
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
                InputEvent::Blur
                    if this.editing_watch.is_some() || input.read(cx).value().is_empty() =>
                {
                    this.adding_watch = false;
                    this.editing_watch = None;
                    cx.notify();
                }
                _ => {}
            },
        );
        let value_input = cx.new(|cx| InputState::new(window, cx));
        let value_events = cx.subscribe_in(
            &value_input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.commit_edit(window, cx),
                InputEvent::Blur => this.end_edit(None, cx),
                _ => {}
            },
        );
        Self {
            phase: Phase::Idle,
            status: None,
            config: None,
            root: None,
            variables: Variables::default(),
            selected_variable: None,
            editing: None,
            value_input,
            refused: None,
            refusal_timer: None,
            targets: Vec::new(),
            focused_target: 0,
            can_edit: false,
            threads: Vec::new(),
            selected_thread: None,
            selected_frame: None,
            open_runs: HashSet::new(),
            watches: Vec::new(),
            selected_watch: None,
            editing_watch: None,
            watch_input,
            adding_watch: false,
            breakpoints: Vec::new(),
            exceptions: Vec::new(),
            folded: HashSet::new(),
            scroll: ScrollHandle::new(),
            view: Rc::new(Cell::new(VIEW_UNKNOWN)),
            focus_handle: cx.focus_handle(),
            _watch_input_events: events,
            _value_input_events: value_events,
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
        self.editing = None;
        self.refused = None;
        self.threads.clear();
        self.selected_thread = None;
        self.selected_frame = None;
        self.open_runs.clear();
        self.variables.reset();
    }

    /// Takes the scopes of the frame looked at, and asks for what they hold.
    pub(crate) fn set_scopes(&mut self, scopes: Vec<ScopeInfo>, cx: &mut Context<Self>) {
        self.variables.reset();
        self.end_edit(None, cx);
        self.refused = None;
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

    /// The adapter changed the variable `name` of `parent`, and says it is `body` now: it shows
    /// that, and what else is shown is read again, which the change may have changed.
    pub(crate) fn variable_changed(
        &mut self,
        parent: i64,
        name: &str,
        body: SetVariableBody,
        cx: &mut Context<Self>,
    ) {
        self.refused = None;
        self.variables.change(parent, name, body);
        for reference in self.variables.reread() {
            cx.emit(DebugEvent::Variables(reference));
        }
        cx.notify();
    }

    /// The adapter refused to change the variable `name` of `parent`, for `reason`, which is
    /// said under it. Whether the variable is in view to say it.
    pub(crate) fn change_refused(
        &mut self,
        parent: i64,
        name: &str,
        reason: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = self
            .is_open(Section::Variables)
            .then(|| {
                self.variables.rows().into_iter().find_map(|row| match row {
                    Row::Variable {
                        key,
                        parent: holder,
                        variable,
                        ..
                    } if holder == parent && variable.name == name => Some(key),
                    _ => None,
                })
            })
            .flatten();
        let found = key.is_some();
        self.refused = key.map(|key| (key, reason));
        // Said for a while, and not for as long as the view is open.
        self.refusal_timer = found.then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(REFUSAL_SHOWN).await;
                let _ = this.update(cx, |this, cx| {
                    this.refused = None;
                    cx.notify();
                });
            })
        });
        cx.notify();
        found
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

    /// A variable was clicked: it is the one the keys act on. A second click types its value.
    fn click_variable(
        &mut self,
        key: &str,
        expandable: bool,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.selected_variable = Some(key.to_owned());
        self.selected_watch = None;
        self.refused = None;
        match clicks {
            1 if expandable => self.toggle_row(key, cx),
            // The first click opened or closed it, which the second takes back.
            2 => {
                if expandable {
                    self.variables.toggle(key);
                }
                self.begin_edit(key, window, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    /// F2: types the value of the variable, or the expression of the watch, that was chosen
    /// last.
    fn edit_value(&mut self, _: &EditValue, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.selected_watch {
            self.begin_watch_edit(at, window, cx);
        } else if let Some(key) = self.selected_variable.clone() {
            self.begin_edit(&key, window, cx);
        }
    }

    fn cancel_value_edit(
        &mut self,
        _: &CancelValueEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_edit(Some(window), cx);
    }

    /// Opens the box in the row of the variable `key`, which starts as its value says. Nothing
    /// opens for a variable that has no value to change.
    pub(crate) fn begin_edit(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_edit || self.phase != Phase::Stopped {
            return;
        }
        let found = self.variables.rows().into_iter().find_map(|row| match row {
            Row::Variable {
                key: row_key,
                variable,
                parent,
                ..
            } if row_key == key && !is_group(&variable) => Some((parent, variable)),
            _ => None,
        });
        let Some((parent, variable)) = found else {
            return;
        };
        let seed = EditSeed::of(&variable);
        self.refused = None;
        self.selected_variable = Some(key.to_owned());
        self.editing = Some(ValueEdit {
            key: key.to_owned(),
            parent,
            name: variable.name,
        });
        self.value_input.update(cx, |input, cx| {
            input.set_placeholder(seed.hint, window, cx);
            input.set_value(seed.text, window, cx);
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Takes what was typed as the new value, when it is anything.
    fn commit_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.value_input.read(cx).value().trim().to_owned();
        let Some(edit) = self.editing.take() else {
            return;
        };
        window.focus(&self.focus_handle, cx);
        if !text.is_empty() {
            cx.emit(DebugEvent::EditVariable {
                parent: edit.parent,
                name: edit.name,
                value: text,
            });
        }
        cx.notify();
    }

    /// Closes the box without changing anything. With a `window` the keys come back to the tree.
    fn end_edit(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if self.editing.take().is_none() {
            return;
        }
        if let Some(window) = window {
            window.focus(&self.focus_handle, cx);
        }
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
        if let Some(at) = self
            .watches
            .iter()
            .position(|watch| watch.expression == expression)
        {
            self.selected_watch = Some(at);
            self.selected_variable = None;
            cx.notify();
            return;
        }
        let value = if self.phase == Phase::Stopped {
            Watched::Pending
        } else {
            Watched::Unknown
        };
        self.watches.push(Watch { expression, value });
        // The one just added is the one the keys act on, which F2 words anew.
        self.selected_watch = Some(self.watches.len() - 1);
        self.selected_variable = None;
        cx.notify();
    }

    pub(crate) fn remove_watch(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.watches.len() {
            self.watches.remove(index);
            self.selected_watch = match self.selected_watch {
                Some(at) if at == index => None,
                Some(at) if at > index => Some(at - 1),
                other => other,
            };
            cx.notify();
        }
    }

    fn remove_all_watches(&mut self, cx: &mut Context<Self>) {
        self.watches.clear();
        self.selected_watch = None;
        cx.notify();
    }

    /// Opens the box that takes a new expression to watch.
    pub(crate) fn begin_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.folded.remove(&Section::Watch);
        self.adding_watch = true;
        self.editing_watch = None;
        let handle = self.watch_input.focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    /// Opens the box in the row of the watch at `at`, which starts as the expression says.
    fn begin_watch_edit(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(watch) = self.watches.get(at) else {
            return;
        };
        let expression = watch.expression.clone();
        self.selected_watch = Some(at);
        self.editing_watch = Some(at);
        self.adding_watch = true;
        self.watch_input.update(cx, |input, cx| {
            input.set_value(expression, window, cx);
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// A watch was clicked: it is the one the keys act on. A second click types its expression.
    fn click_watch(
        &mut self,
        at: usize,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.selected_watch = Some(at);
        self.selected_variable = None;
        if clicks == 2 {
            self.begin_watch_edit(at, window, cx);
        }
        cx.notify();
    }

    /// Takes what was typed in the box of the watches: a new expression, or the words of one
    /// that was changed, when it is anything. The keys come back to the panel, which they
    /// would not otherwise: the box is gone, and F2 would find nothing to act on.
    fn commit_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.watch_input.read(cx).value().trim().to_owned();
        self.watch_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        let editing = self.editing_watch.take();
        self.adding_watch = false;
        window.focus(&self.focus_handle, cx);
        if !text.is_empty() {
            match editing {
                Some(at) => self.reword_watch(at, text, cx),
                None => cx.emit(DebugEvent::AddWatch(text)),
            }
        }
        cx.notify();
    }

    /// Watches `expression` in place of the one at `at`, and has it read.
    fn reword_watch(&mut self, at: usize, expression: String, cx: &mut Context<Self>) {
        let unchanged = self
            .watches
            .get(at)
            .is_none_or(|watch| watch.expression == expression);
        let taken = self
            .watches
            .iter()
            .any(|watch| watch.expression == expression);
        if unchanged || taken {
            return;
        }
        let value = if self.phase == Phase::Stopped {
            Watched::Pending
        } else {
            Watched::Unknown
        };
        self.watches[at] = Watch { expression, value };
        cx.emit(DebugEvent::ReadWatches);
    }

    /// The names of the sections folded away, in order.
    pub(crate) fn folded_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.folded.iter().map(|s| s.name().to_owned()).collect();
        names.sort_unstable();
        names
    }

    /// Folds away the sections `names` name, and unfolds the others.
    pub(crate) fn fold_names(&mut self, names: &[String], cx: &mut Context<Self>) {
        self.folded = Section::ALL
            .into_iter()
            .filter(|section| names.iter().any(|name| name == section.name()))
            .collect();
        cx.notify();
    }

    /// Opens or folds the run of frames of libraries `run`.
    fn toggle_run(&mut self, run: i64, cx: &mut Context<Self>) {
        if !self.open_runs.remove(&run) {
            self.open_runs.insert(run);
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex()
            .key_context(if self.editing.is_some() {
                EDIT_CONTEXT
            } else {
                KEY_CONTEXT
            })
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::edit_value))
            .on_action(cx.listener(Self::cancel_value_edit))
            .relative()
            .size_full()
            .text_size(zoomed(13.0))
            .text_color(theme.sidebar_foreground)
            .child(self.measure_view(cx))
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
                        .child(self.render_variables(window, cx))
                        .child(self.render_watch(window, cx))
                        .child(self.render_call_stack(cx))
                        .child(self.render_breakpoints(cx)),
                    &self.scroll,
                )
                .flex_1(),
            )
    }
}

impl DebugPanel {
    /// Measures the panel as it is drawn, and draws again when its width has changed, as what
    /// its rows have room for depends on it.
    fn measure_view(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (view, panel) = (Rc::clone(&self.view), cx.entity().downgrade());
        canvas(
            |_, _, _| (),
            move |bounds, (), _, cx| {
                let now = bounds.size.width.as_f32();
                if (view.get() - now).abs() > 0.5 {
                    view.set(now);
                    let panel = panel.clone();
                    cx.defer(move |cx| {
                        let _ = panel.update(cx, |_, cx| cx.notify());
                    });
                }
            },
        )
        .absolute()
        .size_full()
    }

    /// The block at the top: the launch configuration and the button that starts or stops the
    /// session in one row, and under it, subtly, what the session is doing.
    fn render_launch(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let active = self.phase.is_active();
        let start = if active {
            Button::new("debug-stop", "")
                .kind(ButtonKind::Danger)
                .icon(IconName::Square)
                .tooltip("Stop Debugging")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(DebugEvent::Stop)))
        } else {
            Button::new("debug-start", "")
                .kind(ButtonKind::Primary)
                .icon(IconName::Play)
                .disabled(self.root.is_none())
                .tooltip("Start Debugging")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(DebugEvent::Start)))
        };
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
        let picker = self.render_picker(active, cx);
        controls()
            .child(toolbar().child(picker).child(start.size(FieldSize::Small)))
            .child(self.render_status(&theme, [add_launch, edit_launch]))
            .into_any_element()
    }

    /// The launch configuration chosen, which a click changes.
    fn render_picker(&self, active: bool, cx: &mut Context<Self>) -> AnyElement {
        ChoiceField::new("debug-config", self.config.clone())
            .icon(IconName::Bug)
            .placeholder("No configuration")
            .disabled(active || self.root.is_none())
            .tooltip(Tip::new("Choose the Launch Configuration"))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DebugEvent::PickConfig)))
            .into_any_element()
    }

    /// The line that says what the session is doing, quietly, with the buttons that add a
    /// configuration and open the launch file at its end.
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
        // What an exception says may need a second line.
        SummaryLine::new(text)
            .lead(
                div()
                    .size(zoomed(7.0))
                    .rounded_full()
                    .bg(color)
                    .when(self.phase == Phase::Idle, |dot| {
                        dot.bg(color.opacity(0.0)).border_1().border_color(color)
                    }),
            )
            .lines(2)
            .actions(launch)
    }
}

/// The note that stands where a section has nothing to list.
fn note(text: &'static str) -> EmptyNote {
    EmptyNote::new(text)
}

/// The text field of the box that takes a new watch.
fn watch_field(input: &Entity<InputState>) -> impl IntoElement + use<> {
    TextField::new("debug-watch-input", input).size(FieldSize::Small)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sections_have_names_of_their_own_to_be_folded_by() {
        let names: HashSet<&str> = Section::ALL.iter().map(|section| section.name()).collect();
        assert_eq!(names.len(), Section::ALL.len());
    }
}
