//! A session that runs: what the adapter reports, the commands that move the program, and
//! what is read of it while it is stopped.
//!
//! A session is one or more connections to the adapter, its targets. The first is the one it
//! began with. An adapter may ask for more, with `startDebugging`, as js-debug does for each
//! program it starts; each is a program with threads of its own, which stops and runs by
//! itself. One target is looked at: the panel, the toolbar, the editors and the commands are
//! about it, and it is the one that stops last unless another is being looked at in a stop.

use std::path::{Path, PathBuf};

use futures::StreamExt as _;
use serde_json::Value;
use vireo_dap::protocol::{
    Breakpoint as Placed, Capabilities, Continue, Evaluate, EvaluateArguments, ExceptionInfo,
    ExceptionInfoBody, Next, Pause, Restart, RestartArguments, Scopes, ScopesArguments,
    SetVariable, SetVariableArguments, StackTrace, StackTraceArguments, StartDebuggingArguments,
    StepIn, StepOut, StoppedEvent, ThreadArguments, Threads, Variables, VariablesArguments,
};
use vireo_dap::session::{self, Plan, Started};
use vireo_dap::{Breakpoints, Client, DapError, Event, Events};
use vireo_editor_view::{EditorView, ExecutionMark};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Entity, Task, Window};
use vireo_ui::toast::Toast;

use crate::actions::{PauseDebugging, StepInto, StepOut as StepOutAction, StepOver};
use crate::debug::expression::expression_at;
use crate::debug::model::{
    Change, FrameInfo, Phase, Place, ScopeInfo, TargetRow, ThreadInfo, Watched, focus_after,
};
use vireo_extensions::{DebugEvent, StopLocation};

use crate::debug_console::Tone;
use crate::debug_panel::ExceptionRow;
use crate::workspace::Workspace;
use crate::workspace::debug::reporting;

/// How many frames of a call stack are read.
const STACK_LEVELS: usize = 64;

/// The target a session begins with, which ends the session when it does.
const FIRST: u64 = 0;

/// How long a session whose program ended is kept for the last lines the program printed, which
/// an adapter can pass on after it said the program ended.
const TEST_OUTPUT_SETTLE: std::time::Duration = std::time::Duration::from_millis(250);

/// The line the program is stopped on, in the frame looked at.
struct Execution {
    path: PathBuf,
    /// From zero, as the editors count.
    line: usize,
    /// Whether the frame is the one that stopped.
    current: bool,
}

/// `event`, a stop of the program, with where it is.
fn with_location(mut event: DebugEvent, place: Option<&Place>) -> DebugEvent {
    if let DebugEvent::Stopped { location, .. } = &mut event {
        *location = place.map(|place| StopLocation {
            file: place.path.display().to_string(),
            line: u32::try_from(place.line).unwrap_or(0),
            column: u32::try_from(place.column).unwrap_or(0),
        });
    }
    event
}

/// Names one target of the session that goes on. Ids are not used again, so what is asked of a
/// target that ended is answered to nobody.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::workspace) struct At {
    pub session: u64,
    pub target: u64,
}

/// A connection to the adapter that is to be a target of a session, and how it begins.
pub(super) struct Opened {
    /// What the call stack calls it.
    pub name: String,
    pub connected: (Client, Events),
    /// What starts the program.
    pub plan: Plan,
    /// What has to live as long as the target, besides what reads it.
    pub tasks: Vec<Task<()>>,
}

/// One connection to the adapter: the program it debugs, and what is known of it.
pub(in crate::workspace) struct Target {
    id: u64,
    /// What the call stack calls it.
    name: String,
    client: Client,
    /// Whether the program was joined rather than started, which stopping leaves running.
    attach: bool,
    phase: Phase,
    /// Why the program is stopped, when it is.
    status: Option<String>,
    /// Counts the stops and the times the program went on, so that an answer that comes
    /// after the program moved is known to be out of date.
    epoch: u64,
    thread: Option<i64>,
    frame: Option<i64>,
    threads: Vec<ThreadInfo>,
    execution: Option<Execution>,
    /// The stop the extension that owns the session is yet to be told of, which waits for the
    /// stack so that it can say where the program is.
    stopped: Option<DebugEvent>,
    /// What reads the events and the handshake; they end with the target.
    _tasks: Vec<Task<()>>,
}

impl Drop for Target {
    fn drop(&mut self) {
        // The adapter is asked to leave, and is killed a moment later if it does not.
        self.client.close(!self.attach);
    }
}

/// One debugging session: what it started with, and its targets.
pub(in crate::workspace) struct Session {
    id: u64,
    /// What the adapter is called, for the targets it asks for.
    adapter_id: String,
    /// The id of the extension whose debugger it is, when it is one an extension declared. It
    /// hears what goes on in the session.
    extension: Option<String>,
    /// What the first target was launched or attached with, which a restart sends again.
    arguments: Value,
    /// The kinds of exceptions the program stops on, as chosen; what the adapter has on by
    /// default until then.
    exception_filters: Option<Vec<String>>,
    /// The first target, and then those that were asked for, the oldest first.
    targets: Vec<Target>,
    /// The id of the target looked at.
    focus: u64,
    next_target: u64,
    /// The sessions of the terminal that run what the adapter asked to be run.
    pub(super) terminals: Vec<u64>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // The programs the adapter asked for go before the one it began with.
        while self.targets.pop().is_some() {}
    }
}

impl Session {
    /// The id of the extension whose debugger the session is of, when it is one.
    pub(super) fn owner(&self) -> Option<&str> {
        self.extension.as_deref()
    }

    /// How far the target looked at has come.
    pub(in crate::workspace) fn phase(&self) -> Phase {
        self.focused()
            .map_or(Phase::Starting, |target| target.phase)
    }

    fn target(&self, id: u64) -> Option<&Target> {
        self.targets.iter().find(|target| target.id == id)
    }

    fn target_mut(&mut self, id: u64) -> Option<&mut Target> {
        self.targets.iter_mut().find(|target| target.id == id)
    }

    fn focused(&self) -> Option<&Target> {
        self.target(self.focus)
    }

    /// The ids and phases of the targets, the oldest first.
    fn phases(&self) -> Vec<(u64, Phase)> {
        self.targets
            .iter()
            .map(|target| (target.id, target.phase))
            .collect()
    }

    /// Looks at the target that is to be, now that `change` happened.
    fn refocus(&mut self, change: Change) {
        self.focus = focus_after(&self.phases(), self.focus, change);
    }

    /// What starts the target that `request` asks for: the same adapter, the breakpoints and the
    /// exceptions as they are now.
    pub(super) fn child_plan(
        &self,
        request: &StartDebuggingArguments,
        breakpoints: Breakpoints,
    ) -> Plan {
        Plan {
            adapter_id: self.adapter_id.clone(),
            arguments: request.configuration.clone(),
            attach: request.attach(),
            breakpoints,
            exception_filters: self.exception_filters.clone(),
        }
    }

    fn rows(&self) -> Vec<TargetRow> {
        self.targets
            .iter()
            .map(|target| TargetRow {
                id: target.id,
                name: target.name.clone(),
                phase: target.phase,
            })
            .collect()
    }
}

impl Workspace {
    // --- The session and its targets -------------------------------------

    /// Takes over a connected adapter: starts reading its events and walks through the
    /// handshake.
    pub(super) fn attach_session(
        &mut self,
        id: u64,
        connected: (Client, Events),
        plan: Plan,
        log: Task<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = plan
            .arguments
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Debug session")
            .to_owned();
        let extension = crate::extensions::debugger_owner(&plan.adapter_id, cx);
        if let Some(owner) = &extension {
            crate::extensions::debug_event(
                owner,
                DebugEvent::Started {
                    kind: plan.adapter_id.clone(),
                    name: name.clone(),
                    attach: plan.attach,
                },
                cx,
            );
        }
        self.debug.session = Some(Session {
            id,
            adapter_id: plan.adapter_id.clone(),
            extension,
            arguments: plan.arguments.clone(),
            exception_filters: plan.exception_filters.clone(),
            targets: Vec::new(),
            focus: FIRST,
            next_target: FIRST,
            terminals: Vec::new(),
        });
        let opened = Opened {
            name,
            connected,
            plan,
            tasks: vec![log],
        };
        self.start_target(id, opened, window, cx);
        // Where the output and the state of the session show, without taking the focus.
        self.bottom = Some(crate::bottom_tabs::Tab::DebugConsole);
        self.sidebar.visible = true;
        self.sidebar.view = super::super::sidebar::SidebarView::Debug;
        self.debug_phase(Phase::Starting, None, cx);
    }

    /// Adds a target to the session `session`: reads its events and walks through the handshake
    /// `plan` makes. The target is looked at, unless another is, stopped.
    pub(super) fn start_target(
        &mut self,
        session: u64,
        opened: Opened,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Opened {
            name,
            connected: (client, events),
            plan,
            mut tasks,
        } = opened;
        let attach = plan.attach;
        client.set_attached(attach);
        let listened = self
            .session_mut(session)
            .is_some_and(|session| session.extension.is_some());
        client.forward_custom_events(listened);
        let Some(known) = self.session_mut(session) else {
            client.close(!attach);
            return;
        };
        let target = known.next_target;
        known.next_target += 1;
        let at = At { session, target };
        let mut events = events;
        tasks.push(cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                let kept = this.update_in(cx, |this, window, cx| {
                    this.debug_event(at, event, window, cx);
                });
                if kept.is_err() {
                    break;
                }
            }
        }));
        let starting = client.clone();
        tasks.push(cx.spawn_in(window, async move |this, cx| {
            let started = session::start(&starting, plan).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.debug_started(at, started, window, cx);
            });
        }));
        let Some(known) = self.session_mut(session) else {
            return;
        };
        known.targets.push(Target {
            id: target,
            name,
            client,
            attach,
            phase: Phase::Starting,
            status: None,
            epoch: 0,
            thread: None,
            frame: None,
            threads: Vec::new(),
            execution: None,
            stopped: None,
            _tasks: tasks,
        });
        let before = known.focus;
        known.refocus(Change::Added(target));
        let moved = known.focus != before;
        self.sync_targets(cx);
        if moved {
            self.show_focused(window, cx);
        }
    }

    pub(super) fn session_mut(&mut self, id: u64) -> Option<&mut Session> {
        self.debug
            .session
            .as_mut()
            .filter(|session| session.id == id)
    }

    /// Tells the extension whose debugger the session is of what happened in it.
    fn tell_debug_extension(&self, event: DebugEvent, cx: &Context<Self>) {
        let owner = self
            .debug
            .session
            .as_ref()
            .and_then(|session| session.extension.as_deref());
        if let Some(owner) = owner {
            crate::extensions::debug_event(owner, event, cx);
        }
    }

    /// The frames of the thread that stopped in the session of the extension `extension`, top
    /// first, and the frame that is looked at, when the program is stopped.
    pub(super) fn extension_stack(&self, extension: &str) -> Option<(Vec<FrameInfo>, Option<i64>)> {
        let session = self.debug.session.as_ref()?;
        if session.extension.as_deref() != Some(extension) {
            return None;
        }
        let target = session
            .focused()
            .filter(|target| target.phase == Phase::Stopped)?;
        let thread = target
            .threads
            .iter()
            .find(|thread| Some(thread.id) == target.thread)?;
        Some((thread.frames.clone(), target.frame))
    }

    /// The connection to the adapter of the target that is looked at, when the session is one
    /// of a debugger of the extension `extension`.
    pub(super) fn extension_client(&self, extension: &str) -> Option<Client> {
        let session = self.debug.session.as_ref()?;
        (session.extension.as_deref() == Some(extension))
            .then(|| session.focused().map(|target| target.client.clone()))
            .flatten()
    }

    /// The connection to the adapter of the target `at`, while it is there.
    pub(super) fn client_of(&mut self, at: At) -> Option<Client> {
        self.target_mut(at).map(|target| target.client.clone())
    }

    fn target_mut(&mut self, at: At) -> Option<&mut Target> {
        self.session_mut(at.session)?.target_mut(at.target)
    }

    /// The target that is looked at, and the session it is of.
    pub(super) fn focused_at(&self) -> Option<At> {
        let session = self.debug.session.as_ref()?;
        Some(At {
            session: session.id,
            target: session.focused()?.id,
        })
    }

    fn focused(&self) -> Option<(At, &Target)> {
        let session = self.debug.session.as_ref()?;
        let target = session.focused()?;
        Some((
            At {
                session: session.id,
                target: target.id,
            },
            target,
        ))
    }

    fn focused_mut(&mut self) -> Option<(At, &mut Target)> {
        let session = self.debug.session.as_mut()?;
        let at = At {
            session: session.id,
            target: session.focus,
        };
        Some((at, session.target_mut(at.target)?))
    }

    /// The name of the program the commands are about, when the session has several, which the
    /// toolbar shows.
    pub(super) fn debug_target_name(&self) -> Option<String> {
        let session = self.debug.session.as_ref()?;
        (session.targets.len() > 1)
            .then(|| session.focused().map(|target| target.name.clone()))
            .flatten()
    }

    /// Hands the panel the targets, for the call stack to list.
    fn sync_targets(&mut self, cx: &mut Context<Self>) {
        let (rows, focus) = self
            .debug
            .session
            .as_ref()
            .map_or((Vec::new(), FIRST), |session| {
                (session.rows(), session.focus)
            });
        let can_edit = self.can_set_variable();
        self.debug.panel.update(cx, |panel, cx| {
            panel.set_targets(rows, focus, cx);
            panel.set_can_edit(can_edit, cx);
        });
    }

    /// Shows the target that is looked at: its state, its call stack and its variables, in the
    /// panel and in the editors.
    fn show_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, target)) = self.focused() else {
            return;
        };
        let (phase, status, frame) = (target.phase, target.status.clone(), target.frame);
        self.debug
            .panel
            .update(cx, |panel, cx| panel.set_phase(phase, status, cx));
        self.sync_targets(cx);
        if phase == Phase::Stopped {
            match frame {
                Some(frame) => self.debug_show_frame(frame, window, cx),
                None => self.sync_debug_stack(cx),
            }
        }
        self.sync_breakpoint_marks(cx);
        cx.notify();
    }

    /// Looks at the target `id`, which the user chose in the call stack.
    pub(super) fn debug_select_target(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = &mut self.debug.session else {
            return;
        };
        if session.target(id).is_none() || session.focus == id {
            return;
        }
        session.focus = id;
        self.show_focused(window, cx);
    }

    /// The handshake ended: the program runs, or the adapter refused to start it.
    fn debug_started(
        &mut self,
        at: At,
        started: Result<Started, DapError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.target_mut(at).is_none() {
            return;
        }
        match started {
            Ok(started) => {
                for (path, answers) in &started.placed {
                    self.debug.breakpoints.verify(path, answers);
                }
                self.sync_breakpoint_marks(cx);
                self.sync_debug_panel(cx);
                self.sync_exception_rows(cx);
                if self
                    .target_mut(at)
                    .is_some_and(|target| target.phase == Phase::Starting)
                {
                    self.set_target_phase(at, Phase::Running, None, cx);
                }
            }
            Err(error) => {
                let reason = error.to_string();
                self.debug.console.update(cx, |console, cx| {
                    console.print(&reason, Tone::Failure, cx);
                });
                if at.target == FIRST {
                    self.end_debug_session(false, cx);
                    window.push_notification(
                        Toast::error(reason).title("The debug adapter refused to start"),
                        cx,
                    );
                } else {
                    self.remove_target(at, window, cx);
                    window.push_notification(
                        Toast::error(reason).title("A debug session could not start"),
                        cx,
                    );
                }
            }
        }
    }

    /// Shows the target `at` as being in `phase`, for `status` when it says why: in the panel and
    /// on the toolbar when it is the one looked at.
    fn set_target_phase(
        &mut self,
        at: At,
        phase: Phase,
        status: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.target_mut(at) else {
            return;
        };
        target.phase = phase;
        target.status.clone_from(&status);
        if phase != Phase::Stopped {
            target.execution = None;
            target.threads.clear();
            target.thread = None;
            target.frame = None;
        }
        self.sync_targets(cx);
        if self.focused_at() == Some(at) {
            self.debug
                .panel
                .update(cx, |panel, cx| panel.set_phase(phase, status, cx));
        }
        self.sync_breakpoint_marks(cx);
        cx.notify();
    }

    /// Shows the target that is looked at as being in `phase`, over the editors, the panel and
    /// the toolbar; the panel alone while there is no session.
    pub(super) fn debug_phase(
        &mut self,
        phase: Phase,
        status: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(at) = self.focused_at() {
            self.set_target_phase(at, phase, status, cx);
            return;
        }
        self.sync_targets(cx);
        self.sync_breakpoint_marks(cx);
        self.debug
            .panel
            .update(cx, |panel, cx| panel.set_phase(phase, status, cx));
        cx.notify();
    }

    /// Ends the session, if there is one. With `announce` the console says so.
    pub(super) fn end_debug_session(&mut self, announce: bool, cx: &mut Context<Self>) {
        let had = self.debug.session.take();
        if let Some(owner) = had
            .as_ref()
            .and_then(|session| session.extension.as_deref())
        {
            crate::extensions::debug_event(owner, DebugEvent::Terminated, cx);
        }
        let waiting = self.debug.pending.take();
        // The build tool that runs tests under the debugger goes with the session.
        if let Some(task) = self.debug.test_task.take() {
            self.stop_task(&task, cx);
        }
        let was_on = had.is_some() || waiting.is_some();
        // The programs that were run in a terminal go with the session.
        if let Some(session) = &had {
            self.end_programs(&session.terminals, cx);
        }
        // Dropping the session asks the adapter to end.
        drop(had);
        // What the tests printed is final, and the executables that were to follow are given up.
        self.finish_test_debugging(cx);
        self.debug.breakpoints.forget_session();
        if announce && was_on {
            self.debug.console.update(cx, |console, cx| {
                console.print("The debug session ended.", Tone::Note, cx);
            });
        }
        self.debug_phase(Phase::Idle, None, cx);
        self.sync_debug_panel(cx);
        self.sync_exception_rows(cx);
    }

    /// A target ended: the session goes on without it.
    fn remove_target(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session_mut(at.session) else {
            return;
        };
        let Some(index) = session
            .targets
            .iter()
            .position(|target| target.id == at.target)
        else {
            return;
        };
        let before = session.focus;
        // Dropping the target closes its connection.
        drop(session.targets.remove(index));
        session.refocus(Change::Removed(at.target));
        let moved = session.focus != before;
        self.sync_targets(cx);
        if moved {
            self.show_focused(window, cx);
        }
    }

    // --- What the adapter reports ----------------------------------------

    fn debug_event(&mut self, at: At, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        if self.target_mut(at).is_none() {
            return;
        }
        match event {
            Event::Output(output) => {
                let tone = match output.category.as_deref() {
                    Some("stderr") => Tone::Error,
                    Some("telemetry") => return,
                    _ => Tone::Output,
                };
                // What the program writes comes in pieces; what the debugger says, such as the
                // message of a logpoint, which names the line it is of, is whole lines.
                let stream = matches!(output.category.as_deref(), Some("stdout" | "stderr"))
                    && output.source.is_none()
                    && output.line.is_none();
                self.debug.console.update(cx, |console, cx| {
                    if stream {
                        console.write(&output.output, tone, cx);
                    } else {
                        console.print(&output.output, tone, cx);
                    }
                });
                if stream {
                    self.debug_test_output(&output.output, cx);
                }
            }
            Event::Stopped(stop) => {
                if let Some(target) = self.target_mut(at) {
                    target.stopped = Some(DebugEvent::Stopped {
                        reason: stop.reason.clone(),
                        description: stop.description.clone(),
                        thread: stop.thread_id,
                        location: None,
                    });
                }
                self.debug_stopped(at, &stop, window, cx);
            }
            Event::Custom { name, body } => {
                self.tell_debug_extension(DebugEvent::Adapter { name, body }, cx);
            }
            Event::Continued(_) => {
                if self
                    .target_mut(at)
                    .is_some_and(|target| target.phase == Phase::Stopped)
                {
                    self.debug_resumed(at, cx);
                }
            }
            Event::Exited(code) => {
                let text = code.map_or_else(
                    || "The program exited.".to_owned(),
                    |code| format!("The program exited with code {code}."),
                );
                self.debug
                    .console
                    .update(cx, |console, cx| console.print(&text, Tone::Note, cx));
            }
            Event::Terminated if at.target == FIRST => self.program_ended(window, cx),
            Event::Breakpoint(changed) => {
                self.debug.breakpoints.changed(&changed.breakpoint);
                self.sync_breakpoint_marks(cx);
                self.sync_debug_panel(cx);
            }
            // The adapter leaves once the program ended; the session waits for its last lines.
            Event::AdapterExited { .. } if at.target == FIRST && self.debug.settling.is_some() => {}
            Event::AdapterExited { status, stderr } if at.target == FIRST => {
                self.debug_adapter_exited(status, stderr, window, cx);
            }
            // A program of the session that ended, which the adapter says by ending its
            // connection as well.
            Event::Terminated | Event::AdapterExited { .. } => self.remove_target(at, window, cx),
            Event::Capabilities(_) => self.sync_exception_rows(cx),
            Event::StartDebugging(request) => self.debug_start_child(at, request, window, cx),
            Event::RunInTerminal(request) => self.debug_run_in_terminal(at, request, window, cx),
            Event::Initialized | Event::Thread(_) => {}
        }
    }

    // --- Exceptions ------------------------------------------------------

    /// The kinds of exceptions that are on: as chosen, or what the adapter has on by default.
    fn active_exception_filters(&self, capabilities: &Capabilities) -> Vec<String> {
        self.debug
            .session
            .as_ref()
            .and_then(|session| session.exception_filters.clone())
            .unwrap_or_else(|| session::default_exception_filters(capabilities))
    }

    /// Hands the panel the kinds of exceptions the adapter offers, and which are on.
    pub(super) fn sync_exception_rows(&mut self, cx: &mut Context<Self>) {
        let rows = self.focused().map_or_else(Vec::new, |(_, target)| {
            let capabilities = target.client.capabilities();
            let on = self.active_exception_filters(&capabilities);
            capabilities
                .exception_breakpoint_filters
                .into_iter()
                .map(|filter| ExceptionRow {
                    enabled: on.contains(&filter.filter),
                    filter: filter.filter,
                    label: filter.label,
                })
                .collect()
        });
        self.debug
            .panel
            .update(cx, |panel, cx| panel.set_exceptions(rows, cx));
    }

    /// Turns the kind of exception `filter` on or off, for this session and the next ones of
    /// the folder.
    pub(super) fn toggle_exception_filter(&mut self, filter: &str, cx: &mut Context<Self>) {
        let Some((_, target)) = self.focused() else {
            return;
        };
        let mut filters = self.active_exception_filters(&target.client.capabilities());
        if let Some(at) = filters.iter().position(|known| known == filter) {
            filters.remove(at);
        } else {
            filters.push(filter.to_owned());
        }
        let Some(session) = &mut self.debug.session else {
            return;
        };
        session.exception_filters = Some(filters.clone());
        let (id, adapter) = (session.id, session.adapter_id.clone());
        // Each program of the session stops on what the user chose.
        let calls: Vec<_> = session
            .targets
            .iter()
            .filter(|target| target.phase != Phase::Starting)
            .map(|target| session::set_exception_breakpoints(&target.client, filters.clone()))
            .collect();
        if let Some(folder) = self.debug.running_in.clone() {
            self.remember_exception_filters(&folder, &adapter, &filters, cx);
        }
        self.sync_exception_rows(cx);
        cx.spawn(async move |this, cx| {
            for call in calls {
                if let Err(error) = call.await {
                    let _ = this.update(cx, |this, cx| this.debug_session_failed(id, &error, cx));
                }
            }
        })
        .detach();
    }

    /// The program stopped on an exception: says which, and where it was raised.
    fn debug_exception_info(
        &mut self,
        at: At,
        thread: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.target_mut(at) else {
            return;
        };
        if !target.client.capabilities().supports_exception_info_request {
            return;
        }
        let (client, epoch) = (target.client.clone(), target.epoch);
        cx.spawn_in(window, async move |this, cx| {
            let info = client
                .request::<ExceptionInfo>(&ThreadArguments { thread_id: thread })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Ok(info) = info else {
                    return;
                };
                let Some(target) = this.target_mut(at).filter(|target| target.epoch == epoch)
                else {
                    return;
                };
                let text = exception_text(&info);
                target.status = Some(text.headline.clone());
                if this.focused_at() == Some(at) {
                    this.debug
                        .panel
                        .update(cx, |panel, cx| panel.set_status(text.headline.clone(), cx));
                }
                this.debug.console.update(cx, |console, cx| {
                    console.print(&text.full, Tone::Failure, cx);
                });
            });
        })
        .detach();
    }

    /// The adapter went away while the session was on.
    /// The program of the session ended by itself. When its output tells how the tests went,
    /// the lines it printed last can still be on their way, so the session is kept a moment for
    /// them; then the executables of the tests that are left follow.
    fn program_ended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.debug.session.as_ref().map(|session| session.id);
        let reading = self
            .debug
            .tests
            .as_ref()
            .is_some_and(reporting::TestDebug::reads_output);
        if !reading || id.is_none() {
            self.follow_ended_program(window, cx);
            return;
        }
        if self.debug.settling.is_some() {
            return;
        }
        self.debug.settling = id;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(TEST_OUTPUT_SETTLE).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let settled = this.debug.settling.take();
                // Stopping, or a new session, in the meantime decided already.
                if settled.is_some() && settled == this.debug.session.as_ref().map(|s| s.id) {
                    this.follow_ended_program(window, cx);
                }
            });
        })
        .detach();
    }

    /// Ends the session whose program ended, and starts the executables of the tests that are
    /// left.
    fn follow_ended_program(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rest = self.take_remaining_tests();
        self.end_debug_session(true, cx);
        if let Some(rest) = rest {
            self.debug_test_sessions(rest, window, cx);
        }
    }

    fn debug_adapter_exited(
        &mut self,
        status: Option<i32>,
        stderr: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut message = match status {
            Some(code) => format!("The debug adapter exited unexpectedly (code {code})."),
            None => "The debug adapter exited unexpectedly.".to_owned(),
        };
        if let Some(stderr) = stderr.filter(|text| !text.trim().is_empty()) {
            message.push('\n');
            message.push_str(&stderr);
        }
        self.end_debug_session(false, cx);
        self.debug
            .console
            .update(cx, |console, cx| console.print(&message, Tone::Failure, cx));
        window.push_notification(Toast::error(message).title("Debugging stopped"), cx);
    }

    /// The program stopped: reads its threads and the stack of the one that did, and shows
    /// where it is, when the target is the one looked at.
    fn debug_stopped(
        &mut self,
        at: At,
        stop: &StoppedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.target_mut(at) else {
            return;
        };
        target.epoch += 1;
        let (client, epoch) = (target.client.clone(), target.epoch);
        let status = stopped_status(stop);
        target.phase = Phase::Stopped;
        target.status = Some(status.clone());
        // A program that stops is looked at, unless another one is being looked at in a stop.
        if let Some(session) = self.session_mut(at.session) {
            session.refocus(Change::Stopped(at.target));
        }
        self.sync_targets(cx);
        if self.focused_at() == Some(at) {
            self.debug.panel.update(cx, |panel, cx| {
                panel.set_phase(Phase::Stopped, Some(status), cx);
            });
        }
        cx.notify();
        let wanted = stop.thread_id;
        if stop.reason == "exception"
            && let Some(thread) = wanted
        {
            self.debug_exception_info(at, thread, window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let read = read_stack(&client, wanted).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.debug_stack_read(at, epoch, read, window, cx);
            });
        })
        .detach();
    }

    /// The call stacks of a stop arrived: the frame that is user code is shown.
    fn debug_stack_read(
        &mut self,
        at: At,
        epoch: u64,
        read: Result<(Vec<ThreadInfo>, Option<i64>), DapError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.target_mut(at).filter(|target| target.epoch == epoch) else {
            return;
        };
        let stopped = target.stopped.take();
        let (threads, thread) = match read {
            Ok(read) => read,
            Err(error) => {
                if let Some(event) = stopped {
                    self.tell_debug_extension(event, cx);
                }
                let text = error.to_string();
                self.debug
                    .console
                    .update(cx, |console, cx| console.print(&text, Tone::Failure, cx));
                return;
            }
        };
        target.thread = thread;
        target.threads = threads;
        let shown = thread
            .and_then(|thread| {
                target
                    .threads
                    .iter()
                    .find(|candidate| candidate.id == thread)
            })
            .and_then(|thread| {
                thread
                    .frames
                    .iter()
                    .find(|frame| {
                        frame
                            .place
                            .as_ref()
                            .is_some_and(|place| place.path.is_file())
                    })
                    .or_else(|| thread.frames.first())
            });
        let frame = shown.map(|frame| frame.id);
        let place = shown.and_then(|frame| frame.place.clone());
        target.frame = frame;
        if let Some(event) = stopped {
            self.tell_debug_extension(with_location(event, place.as_ref()), cx);
        }
        if self.focused_at() != Some(at) {
            return;
        }
        match frame {
            Some(frame) => self.debug_show_frame(frame, window, cx),
            None => self.sync_debug_stack(cx),
        }
    }

    /// Hands the panel the stack and the selection of the target looked at.
    fn sync_debug_stack(&mut self, cx: &mut Context<Self>) {
        let Some((_, target)) = self.focused() else {
            return;
        };
        let (threads, thread, frame) = (target.threads.clone(), target.thread, target.frame);
        self.debug
            .panel
            .update(cx, |panel, cx| panel.set_stack(threads, thread, frame, cx));
    }

    /// Looks at `frame_id` of the thread: opens its place in the editor and reads its variables.
    fn debug_show_frame(&mut self, frame_id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((at, target)) = self.focused_mut() else {
            return;
        };
        target.frame = Some(frame_id);
        let found = target
            .threads
            .iter()
            .find(|thread| Some(thread.id) == target.thread)
            .and_then(|thread| {
                let top = thread.frames.first().map(|frame| frame.id);
                thread
                    .frames
                    .iter()
                    .find(|frame| frame.id == frame_id)
                    .map(|frame| (frame.clone(), top == Some(frame_id)))
            });
        let (client, epoch) = (target.client.clone(), target.epoch);
        target.execution = found.as_ref().and_then(|(frame, current)| {
            let place = frame.place.as_ref()?;
            Some(Execution {
                path: place.path.clone(),
                line: place.line.saturating_sub(1),
                current: *current,
            })
        });
        self.sync_debug_stack(cx);
        let place = found.and_then(|(frame, _)| frame.place);
        if let Some(place) = place.filter(|place| place.path.is_file()) {
            let (line, column) = (u32::try_from(place.line), u32::try_from(place.column));
            self.open_file_at(&place.path, line.ok(), column.ok(), window, cx);
        }
        self.sync_breakpoint_marks(cx);
        cx.spawn_in(window, async move |this, cx| {
            let scopes = client
                .request::<Scopes>(&ScopesArguments { frame_id })
                .await
                .map(|body| body.scopes.iter().map(ScopeInfo::of).collect::<Vec<_>>());
            let _ = this.update_in(cx, |this, _, cx| {
                this.debug_scopes_read(at, epoch, scopes, cx);
            });
        })
        .detach();
        self.debug_evaluate_watches(cx);
    }

    fn debug_scopes_read(
        &mut self,
        at: At,
        epoch: u64,
        scopes: Result<Vec<ScopeInfo>, DapError>,
        cx: &mut Context<Self>,
    ) {
        if self.focused_at() != Some(at)
            || self
                .target_mut(at)
                .is_none_or(|target| target.epoch != epoch)
        {
            return;
        }
        let scopes = scopes.unwrap_or_default();
        self.debug
            .panel
            .update(cx, |panel, cx| panel.set_scopes(scopes, cx));
    }

    /// Looks at another frame, which the user chose in the call stack.
    pub(super) fn debug_select_frame(
        &mut self,
        thread: i64,
        frame: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, target)) = self.focused_mut() {
            target.thread = Some(thread);
        }
        self.debug_show_frame(frame, window, cx);
    }

    /// Looks at the call stack of another thread, which is read when it was not.
    pub(super) fn debug_select_thread(
        &mut self,
        thread: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((at, target)) = self.focused_mut() else {
            return;
        };
        target.thread = Some(thread);
        let frames = target
            .threads
            .iter()
            .find(|candidate| candidate.id == thread)
            .map(|candidate| candidate.frames.clone());
        match frames {
            Some(frames) if !frames.is_empty() => {
                self.debug_show_frame(frames[0].id, window, cx);
            }
            _ => {
                let (client, epoch) = (target.client.clone(), target.epoch);
                cx.spawn_in(window, async move |this, cx| {
                    let frames = read_frames(&client, thread).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.debug_thread_read(at, epoch, thread, frames, window, cx);
                    });
                })
                .detach();
            }
        }
    }

    fn debug_thread_read(
        &mut self,
        at: At,
        epoch: u64,
        thread: i64,
        frames: Result<Vec<FrameInfo>, DapError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.target_mut(at).filter(|target| target.epoch == epoch) else {
            return;
        };
        let frames = frames.unwrap_or_default();
        let first = frames.first().map(|frame| frame.id);
        if let Some(known) = target
            .threads
            .iter_mut()
            .find(|candidate| candidate.id == thread)
        {
            known.frames = frames;
        }
        if self.focused_at() != Some(at) {
            return;
        }
        match first {
            Some(frame) => self.debug_show_frame(frame, window, cx),
            None => self.sync_debug_stack(cx),
        }
    }

    /// Reads the children of a variable for the panel.
    pub(super) fn debug_read_variables(&mut self, reference: i64, cx: &mut Context<Self>) {
        let Some((at, target)) = self.focused() else {
            return;
        };
        let (client, epoch) = (target.client.clone(), target.epoch);
        cx.spawn(async move |this, cx| {
            let read = client
                .request::<Variables>(&VariablesArguments {
                    variables_reference: reference,
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.focused_at() != Some(at)
                    || this
                        .target_mut(at)
                        .is_none_or(|target| target.epoch != epoch)
                {
                    return;
                }
                let variables = read.ok().map(|body| body.variables);
                this.debug.panel.update(cx, |panel, cx| {
                    panel.set_variables(reference, variables, cx);
                });
            });
        })
        .detach();
    }

    /// Whether the target looked at can change the value of a variable.
    pub(super) fn can_set_variable(&self) -> bool {
        self.focused()
            .is_some_and(|(_, target)| target.client.capabilities().supports_set_variable)
    }

    /// Asks the adapter to make the variable `name` of `parent` what `value` evaluates to. What
    /// it answers is what the variable shows, and what else is shown, the variables around it and
    /// the expressions watched, is read again. When it refuses, the reason shows under the
    /// variable, or in a notice when that is not in view.
    pub(super) fn debug_set_variable(
        &mut self,
        parent: i64,
        name: String,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((at, target)) = self.focused() else {
            return;
        };
        let (client, epoch) = (target.client.clone(), target.epoch);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = client
                .request::<SetVariable>(&SetVariableArguments {
                    variables_reference: parent,
                    name: name.clone(),
                    value,
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.focused_at() != Some(at)
                    || this
                        .target_mut(at)
                        .is_none_or(|target| target.epoch != epoch)
                {
                    return;
                }
                match outcome {
                    Ok(body) => {
                        this.debug.panel.update(cx, |panel, cx| {
                            panel.variable_changed(parent, &name, body, cx);
                        });
                        // What is derived from the variable may have changed with it.
                        this.debug_evaluate_watches(cx);
                    }
                    Err(error) => {
                        let reason = failure_text(&error);
                        let shown = this.debug.panel.update(cx, |panel, cx| {
                            panel.change_refused(parent, &name, reason.clone(), cx)
                        });
                        if !shown {
                            window.push_notification(
                                Toast::error(reason).title("The value could not be changed"),
                                cx,
                            );
                        }
                    }
                }
            });
        })
        .detach();
    }

    /// The program went on: what was shown of where it was goes.
    fn debug_resumed(&mut self, at: At, cx: &mut Context<Self>) {
        if let Some(target) = self.target_mut(at) {
            target.epoch += 1;
        }
        self.set_target_phase(at, Phase::Running, None, cx);
    }

    // --- Commands --------------------------------------------------------

    /// Lets the stopped program go on.
    pub(super) fn debug_resume(&mut self, cx: &mut Context<Self>) {
        self.debug_move::<Continue>(cx);
    }

    pub(super) fn step_over(&mut self, _: &StepOver, _: &mut Window, cx: &mut Context<Self>) {
        self.debug_move::<Next>(cx);
    }

    pub(super) fn step_into(&mut self, _: &StepInto, _: &mut Window, cx: &mut Context<Self>) {
        self.debug_move::<StepIn>(cx);
    }

    pub(super) fn step_out(&mut self, _: &StepOutAction, _: &mut Window, cx: &mut Context<Self>) {
        self.debug_move::<StepOut>(cx);
    }

    /// Asks the adapter to move the stopped thread of the target looked at with `R`, and shows
    /// the program as running until it says it stopped again.
    fn debug_move<R>(&mut self, cx: &mut Context<Self>)
    where
        R: vireo_dap::protocol::Request<Arguments = ThreadArguments> + 'static,
    {
        let Some((at, target)) = self.focused() else {
            return;
        };
        if target.phase != Phase::Stopped {
            return;
        }
        let client = target.client.clone();
        let thread_id = target.thread.unwrap_or_default();
        self.debug_resumed(at, cx);
        let request = client.request::<R>(&ThreadArguments { thread_id });
        cx.spawn(async move |this, cx| {
            if let Err(error) = request.await {
                let _ = this.update(cx, |this, cx| this.debug_command_failed(at, &error, cx));
            }
        })
        .detach();
    }

    /// Stops the running program of the target looked at where it is.
    pub(super) fn pause_debugging(
        &mut self,
        _: &PauseDebugging,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((at, target)) = self.focused() else {
            return;
        };
        if target.phase != Phase::Running {
            return;
        }
        let (client, known) = (target.client.clone(), target.thread);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = async {
                let thread_id = match known {
                    Some(thread) => thread,
                    None => client
                        .request::<Threads>(&None)
                        .await?
                        .threads
                        .first()
                        .map_or(0, |thread| thread.id),
                };
                client
                    .request::<Pause>(&ThreadArguments { thread_id })
                    .await
            }
            .await;
            if let Err(error) = outcome {
                let _ = this.update(cx, |this, cx| this.debug_command_failed(at, &error, cx));
            }
        })
        .detach();
    }

    fn debug_command_failed(&mut self, at: At, error: &DapError, cx: &mut Context<Self>) {
        if self.target_mut(at).is_none() {
            return;
        }
        self.debug_session_failed(at.session, error, cx);
    }

    /// Says in the console that something asked of the session of `id` did not work.
    pub(super) fn debug_session_failed(
        &mut self,
        id: u64,
        error: &DapError,
        cx: &mut Context<Self>,
    ) {
        if self.session_mut(id).is_none() {
            return;
        }
        let text = error.to_string();
        self.debug
            .console
            .update(cx, |console, cx| console.print(&text, Tone::Failure, cx));
    }

    /// Starts the program again in the session, when the adapter can, which keeps the session
    /// and its breakpoints; whether it did.
    pub(super) fn debug_restart_in_place(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = &self.debug.session else {
            return false;
        };
        let Some(first) = session.target(FIRST) else {
            return false;
        };
        if !first.client.capabilities().supports_restart_request {
            return false;
        }
        let (client, id) = (first.client.clone(), session.id);
        let arguments = session.arguments.clone();
        self.debug.console.update(cx, |console, cx| {
            console.print("Restarting the program.", Tone::Note, cx);
        });
        self.debug_phase(Phase::Starting, None, cx);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = client
                .request::<Restart>(&RestartArguments { arguments })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session_mut(id).is_none() {
                    return;
                }
                if let Err(error) = outcome {
                    // The adapter cannot, or will not: the session is ended and begun again.
                    tracing::warn!(%error, "restart refused, starting over");
                    this.restart_from_scratch(window, cx);
                }
            });
        })
        .detach();
        true
    }

    // --- Breakpoints in the session --------------------------------------

    /// Sends the breakpoints of `path` to the adapter, when there is one, and takes what it
    /// made of them: from the newest target, which is the one that has the program.
    pub(super) fn send_breakpoints(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(session) = &self.debug.session else {
            return;
        };
        let (id, path) = (session.id, path.to_path_buf());
        // The handshake of a target sends them all.
        let targets: Vec<(u64, Client)> = session
            .targets
            .iter()
            .filter(|target| target.phase != Phase::Starting)
            .map(|target| (target.id, target.client.clone()))
            .collect();
        let newest = targets.last().map(|(target, _)| *target);
        for (target, client) in targets {
            let call = session::set_breakpoints(&client, &path, &self.debug.breakpoints);
            let path = path.clone();
            cx.spawn(async move |this, cx| {
                let answers: Result<Vec<Placed>, DapError> = call.await;
                let _ = this.update(cx, |this, cx| {
                    if this.session_mut(id).is_none() || Some(target) != newest {
                        return;
                    }
                    if let Ok(answers) = answers {
                        this.debug.breakpoints.verify(&path, &answers);
                        this.sync_breakpoint_marks(cx);
                        this.sync_debug_panel(cx);
                    }
                });
            })
            .detach();
        }
    }

    /// Where the program is stopped in `path`, for its editors to mark.
    pub(super) fn execution_mark(&self, path: &Path) -> Option<ExecutionMark> {
        let (_, target) = self.focused()?;
        let execution = target.execution.as_ref()?;
        same_file(&execution.path, path).then_some(ExecutionMark {
            line: execution.line,
            current: execution.current,
        })
    }

    // --- Expressions -----------------------------------------------------

    /// Evaluates an expression typed in the console, in the frame looked at.
    pub(super) fn debug_repl(
        &mut self,
        expression: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, target)) = self.focused() else {
            self.debug.console.update(cx, |console, cx| {
                console.print(
                    "Start debugging to evaluate expressions.",
                    Tone::Failure,
                    cx,
                );
            });
            return;
        };
        let (client, frame_id) = (target.client.clone(), target.frame);
        cx.spawn_in(window, async move |this, cx| {
            let value = client
                .request::<Evaluate>(&EvaluateArguments {
                    expression,
                    frame_id,
                    context: "repl".to_owned(),
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let (text, tone) = match value {
                    Ok(body) => (body.result, Tone::Result),
                    Err(error) => (failure_text(&error), Tone::Failure),
                };
                this.debug
                    .console
                    .update(cx, |console, cx| console.print(&text, tone, cx));
            });
        })
        .detach();
    }

    /// Watches `expression`, and reads it when the program is stopped.
    pub(super) fn debug_add_watch(&mut self, expression: String, cx: &mut Context<Self>) {
        self.debug
            .panel
            .update(cx, |panel, cx| panel.add_watch(expression, cx));
        self.debug_evaluate_watches(cx);
    }

    /// Reads every watched expression in the frame looked at.
    pub(super) fn debug_evaluate_watches(&mut self, cx: &mut Context<Self>) {
        let Some((at, target)) = self.focused() else {
            return;
        };
        let Some(frame_id) = target.frame.filter(|_| target.phase == Phase::Stopped) else {
            return;
        };
        let (client, epoch) = (target.client.clone(), target.epoch);
        let expressions: Vec<String> = self
            .debug
            .panel
            .read(cx)
            .watches()
            .iter()
            .map(|watch| watch.expression.clone())
            .collect();
        for (index, expression) in expressions.into_iter().enumerate() {
            let client = client.clone();
            self.debug.panel.update(cx, |panel, cx| {
                panel.set_watch_value(index, Watched::Pending, cx);
            });
            cx.spawn(async move |this, cx| {
                let value = client
                    .request::<Evaluate>(&EvaluateArguments {
                        expression,
                        frame_id: Some(frame_id),
                        context: "watch".to_owned(),
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.focused_at() != Some(at)
                        || this
                            .target_mut(at)
                            .is_none_or(|target| target.epoch != epoch)
                    {
                        return;
                    }
                    let shown = match value {
                        Ok(body) => Watched::Value {
                            text: body.result,
                            type_name: body.type_name,
                        },
                        Err(error) => Watched::Failed(failure_text(&error)),
                    };
                    this.debug
                        .panel
                        .update(cx, |panel, cx| panel.set_watch_value(index, shown, cx));
                });
            })
            .detach();
        }
    }

    /// Shows the value of the expression under the pointer in the hover, while the program
    /// is stopped. Whether the hover is answered here; otherwise the language server is asked.
    pub(in crate::workspace) fn debug_hover(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((at, target)) = self.focused() else {
            return false;
        };
        let (Phase::Stopped, Some(frame_id)) = (target.phase, target.frame) else {
            return false;
        };
        let buffer = editor.read(cx).editor().buffer();
        let point = buffer.offset_to_point(offset);
        let line = buffer.line(point.row).to_string();
        drop(buffer);
        let Some((_, expression)) = expression_at(&line, point.column) else {
            return false;
        };
        let (client, epoch) = (target.client.clone(), target.epoch);
        let context = hover_context(&client.capabilities());
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let value = client
                .request::<Evaluate>(&EvaluateArguments {
                    expression: expression.clone(),
                    frame_id: Some(frame_id),
                    context: context.to_owned(),
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let current = this
                    .target_mut(at)
                    .is_some_and(|target| target.epoch == epoch);
                match value {
                    Ok(body) if current => {
                        let text =
                            hover_markdown(&expression, &body.result, body.type_name.as_deref());
                        editor.update(cx, |view, cx| view.show_hover(offset, &text, cx));
                    }
                    // Not something with a value: the language server may know it.
                    _ => this.lsp_hover(&editor, offset, window, cx),
                }
            });
        })
        .detach();
        true
    }
}

/// How an expression under the pointer is asked for: as a hover when the adapter can tell
/// those apart, which keeps it from changing anything, and else as a watch.
fn hover_context(capabilities: &Capabilities) -> &'static str {
    if capabilities.supports_evaluate_for_hovers {
        "hover"
    } else {
        "watch"
    }
}

/// Whether two paths name the same file, however an adapter spells its path: with the other
/// kind of slash, or in another case on a system that does not tell them apart.
fn same_file(a: &Path, b: &Path) -> bool {
    let text = |path: &Path| path.to_string_lossy().replace('\\', "/");
    crate::view_state::same_path(&text(a), &text(b))
}

/// What the panel and the status say of a stop.
fn stopped_status(stop: &StoppedEvent) -> String {
    let what = match stop.reason.as_str() {
        "breakpoint" => "Paused on breakpoint",
        "step" => "Paused after a step",
        "entry" => "Paused on entry",
        "exception" => "Paused on exception",
        "goto" => "Paused on goto",
        _ => "Paused",
    };
    match (&stop.text, &stop.description) {
        (Some(text), _) | (None, Some(text)) if stop.reason == "exception" => {
            format!("{what}: {text}")
        }
        _ => what.to_owned(),
    }
}

/// The text of a failed request, without the name of the command it began with.
fn failure_text(error: &DapError) -> String {
    match error {
        DapError::Response { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

/// What an exception comes to in words: the line the panel shows, and everything the console
/// prints.
struct ExceptionText {
    headline: String,
    full: String,
}

fn exception_text(info: &ExceptionInfoBody) -> ExceptionText {
    let details = info.details.as_ref();
    let kind = details
        .and_then(|details| details.type_name.as_deref())
        .filter(|name| !name.is_empty())
        .unwrap_or(&info.exception_id);
    let message = details
        .and_then(|details| details.message.as_deref())
        .or(info.description.as_deref())
        .filter(|message| !message.is_empty());
    let what = match (kind.is_empty(), message) {
        (false, Some(message)) => format!("{kind}: {message}"),
        (false, None) => kind.to_owned(),
        (true, Some(message)) => message.to_owned(),
        (true, None) => String::new(),
    };
    let headline = if what.is_empty() {
        "Paused on exception".to_owned()
    } else {
        format!("Paused on exception: {what}")
    };
    let mut full = what;
    if let Some(trace) = details
        .and_then(|details| details.stack_trace.as_deref())
        .filter(|trace| !trace.trim().is_empty())
    {
        full.push('\n');
        full.push_str(trace.trim_end());
    }
    ExceptionText { headline, full }
}

/// The hover that shows the value of `expression`.
fn hover_markdown(expression: &str, value: &str, type_name: Option<&str>) -> String {
    let heading = type_name.map_or_else(String::new, |type_name| format!("*{type_name}*\n\n"));
    format!("{heading}```\n{expression} = {value}\n```")
}

/// Reads the threads and the stack of the one that stopped: `wanted` when the adapter said
/// which, the first otherwise.
async fn read_stack(
    client: &Client,
    wanted: Option<i64>,
) -> Result<(Vec<ThreadInfo>, Option<i64>), DapError> {
    let listed = client.request::<Threads>(&None).await?.threads;
    let chosen = wanted
        .filter(|id| listed.iter().any(|thread| thread.id == *id))
        .or_else(|| listed.first().map(|thread| thread.id));
    let mut threads = Vec::with_capacity(listed.len());
    for thread in listed {
        let frames = if Some(thread.id) == chosen {
            read_frames(client, thread.id).await?
        } else {
            Vec::new()
        };
        threads.push(ThreadInfo {
            id: thread.id,
            name: ThreadInfo::tidy_name(&thread.name),
            frames,
        });
    }
    Ok((threads, chosen))
}

/// Reads the call stack of a thread.
async fn read_frames(client: &Client, thread_id: i64) -> Result<Vec<FrameInfo>, DapError> {
    let stack = client
        .request::<StackTrace>(&StackTraceArguments {
            thread_id,
            start_frame: None,
            levels: Some(STACK_LEVELS),
        })
        .await?;
    Ok(stack.stack_frames.iter().map(FrameInfo::of).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(reason: &str, text: Option<&str>) -> StoppedEvent {
        StoppedEvent {
            reason: reason.to_owned(),
            description: None,
            thread_id: Some(1),
            all_threads_stopped: true,
            text: text.map(str::to_owned),
            hit_breakpoint_ids: Vec::new(),
        }
    }

    #[test]
    fn a_stop_the_extension_hears_of_says_where_the_program_is() {
        let stopped = DebugEvent::Stopped {
            reason: "step".to_owned(),
            description: None,
            thread: Some(1),
            location: None,
        };
        let place = Place {
            path: PathBuf::from("/work/main.dart"),
            line: 7,
            column: 3,
        };
        let DebugEvent::Stopped { location, .. } = with_location(stopped.clone(), Some(&place))
        else {
            panic!("still a stop");
        };
        let at = location.expect("a location");
        assert_eq!((at.line, at.column), (7, 3));
        assert!(at.file.ends_with("main.dart"));
        assert_eq!(with_location(stopped.clone(), None), stopped);
    }

    #[test]
    fn an_adapter_may_spell_a_path_its_own_way() {
        assert!(same_file(
            Path::new("C:\\work\\src\\main.rs"),
            Path::new("C:/work/src/main.rs")
        ));
        assert!(!same_file(Path::new("/a/main.rs"), Path::new("/b/main.rs")));
    }

    #[test]
    fn a_stop_is_worded_by_its_reason() {
        assert_eq!(
            stopped_status(&stop("breakpoint", None)),
            "Paused on breakpoint"
        );
        assert_eq!(stopped_status(&stop("step", None)), "Paused after a step");
        assert_eq!(stopped_status(&stop("whatever", None)), "Paused");
        assert_eq!(
            stopped_status(&stop("exception", Some("index out of bounds"))),
            "Paused on exception: index out of bounds"
        );
    }

    #[test]
    fn the_hover_shows_the_expression_with_its_value_and_type() {
        assert_eq!(
            hover_markdown("point.x", "42", Some("i32")),
            "*i32*\n\n```\npoint.x = 42\n```"
        );
        assert_eq!(hover_markdown("n", "7", None), "```\nn = 7\n```");
    }

    #[test]
    fn what_is_under_the_pointer_is_read_as_a_hover_only_where_the_adapter_knows_hovers() {
        let knows = Capabilities {
            supports_evaluate_for_hovers: true,
            ..Capabilities::default()
        };

        assert_eq!(hover_context(&knows), "hover");
        assert_eq!(hover_context(&Capabilities::default()), "watch");
    }

    #[test]
    fn a_failed_request_is_worded_by_what_the_adapter_said() {
        let error = DapError::Response {
            command: "evaluate".to_owned(),
            message: "no symbol `x`".to_owned(),
        };

        assert_eq!(failure_text(&error), "no symbol `x`");
        assert_eq!(
            failure_text(&DapError::AdapterExited),
            "the debug adapter exited"
        );
    }

    #[test]
    fn an_exception_is_worded_by_its_kind_message_and_trace() {
        let info = ExceptionInfoBody {
            exception_id: "Error: boom".to_owned(),
            description: None,
            details: Some(vireo_dap::protocol::ExceptionDetails {
                message: None,
                type_name: None,
                stack_trace: Some("  at main (app.js:25:9)\n".to_owned()),
            }),
        };

        let text = exception_text(&info);

        assert_eq!(text.headline, "Paused on exception: Error: boom");
        assert_eq!(text.full, "Error: boom\n  at main (app.js:25:9)");
    }
}
