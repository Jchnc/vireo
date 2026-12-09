//! What the program does: it stops, it goes on, it steps, it ends.

use serde_json::{Value, json};

use super::Adapter;
use super::inspect::{Frame, Inspector};
use crate::expr;
use crate::jdwp::{
    Event, EventKind, EventSet, Location, Modifier, ObjectId, Step, Suspend, Value as JavaValue,
    kind,
};

/// Where the program stopped.
#[derive(Debug, Clone, Copy)]
pub struct Stop {
    /// The thread the editor looks at.
    pub thread: ObjectId,
    /// The exception, when the program stopped on one.
    pub exception: Option<ObjectId>,
}

/// Why the program stopped, as the editor is told.
struct Reason {
    name: &'static str,
    text: Option<String>,
    thread: ObjectId,
    breakpoints: Vec<i64>,
    exception: Option<ObjectId>,
}

/// The classes of the system, which a step does not go into.
const STEP_FILTERS: &[&str] = &[
    "java.*",
    "javax.*",
    "jdk.*",
    "sun.*",
    "com.sun.*",
    "kotlin.*",
    "kotlinx.*",
];

/// The threads the machine runs for itself, which nobody debugs.
pub const SYSTEM_THREADS: &[&str] = &[
    "Reference Handler",
    "Finalizer",
    "Signal Dispatcher",
    "Common-Cleaner",
    "Notification Thread",
    "Attach Listener",
    "Service Thread",
    "Monitor Deflation Thread",
    "C1 CompilerThread",
    "C2 CompilerThread",
    "Sweeper thread",
    "JDWP Transport Listener",
    "JDWP Event Helper Thread",
    "JDWP Command Reader",
    "Java2D Disposer",
];

fn thread_of(kind: &EventKind) -> Option<ObjectId> {
    match kind {
        EventKind::Breakpoint { thread, .. }
        | EventKind::Step { thread, .. }
        | EventKind::Exception { thread, .. }
        | EventKind::ClassPrepare { thread, .. }
        | EventKind::MethodExit { thread, .. }
        | EventKind::VmStart { thread } => Some(*thread),
        _ => None,
    }
}

impl Adapter {
    /// What the machine reports: stops the program when an event asks for it, and lets it go
    /// on otherwise, the way the machine stopped it.
    pub(super) fn events(&mut self, set: &EventSet) {
        let mut reason: Option<Reason> = None;
        let mut hold = false;
        let mut thread = None;
        for event in &set.events {
            thread = thread.or_else(|| thread_of(&event.kind));
            match &event.kind {
                EventKind::VmStart { .. } => {
                    if self.configured {
                        self.resume_machine();
                    } else {
                        self.waiting_at_start = true;
                    }
                    hold = true;
                }
                EventKind::VmDeath => {
                    self.closing.get_or_insert_with(std::time::Instant::now);
                    self.maybe_finish();
                    return;
                }
                EventKind::ClassPrepare {
                    type_tag,
                    type_id,
                    signature,
                    ..
                } => {
                    self.entry_prepared(event.request, *type_id);
                    self.class_loaded(signature, *type_id, *type_tag, true);
                }
                EventKind::Breakpoint { thread, .. } if self.entry_hit(event.request) => {
                    reason.get_or_insert(Reason {
                        name: "entry",
                        text: None,
                        thread: *thread,
                        breakpoints: Vec::new(),
                        exception: None,
                    });
                }
                EventKind::Breakpoint { thread, .. } if self.is_resume(event.request) => {
                    // A coroutine that was stepped over goes on: the step goes into its code.
                    if self.coroutine_resumed(event.request, *thread) {
                        hold = true;
                    }
                }
                EventKind::MethodExit { thread, at, value } => {
                    self.method_left(event.request, *thread, at, value);
                }
                EventKind::Breakpoint { thread, .. } => {
                    if let Some(id) = self.breakpoint_hit(event, *thread) {
                        let found = reason.get_or_insert(Reason {
                            name: "breakpoint",
                            text: None,
                            thread: *thread,
                            breakpoints: Vec::new(),
                            exception: None,
                        });
                        found.breakpoints.push(id);
                    }
                }
                EventKind::Step { thread, at } => {
                    // The lines the compiler adds to a coroutine are no lines to stop at.
                    if reason.is_none() && self.is_in_between(at) && self.step_on(*thread, at) {
                        hold = true;
                        continue;
                    }
                    reason.get_or_insert(Reason {
                        name: "step",
                        text: None,
                        thread: *thread,
                        breakpoints: Vec::new(),
                        exception: None,
                    });
                }
                EventKind::Exception {
                    thread, exception, ..
                } => {
                    let text = self.describe_exception(*thread, *exception);
                    reason.get_or_insert(Reason {
                        name: "exception",
                        text: Some(text),
                        thread: *thread,
                        breakpoints: Vec::new(),
                        exception: Some(*exception),
                    });
                }
                _ => {}
            }
        }
        if let Some(reason) = reason {
            self.stop(&reason);
        } else if !hold && !set.resumed {
            self.release(set.suspend, thread);
        }
    }

    /// Lets the machine go on as it was stopped by an event: all of it, or a thread.
    fn release(&mut self, suspend: Suspend, thread: Option<ObjectId>) {
        let Some(vm) = &self.vm else {
            return;
        };
        let _ = match (suspend, thread) {
            (Suspend::All, _) => vm.conn.resume_all(),
            (Suspend::Thread, Some(thread)) => vm.conn.resume_thread(thread),
            _ => Ok(()),
        };
    }

    pub(super) fn resume_machine(&mut self) {
        if let Some(vm) = &self.vm {
            let _ = vm.conn.resume_all();
        }
    }

    /// Tells the editor the program stopped.
    fn stop(&mut self, reason: &Reason) {
        // Another thread stopped while the program was stopped already: the editor looks at
        // the first, and the machine has to be let go as many times as it was stopped.
        if self.stopped.is_some() {
            self.suspensions += 1;
            return;
        }
        self.suspensions = 1;
        self.handles.clear();
        self.clear_step();
        self.end_watch();
        self.stopped = Some(Stop {
            thread: reason.thread,
            exception: reason.exception,
        });
        let mut body = json!({
            "reason": reason.name,
            "threadId": reason.thread,
            "allThreadsStopped": true,
        });
        if let Some(text) = &reason.text {
            body["description"] = json!(format!("Paused on exception: {text}"));
            body["text"] = json!(text);
        }
        if !reason.breakpoints.is_empty() {
            body["hitBreakpointIds"] = json!(reason.breakpoints);
        }
        self.out.event("stopped", body);
    }

    /// The frame on top of a stopped thread.
    pub(super) fn top_frame(&mut self, thread: ObjectId) -> Option<Frame> {
        let vm = self.vm.as_ref()?;
        let (id, at) = vm
            .conn
            .frames(thread, 0, Some(1))
            .ok()?
            .into_iter()
            .next()?;
        Some(Frame { depth: 0, id, at })
    }

    /// Works out an expression in a frame of a thread.
    pub(super) fn eval_in(
        &mut self,
        thread: ObjectId,
        frame: Option<Frame>,
        text: &str,
    ) -> Result<JavaValue, String> {
        let parsed = expr::parse(text)?;
        let mut inspector = Inspector {
            vm: self
                .vm
                .as_mut()
                .ok_or("There is no program being debugged.")?,
            thread,
            frame,
        };
        expr::evaluate(&parsed, &mut inspector)
    }

    /// Whether a hit of a breakpoint stops the program: the id of the breakpoint when it
    /// does. A breakpoint with a message to log only logs it.
    fn breakpoint_hit(&mut self, event: &Event, thread: ObjectId) -> Option<i64> {
        let (at, index) = self.breakpoints.by_request(event.request)?;
        let item = &self.breakpoints.files[at].items[index];
        let (condition, log, id) = (item.condition.clone(), item.log.clone(), item.id);
        let frame = self.top_frame(thread);
        if let Some(condition) = condition {
            match self.eval_in(thread, frame, &condition) {
                Ok(JavaValue::Boolean(false)) => return None,
                Ok(_) => {}
                Err(error) => {
                    // A condition that cannot be worked out stops, so that it can be fixed.
                    self.out.output(
                        "console",
                        &format!("The condition \"{condition}\" failed: {error}\n"),
                    );
                }
            }
        }
        let item = &mut self.breakpoints.files[at].items[index];
        item.hits += 1;
        if item.hit.is_some_and(|hit| !hit.counts(item.hits)) {
            return None;
        }
        if let Some(message) = log {
            let text = self.format_log(thread, frame, &message);
            self.out.output("console", &format!("{text}\n"));
            return None;
        }
        Some(id)
    }

    /// A message of a logpoint with its `{expressions}` worked out.
    fn format_log(&mut self, thread: ObjectId, frame: Option<Frame>, message: &str) -> String {
        let mut out = String::new();
        let mut rest = message;
        while let Some((before, after)) = rest.split_once('{') {
            out.push_str(before);
            let Some((expression, tail)) = after.split_once('}') else {
                out.push('{');
                out.push_str(after);
                return out;
            };
            let shown = match self.eval_in(thread, frame, expression) {
                Ok(value) => self.plain_text(thread, frame, &value),
                Err(error) => format!("<{error}>"),
            };
            out.push_str(&shown);
            rest = tail;
        }
        out.push_str(rest);
        out
    }

    /// How a value is written in a message: strings without quotes.
    fn plain_text(&mut self, thread: ObjectId, frame: Option<Frame>, value: &JavaValue) -> String {
        let Ok(mut inspector) = self.inspector_for(thread, frame) else {
            return String::new();
        };
        expr::Target::text(&mut inspector, value).unwrap_or_else(|error| format!("<{error}>"))
    }

    /// What an exception says: its class and its message.
    fn describe_exception(&mut self, thread: ObjectId, exception: ObjectId) -> String {
        let Ok(mut inspector) = self.inspector_for(thread, None) else {
            return "an exception".to_owned();
        };
        let name = inspector
            .vm
            .conn
            .object_type(exception)
            .and_then(|(_, class)| inspector.vm.name(class))
            .unwrap_or_else(|_| "an exception".to_owned());
        match inspector.message_of(exception) {
            Some(message) => format!("{name}: {message}"),
            None => name,
        }
    }

    /// Cancels the step that is in progress.
    pub(super) fn clear_step(&mut self) {
        if let (Some(request), Some(vm)) = (self.step_request.take(), &self.vm) {
            let _ = vm.conn.clear_event(kind::STEP, request);
        }
    }

    pub(super) fn resume(&mut self, _arguments: &Value) -> Result<Value, String> {
        self.go_on()?;
        Ok(json!({"allThreadsContinued": true}))
    }

    /// Lets the program run: the machine is let go as often as it was stopped.
    fn go_on(&mut self) -> Result<(), String> {
        self.apply_changes();
        self.handles.clear();
        self.stopped = None;
        self.clear_step();
        self.end_watch();
        let times = std::mem::take(&mut self.suspensions).max(1);
        let vm = self.vm_ref()?;
        for _ in 0..times {
            vm.conn.resume_all().map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    pub(super) fn step(&mut self, arguments: &Value, how: Step) -> Result<Value, String> {
        let thread = arguments["threadId"]
            .as_u64()
            .ok_or("The step has no thread.")?;
        self.apply_changes();
        self.handles.clear();
        self.stopped = None;
        self.clear_step();
        self.end_watch();
        // Out of a coroutine, as over its end, goes on where the coroutine that called it does.
        if matches!(how, Step::Over | Step::Out) {
            self.begin_watch(thread);
        }
        let times = std::mem::take(&mut self.suspensions).max(1);
        let request = self.request_step(thread, how)?;
        let vm = self.vm_ref()?;
        for _ in 0..times {
            vm.conn.resume_all().map_err(|error| error.to_string())?;
        }
        self.step_request = Some(request);
        Ok(Value::Null)
    }

    /// Asks the machine for one step of `thread`, outside what belongs to the system.
    pub(super) fn request_step(&mut self, thread: ObjectId, how: Step) -> Result<i32, String> {
        let mut modifiers = vec![Modifier::Step { thread, step: how }];
        modifiers.extend(
            STEP_FILTERS
                .iter()
                .map(|pattern| Modifier::ClassExclude((*pattern).to_owned())),
        );
        // The count goes last, since a count takes the events that passed the filters before it.
        modifiers.push(Modifier::Count(1));
        self.vm_ref()?
            .conn
            .request_events(kind::STEP, Suspend::All, &modifiers)
            .map_err(|error| error.to_string())
    }

    /// Goes on from where a step ended, to the next line, as that step went: the step did not end
    /// where it should. Code without lines is stepped by its instructions, which has to go into
    /// the calls it makes to get anywhere. Whether the program was let go.
    pub(super) fn step_on(&mut self, thread: ObjectId, at: &Location) -> bool {
        self.clear_step();
        let how = if self.has_lines(at) {
            Step::Over
        } else {
            Step::Into
        };
        let Ok(request) = self.request_step(thread, how) else {
            return false;
        };
        self.step_request = Some(request);
        self.resume_machine();
        true
    }

    /// Whether the method at `at` has lines.
    fn has_lines(&mut self, at: &Location) -> bool {
        self.vm
            .as_mut()
            .is_some_and(|vm| !vm.lines(at.type_id, at.method).lines.is_empty())
    }

    pub(super) fn pause(&mut self, _arguments: &Value) -> Result<Value, String> {
        let vm = self.vm_ref()?;
        vm.conn.suspend_all().map_err(|error| error.to_string())?;
        let threads = vm.conn.all_threads().map_err(|error| error.to_string())?;
        let mut chosen = None;
        for thread in threads {
            let name = vm.conn.thread_name(thread).unwrap_or_default();
            if SYSTEM_THREADS.iter().any(|system| name.starts_with(system)) {
                continue;
            }
            let has_frames = vm.conn.frame_count(thread).is_ok_and(|count| count > 0);
            if has_frames && (name == "main" || chosen.is_none()) {
                chosen = Some(thread);
                if name == "main" {
                    break;
                }
            }
        }
        let thread = chosen.ok_or("No thread is running Java code.")?;
        self.stop(&Reason {
            name: "pause",
            text: None,
            thread,
            breakpoints: Vec::new(),
            exception: None,
        });
        Ok(Value::Null)
    }
}
