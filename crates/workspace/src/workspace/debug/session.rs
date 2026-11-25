//! A session that runs: what the adapter reports, the commands that move the program, and
//! what is read of it while it is stopped.

use std::path::{Path, PathBuf};

use futures::StreamExt as _;
use vireo_dap::protocol::{
    Breakpoint as Placed, Capabilities, Continue, Evaluate, EvaluateArguments, ExceptionInfo,
    ExceptionInfoBody, Next, Pause, Scopes, ScopesArguments, StackTrace, StackTraceArguments,
    StepIn, StepOut, StoppedEvent, ThreadArguments, Threads, Variables, VariablesArguments,
};
use vireo_dap::session::{self, Plan, Started};
use vireo_dap::{Client, DapError, Event, Events};
use vireo_editor_view::{EditorView, ExecutionMark};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Entity, Task, Window};
use vireo_ui::toast::Toast;

use crate::actions::{PauseDebugging, StepInto, StepOut as StepOutAction, StepOver};
use crate::debug::expression::expression_at;
use crate::debug::model::{FrameInfo, Phase, ScopeInfo, ThreadInfo, Watched};
use crate::debug_console::Tone;
use crate::debug_panel::ExceptionRow;
use crate::workspace::Workspace;

/// How many frames of a call stack are read.
const STACK_LEVELS: usize = 64;

/// The line the program is stopped on, in the frame looked at.
struct Execution {
    path: PathBuf,
    /// From zero, as the editors count.
    line: usize,
    /// Whether the frame is the one that stopped.
    current: bool,
}

/// One debugging session: the adapter, and what is known of the program.
pub(in crate::workspace) struct Session {
    id: u64,
    client: Client,
    /// Whether the program was joined rather than started, which stopping leaves running.
    attach: bool,
    phase: Phase,
    capabilities: Capabilities,
    /// Counts the stops and the times the program went on, so that an answer that comes
    /// after the program moved is known to be out of date.
    epoch: u64,
    thread: Option<i64>,
    frame: Option<i64>,
    threads: Vec<ThreadInfo>,
    execution: Option<Execution>,
    /// What reads the events and the handshake; they end with the session.
    _tasks: Vec<Task<()>>,
}

impl Session {
    pub(in crate::workspace) fn phase(&self) -> Phase {
        self.phase
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // The adapter is asked to leave, and is killed a moment later if it does not.
        self.client.close(!self.attach);
    }
}

impl Workspace {
    /// Takes over a connected adapter: starts reading its events and walks through the
    /// handshake.
    pub(super) fn attach_session(
        &mut self,
        id: u64,
        (client, events): (Client, Events),
        plan: Plan,
        log: Task<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut events = events;
        let pump = cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                let kept = this.update_in(cx, |this, window, cx| {
                    this.debug_event(id, event, window, cx);
                });
                if kept.is_err() {
                    break;
                }
            }
        });
        let starting = client.clone();
        let attach = plan.attach;
        let handshake = cx.spawn_in(window, async move |this, cx| {
            let started = session::start(&starting, plan).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.debug_started(id, started, window, cx);
            });
        });
        self.debug.session = Some(Session {
            id,
            client,
            attach,
            phase: Phase::Starting,
            capabilities: Capabilities::default(),
            epoch: 0,
            thread: None,
            frame: None,
            threads: Vec::new(),
            execution: None,
            _tasks: vec![log, pump, handshake],
        });
        // Where the output and the state of the session show, without taking the focus.
        self.bottom = Some(crate::bottom_tabs::Tab::DebugConsole);
        self.sidebar.visible = true;
        self.sidebar.view = super::super::sidebar::SidebarView::Debug;
        self.debug_phase(Phase::Starting, None, cx);
    }

    fn session_mut(&mut self, id: u64) -> Option<&mut Session> {
        self.debug
            .session
            .as_mut()
            .filter(|session| session.id == id)
    }

    /// The handshake ended: the program runs, or the adapter refused to start it.
    fn debug_started(
        &mut self,
        id: u64,
        started: Result<Started, DapError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session_mut(id).is_none() {
            return;
        }
        match started {
            Ok(started) => {
                for (path, answers) in &started.placed {
                    self.debug.breakpoints.verify(path, answers);
                }
                if let Some(session) = self.session_mut(id) {
                    session.capabilities = started.capabilities;
                }
                self.sync_breakpoint_marks(cx);
                self.sync_debug_panel(cx);
                self.sync_exception_rows(cx);
                if self.debug.phase() == Phase::Starting {
                    self.debug_phase(Phase::Running, None, cx);
                }
            }
            Err(error) => {
                let reason = error.to_string();
                self.end_debug_session(false, cx);
                self.debug.console.update(cx, |console, cx| {
                    console.print(&reason, Tone::Failure, cx);
                });
                window.push_notification(
                    Toast::error(reason).title("The debug adapter refused to start"),
                    cx,
                );
            }
        }
    }

    /// Shows the session as being in `phase`, over the editors, the panel and the toolbar.
    pub(super) fn debug_phase(
        &mut self,
        phase: Phase,
        status: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(session) = &mut self.debug.session {
            session.phase = phase;
            if phase != Phase::Stopped {
                session.execution = None;
                session.threads.clear();
                session.thread = None;
                session.frame = None;
            }
        }
        self.sync_breakpoint_marks(cx);
        self.debug
            .panel
            .update(cx, |panel, cx| panel.set_phase(phase, status, cx));
        cx.notify();
    }

    /// Ends the session, if there is one. With `announce` the console says so.
    pub(super) fn end_debug_session(&mut self, announce: bool, cx: &mut Context<Self>) {
        let had = self.debug.session.take();
        let waiting = self.debug.pending.take();
        let was_on = had.is_some() || waiting.is_some();
        // Dropping the session asks the adapter to end.
        drop(had);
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

    // --- What the adapter reports ----------------------------------------

    fn debug_event(&mut self, id: u64, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_mut(id).is_none() {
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
            }
            Event::Stopped(stop) => self.debug_stopped(id, &stop, window, cx),
            Event::Continued(_) => {
                if self.debug.phase() == Phase::Stopped {
                    self.debug_resumed(cx);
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
            Event::Terminated => self.end_debug_session(true, cx),
            Event::Breakpoint(changed) => {
                self.debug.breakpoints.changed(&changed.breakpoint);
                self.sync_breakpoint_marks(cx);
                self.sync_debug_panel(cx);
            }
            Event::AdapterExited { status, stderr } => {
                self.debug_adapter_exited(status, stderr, window, cx);
            }
            Event::Capabilities(_) => self.sync_exception_rows(cx),
            Event::StartDebugging(request) => {
                request.fail("sessions inside sessions are not supported yet");
            }
            Event::RunInTerminal(request) => request.fail("terminals are not supported yet"),
            Event::Initialized | Event::Thread(_) => {}
        }
    }

    // --- Exceptions ------------------------------------------------------

    /// The kinds of exceptions that are on: as chosen, or what the adapter has on by default.
    fn active_exception_filters(&self, capabilities: &Capabilities) -> Vec<String> {
        self.debug
            .exception_filters
            .clone()
            .unwrap_or_else(|| session::default_exception_filters(capabilities))
    }

    /// Hands the panel the kinds of exceptions the adapter offers, and which are on.
    pub(super) fn sync_exception_rows(&mut self, cx: &mut Context<Self>) {
        let rows = self
            .debug
            .session
            .as_ref()
            .map_or_else(Vec::new, |session| {
                let capabilities = session.client.capabilities();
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

    /// Turns the kind of exception `filter` on or off, for this session and the next ones.
    pub(super) fn toggle_exception_filter(&mut self, filter: &str, cx: &mut Context<Self>) {
        let Some(session) = &self.debug.session else {
            return;
        };
        let mut filters = self.active_exception_filters(&session.client.capabilities());
        if let Some(at) = filters.iter().position(|known| known == filter) {
            filters.remove(at);
        } else {
            filters.push(filter.to_owned());
        }
        let call = session::set_exception_breakpoints(&session.client, filters.clone());
        let id = session.id;
        self.debug.exception_filters = Some(filters);
        self.sync_exception_rows(cx);
        cx.spawn(async move |this, cx| {
            if let Err(error) = call.await {
                let _ = this.update(cx, |this, cx| this.debug_command_failed(id, &error, cx));
            }
        })
        .detach();
    }

    /// The program stopped on an exception: says which, and where it was raised.
    fn debug_exception_info(
        &mut self,
        id: u64,
        thread: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session_mut(id) else {
            return;
        };
        if !session
            .client
            .capabilities()
            .supports_exception_info_request
        {
            return;
        }
        let (client, epoch) = (session.client.clone(), session.epoch);
        cx.spawn_in(window, async move |this, cx| {
            let info = client
                .request::<ExceptionInfo>(&ThreadArguments { thread_id: thread })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Ok(info) = info else {
                    return;
                };
                if this
                    .session_mut(id)
                    .is_none_or(|session| session.epoch != epoch)
                {
                    return;
                }
                let text = exception_text(&info);
                this.debug
                    .panel
                    .update(cx, |panel, cx| panel.set_status(text.headline.clone(), cx));
                this.debug.console.update(cx, |console, cx| {
                    console.print(&text.full, Tone::Failure, cx);
                });
            });
        })
        .detach();
    }

    /// The adapter went away while the session was on.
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
    /// where it is.
    fn debug_stopped(
        &mut self,
        id: u64,
        stop: &StoppedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session_mut(id) else {
            return;
        };
        session.epoch += 1;
        let (client, epoch) = (session.client.clone(), session.epoch);
        let status = stopped_status(stop);
        session.phase = Phase::Stopped;
        self.debug.panel.update(cx, |panel, cx| {
            panel.set_phase(Phase::Stopped, Some(status), cx);
        });
        cx.notify();
        let wanted = stop.thread_id;
        if stop.reason == "exception"
            && let Some(thread) = wanted
        {
            self.debug_exception_info(id, thread, window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let read = read_stack(&client, wanted).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.debug_stack_read(id, epoch, read, window, cx);
            });
        })
        .detach();
    }

    /// The call stacks of a stop arrived: the frame that is user code is shown.
    fn debug_stack_read(
        &mut self,
        id: u64,
        epoch: u64,
        read: Result<(Vec<ThreadInfo>, Option<i64>), DapError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self
            .session_mut(id)
            .filter(|session| session.epoch == epoch)
        else {
            return;
        };
        let (threads, thread) = match read {
            Ok(read) => read,
            Err(error) => {
                let text = error.to_string();
                self.debug
                    .console
                    .update(cx, |console, cx| console.print(&text, Tone::Failure, cx));
                return;
            }
        };
        session.thread = thread;
        session.threads = threads;
        let frame = thread
            .and_then(|thread| {
                session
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
            })
            .map(|frame| frame.id);
        match frame {
            Some(frame) => self.debug_show_frame(frame, window, cx),
            None => self.sync_debug_stack(cx),
        }
    }

    /// Hands the panel the stack and the selection.
    fn sync_debug_stack(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &self.debug.session else {
            return;
        };
        let (threads, thread, frame) = (session.threads.clone(), session.thread, session.frame);
        self.debug
            .panel
            .update(cx, |panel, cx| panel.set_stack(threads, thread, frame, cx));
    }

    /// Looks at `frame_id` of the thread: opens its place in the editor and reads its variables.
    fn debug_show_frame(&mut self, frame_id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &mut self.debug.session else {
            return;
        };
        session.frame = Some(frame_id);
        let found = session
            .threads
            .iter()
            .find(|thread| Some(thread.id) == session.thread)
            .and_then(|thread| {
                let top = thread.frames.first().map(|frame| frame.id);
                thread
                    .frames
                    .iter()
                    .find(|frame| frame.id == frame_id)
                    .map(|frame| (frame.clone(), top == Some(frame_id)))
            });
        let (client, epoch, id) = (session.client.clone(), session.epoch, session.id);
        session.execution = found.as_ref().and_then(|(frame, current)| {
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
                this.debug_scopes_read(id, epoch, scopes, cx);
            });
        })
        .detach();
        self.debug_evaluate_watches(cx);
    }

    fn debug_scopes_read(
        &mut self,
        id: u64,
        epoch: u64,
        scopes: Result<Vec<ScopeInfo>, DapError>,
        cx: &mut Context<Self>,
    ) {
        if self
            .session_mut(id)
            .is_none_or(|session| session.epoch != epoch)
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
        if let Some(session) = &mut self.debug.session {
            session.thread = Some(thread);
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
        let Some(session) = &mut self.debug.session else {
            return;
        };
        session.thread = Some(thread);
        let frames = session
            .threads
            .iter()
            .find(|candidate| candidate.id == thread)
            .map(|candidate| candidate.frames.clone());
        match frames {
            Some(frames) if !frames.is_empty() => {
                self.debug_show_frame(frames[0].id, window, cx);
            }
            _ => {
                let (client, epoch, id) = (session.client.clone(), session.epoch, session.id);
                cx.spawn_in(window, async move |this, cx| {
                    let frames = read_frames(&client, thread).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.debug_thread_read(id, epoch, thread, frames, window, cx);
                    });
                })
                .detach();
            }
        }
    }

    fn debug_thread_read(
        &mut self,
        id: u64,
        epoch: u64,
        thread: i64,
        frames: Result<Vec<FrameInfo>, DapError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self
            .session_mut(id)
            .filter(|session| session.epoch == epoch)
        else {
            return;
        };
        let frames = frames.unwrap_or_default();
        let first = frames.first().map(|frame| frame.id);
        if let Some(known) = session
            .threads
            .iter_mut()
            .find(|candidate| candidate.id == thread)
        {
            known.frames = frames;
        }
        match first {
            Some(frame) => self.debug_show_frame(frame, window, cx),
            None => self.sync_debug_stack(cx),
        }
    }

    /// Reads the children of a variable for the panel.
    pub(super) fn debug_read_variables(&mut self, reference: i64, cx: &mut Context<Self>) {
        let Some(session) = &self.debug.session else {
            return;
        };
        let (client, epoch, id) = (session.client.clone(), session.epoch, session.id);
        cx.spawn(async move |this, cx| {
            let read = client
                .request::<Variables>(&VariablesArguments {
                    variables_reference: reference,
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .session_mut(id)
                    .is_none_or(|session| session.epoch != epoch)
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

    /// The program went on: what was shown of where it was goes.
    fn debug_resumed(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.debug.session {
            session.epoch += 1;
        }
        self.debug_phase(Phase::Running, None, cx);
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

    /// Asks the adapter to move the stopped thread with `R`, and shows the program as running
    /// until it says it stopped again.
    fn debug_move<R>(&mut self, cx: &mut Context<Self>)
    where
        R: vireo_dap::protocol::Request<Arguments = ThreadArguments> + 'static,
    {
        let Some(session) = &self.debug.session else {
            return;
        };
        if session.phase != Phase::Stopped {
            return;
        }
        let (client, id) = (session.client.clone(), session.id);
        let thread_id = session.thread.unwrap_or_default();
        self.debug_resumed(cx);
        let request = client.request::<R>(&ThreadArguments { thread_id });
        cx.spawn(async move |this, cx| {
            if let Err(error) = request.await {
                let _ = this.update(cx, |this, cx| this.debug_command_failed(id, &error, cx));
            }
        })
        .detach();
    }

    /// Stops the running program where it is.
    pub(super) fn pause_debugging(
        &mut self,
        _: &PauseDebugging,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = &self.debug.session else {
            return;
        };
        if session.phase != Phase::Running {
            return;
        }
        let (client, id) = (session.client.clone(), session.id);
        let known = session.thread;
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
                let _ = this.update(cx, |this, cx| this.debug_command_failed(id, &error, cx));
            }
        })
        .detach();
    }

    fn debug_command_failed(&mut self, id: u64, error: &DapError, cx: &mut Context<Self>) {
        if self.session_mut(id).is_none() {
            return;
        }
        let text = error.to_string();
        self.debug
            .console
            .update(cx, |console, cx| console.print(&text, Tone::Failure, cx));
    }

    // --- Breakpoints in the session --------------------------------------

    /// Sends the breakpoints of `path` to the adapter, when there is one, and takes what it
    /// made of them.
    pub(super) fn send_breakpoints(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(session) = &self.debug.session else {
            return;
        };
        if session.phase == Phase::Starting {
            // The handshake sends them all.
            return;
        }
        let (id, path) = (session.id, path.to_path_buf());
        let call = session::set_breakpoints(&session.client, &path, &self.debug.breakpoints);
        cx.spawn(async move |this, cx| {
            let answers: Result<Vec<Placed>, DapError> = call.await;
            let _ = this.update(cx, |this, cx| {
                if this.session_mut(id).is_none() {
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

    /// Where the program is stopped in `path`, for its editors to mark.
    pub(super) fn execution_mark(&self, path: &Path) -> Option<ExecutionMark> {
        let execution = self.debug.session.as_ref()?.execution.as_ref()?;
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
        let Some(session) = &self.debug.session else {
            self.debug.console.update(cx, |console, cx| {
                console.print(
                    "Start debugging to evaluate expressions.",
                    Tone::Failure,
                    cx,
                );
            });
            return;
        };
        let (client, frame_id) = (session.client.clone(), session.frame);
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
    fn debug_evaluate_watches(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &self.debug.session else {
            return;
        };
        let Some(frame_id) = session.frame.filter(|_| session.phase == Phase::Stopped) else {
            return;
        };
        let (client, epoch, id) = (session.client.clone(), session.epoch, session.id);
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
                    if this
                        .session_mut(id)
                        .is_none_or(|session| session.epoch != epoch)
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
        let Some(session) = &self.debug.session else {
            return false;
        };
        let (Phase::Stopped, Some(frame_id)) = (session.phase, session.frame) else {
            return false;
        };
        let buffer = editor.read(cx).editor().buffer();
        let point = buffer.offset_to_point(offset);
        let line = buffer.line(point.row).to_string();
        drop(buffer);
        let Some((_, expression)) = expression_at(&line, point.column) else {
            return false;
        };
        let (client, epoch, id) = (session.client.clone(), session.epoch, session.id);
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let value = client
                .request::<Evaluate>(&EvaluateArguments {
                    expression: expression.clone(),
                    frame_id: Some(frame_id),
                    context: "hover".to_owned(),
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let current = this
                    .session_mut(id)
                    .is_some_and(|session| session.epoch == epoch);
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
            name: thread.name,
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
}
