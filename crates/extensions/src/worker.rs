//! One Luau VM on its own thread.

use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender};
use std::time::{Duration, Instant};

use mlua::{Error, Function, Lua, LuaOptions, Result, StdLib, Table, VmState};
use serde_json::Value;
use vireo_fs::PathChange;

use crate::api::{self, ApiContext, Call, ConfigJob, ProvideJob, Registry};
use crate::debuggers::DebugEvent;
use crate::extension::Extension;
use crate::host::{CommandContext, Event, EventKind, Interest, Limits, Request, RequestSink};
use crate::profile::{HoldSources, Profiler};
use crate::snapshot::Shared;
use crate::system::{TerminalEvent, TestRequest};
use crate::ui::ViewEvent;

/// Work queued for an extension's thread.
pub(crate) enum Job {
    Command {
        id: String,
        context: CommandContext,
    },
    Event(Arc<Event>),
    View {
        view: String,
        event: ViewEvent,
        seq: u64,
    },
    /// What a web page posted.
    Web {
        key: String,
        message: Value,
    },
    /// The document of a page was changed by something other than the script.
    Document {
        key: String,
    },
    /// The tab of a page was closed.
    PageClosed {
        key: String,
    },
    /// A question for a language provider.
    Provide(Box<ProvideJob>),
    /// A setting changed to this value.
    Setting {
        key: String,
        value: Value,
    },
    /// The answer to a question the script asked.
    Answer {
        id: u64,
        answer: std::result::Result<Value, String>,
    },
    /// A timer of the script is due.
    Timer {
        id: u64,
        repeat: bool,
    },
    /// Files of the open folders changed.
    Files(Arc<Vec<PathChange>>),
    /// A terminal the script started printed lines or ended.
    Terminal {
        id: u64,
        event: TerminalEvent,
    },
    /// The person cancelled a progress notice.
    Cancel(u64),
    /// Another extension calls a function this one exports.
    Call(Call),
    /// The Testing view asks a provider of this extension for something.
    Test {
        provider: String,
        request: TestRequest,
    },
    /// A configuration of one of the extension's debuggers is about to start a session.
    DebugConfig(Box<ConfigJob>),
    /// Something happened in a session of one of the extension's debuggers.
    Debug(DebugEvent),
    /// Ends the thread; the queue stays open while the VM can still send to itself.
    Stop,
}

pub(crate) struct WorkerSpec {
    pub extension: Extension,
    pub sink: RequestSink,
    pub limits: Limits,
    pub cancel: Arc<AtomicBool>,
    pub shared: Arc<Shared>,
    pub interest: Arc<Interest>,
    pub profiler: Arc<Profiler>,
    /// The queue the thread reads, for answers that come from other threads.
    pub jobs: Sender<Job>,
}

/// Thread body: builds the VM, tells the host whether that worked, runs the
/// entry script, then serves jobs until the host says stop.
pub(crate) fn run(
    spec: WorkerSpec,
    jobs: &Receiver<Job>,
    ready: &SyncSender<std::result::Result<(), String>>,
) {
    let started = Instant::now();
    let vm = match Vm::new(spec) {
        Ok(vm) => vm,
        Err(error) => {
            // The host may already have given up waiting; nothing else to do.
            let _ = ready.send(Err(describe(&error)));
            return;
        }
    };
    let _ = ready.send(Ok(()));

    vm.run_main();
    vm.interest.start();
    vm.profiler.activated(started.elapsed());
    vm.profiler.memory(vm.lua.used_memory());
    vm.flush_views();
    for job in jobs {
        if vm.budget.cancel.load(Ordering::Relaxed) {
            break;
        }
        match job {
            Job::Command { id, context } => vm.run_command(&id, &context),
            Job::Event(event) => vm.dispatch_event(&event),
            Job::View { view, event, seq } => vm.run_view_event(&view, event, seq),
            Job::Web { key, message } => vm.run_web_message(&key, &message),
            Job::Document { key } => vm.run_document_changed(&key),
            Job::PageClosed { key } => vm.run_page_closed(&key),
            Job::Provide(job) => vm.run_provider(*job),
            Job::Setting { key, value } => vm.dispatch_setting(&key, &value),
            Job::Answer { id, answer } => vm.deliver(id, answer),
            Job::Timer { id, repeat } => vm.run_timer(id, repeat),
            Job::Files(changes) => vm.run_files(&changes),
            Job::Terminal { id, event } => vm.run_terminal(id, event),
            Job::Cancel(id) => vm.run_cancel(id),
            Job::Call(call) => vm.run_call(call),
            Job::Test { provider, request } => vm.run_test(&provider, request),
            Job::DebugConfig(job) => vm.run_debug_config(*job),
            Job::Debug(event) => vm.run_debug_event(&event),
            Job::Stop => break,
        }
        vm.flush_views();
    }
    vm.registry.timers.close();
}

struct Vm {
    lua: Lua,
    registry: Registry,
    env: api::Env,
    shared: Arc<Shared>,
    budget: Arc<Budget>,
    extension: Extension,
    sink: RequestSink,
    interest: Arc<Interest>,
    profiler: Arc<Profiler>,
    time_limit: Duration,
    /// What counts as a slow call, and how many make a warning.
    slow: (Duration, u32),
}

impl Vm {
    fn new(spec: WorkerSpec) -> Result<Self> {
        // Luau's `debug` and mlua's `package`/`io` stand-ins stay unloaded; the
        // rest is deterministic and has no way out of the VM.
        let libs = StdLib::COROUTINE
            | StdLib::TABLE
            | StdLib::OS
            | StdLib::STRING
            | StdLib::UTF8
            | StdLib::BIT
            | StdLib::MATH
            | StdLib::BUFFER
            | StdLib::VECTOR;
        let lua = Lua::new_with(libs, LuaOptions::default())?;
        lua.set_memory_limit(spec.limits.memory_bytes)?;

        let context = Arc::new(ApiContext::new(&spec));
        let registry = api::install(&lua, &context, &spec.interest)?;
        let env = api::Env::new(&context, &registry.pending, &registry.listeners);
        lua.sandbox(true)?;

        spec.profiler.hold_from(HoldSources {
            views: registry.views.clone(),
            timers: Arc::clone(&registry.timers),
            watches: Arc::clone(&registry.watches),
        });
        let budget = Arc::new(Budget::new(spec.cancel));
        let interrupt = Arc::clone(&budget);
        lua.set_interrupt(move |_| interrupt.check());

        Ok(Self {
            lua,
            registry,
            env,
            shared: spec.shared,
            budget,
            extension: spec.extension,
            sink: spec.sink,
            interest: spec.interest,
            profiler: spec.profiler,
            time_limit: spec.limits.time_budget,
            slow: (spec.limits.slow_call, spec.limits.slow_limit),
        })
    }

    fn run_main(&self) {
        let Some(path) = self.extension.main_path() else {
            return;
        };
        let name = self.extension.manifest.main.clone().unwrap_or_default();
        self.guarded("main script", || {
            let source = fs::read(&path).map_err(Error::external)?;
            self.lua
                .load(source)
                .set_name(format!("={}/{name}", self.extension.manifest.id))
                .exec()
        });
    }

    fn run_command(&self, id: &str, context: &CommandContext) {
        self.call(&format!("command `{id}`"), || {
            let Some(handler) = self.registry.commands.get::<Option<Function>>(id)? else {
                return Err(Error::runtime("the script did not register this command"));
            };
            handler.call::<()>(self.command_table(context)?)
        });
    }

    /// Runs a provider for a question that is still wanted, with what is left of its deadline
    /// as the time budget. A question that waited too long in the queue is dropped unasked,
    /// which ends the wait of whoever holds its answer.
    fn run_provider(&self, job: ProvideJob) {
        if job.request.cancel.is_cancelled() {
            return;
        }
        let Some(left) = job
            .deadline_at
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
        else {
            return;
        };
        let what = format!("`{}` provider", job.kind.name());
        self.call_within(left.min(self.time_limit), &what, || {
            api::provide(&self.lua, &self.registry, job)
        });
    }

    fn dispatch_event(&self, event: &Event) {
        let kind = event.kind();
        // Cleared first: an event that arrives while the handlers run is
        // not lost, it waits for them to finish.
        self.interest.dequeue(kind);
        let (file, language) = event.payload();
        self.call_handlers(kind.name(), |table| {
            table.set("file", file)?;
            table.set("language", language)
        });
    }

    fn dispatch_setting(&self, key: &str, value: &Value) {
        self.call_handlers("setting", |table| {
            table.set("key", key)?;
            table.set("value", api::json_to_lua(&self.lua, value)?)
        });
    }

    /// Calls every handler subscribed to `name` with a table `fill` builds.
    fn call_handlers(&self, name: &str, fill: impl Fn(&Table) -> Result<()>) {
        let handlers: Vec<Function> = self
            .registry
            .handlers
            .get::<Table>(name)
            .and_then(|list| {
                list.sequence_values::<Function>()
                    .collect::<Result<Vec<_>>>()
            })
            .unwrap_or_default();
        // Each handler gets its own budget so one slow subscriber cannot starve the next.
        for handler in handlers {
            self.call(&format!("`{name}` handler"), || {
                let table = self.lua.create_table()?;
                fill(&table)?;
                handler.call::<()>(table)
            });
        }
    }

    fn run_view_event(&self, view: &str, event: ViewEvent, seq: u64) {
        self.call(&format!("view `{view}`"), || {
            self.registry.views.event(&self.lua, view, event, seq)
        });
    }

    fn run_web_message(&self, key: &str, message: &Value) {
        self.call(&format!("web page `{key}`"), || {
            self.registry.views.web_message(&self.lua, key, message)
        });
    }

    fn run_document_changed(&self, key: &str) {
        self.call(&format!("page `{key}`"), || {
            self.registry.views.document_changed(&self.lua, key)
        });
    }

    fn run_page_closed(&self, key: &str) {
        self.call(&format!("page `{key}`"), || {
            self.registry.views.page_closed(key)
        });
    }

    /// Draws the views that changed and tells the interface. Each view gets
    /// its own time budget, and a failure is shown by the view itself.
    fn flush_views(&self) {
        for id in self.registry.views.due() {
            self.call(&format!("view `{id}`"), || {
                self.registry.views.flush(&id);
                Ok(())
            });
        }
    }

    /// Hands an answer to the callback that waits for it.
    fn deliver(&self, id: u64, answer: std::result::Result<Value, String>) {
        self.call("a callback", || {
            let Some(callback) = api::take_callback(&self.registry, id)? else {
                return Ok(());
            };
            callback.call(&self.lua, answer)
        });
    }

    /// Calls the function that waits under `id`, which a timer or a notice kept.
    fn run_listener(
        &self,
        what: &str,
        id: u64,
        forget: bool,
        arg: impl FnOnce(&Lua) -> Result<mlua::MultiValue>,
    ) {
        self.call(what, || {
            let mlua::Value::Function(function) = api::listener(&self.registry, id)? else {
                return Ok(());
            };
            if forget {
                self.registry.listeners.set(id, mlua::Value::Nil)?;
            }
            function.call::<()>(arg(&self.lua)?)
        });
    }

    fn run_timer(&self, id: u64, repeat: bool) {
        if repeat {
            self.registry.timers.taken(id);
        }
        self.run_listener("a timer", id, !repeat, |_| Ok(mlua::MultiValue::new()));
    }

    fn run_cancel(&self, id: u64) {
        self.run_listener("a cancel handler", id, false, |_| {
            Ok(mlua::MultiValue::new())
        });
    }

    /// Tells every watch the changes that match its globs.
    fn run_files(&self, changes: &[PathChange]) {
        let folders = self.shared.folder_list();
        let watches: Vec<u64> = self
            .registry
            .watches
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|(id, _)| *id)
            .collect();
        for id in watches {
            let matching: Vec<&PathChange> = self
                .registry
                .watches
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .find(|(watch, _)| *watch == id)
                .map(|(_, watch)| watch.matching(&folders, changes))
                .unwrap_or_default();
            if matching.is_empty() {
                continue;
            }
            self.run_listener("a file watcher", id, false, |lua| {
                let list = lua.create_table()?;
                for change in matching {
                    let entry = lua.create_table()?;
                    entry.set("path", change.path.display().to_string())?;
                    entry.set("kind", api::kind_name(change.kind))?;
                    list.push(entry)?;
                }
                Ok(mlua::MultiValue::from_iter([mlua::Value::Table(list)]))
            });
        }
    }

    fn run_terminal(&self, id: u64, event: TerminalEvent) {
        self.call("a terminal handler", || {
            let mlua::Value::Table(handlers) = api::listener(&self.registry, id)? else {
                return Ok(());
            };
            match event {
                TerminalEvent::Output(lines) => {
                    if let Some(function) = handlers.get::<Option<Function>>("output")? {
                        function.call::<()>(lines)?;
                    }
                }
                TerminalEvent::Exited(code) => {
                    self.registry.listeners.set(id, mlua::Value::Nil)?;
                    self.profiler.terminal(false);
                    if let Some(function) = handlers.get::<Option<Function>>("exit")? {
                        function.call::<()>(code)?;
                    }
                }
            }
            Ok(())
        });
    }

    fn run_call(&self, call: Call) {
        let id = &self.extension.manifest.id;
        self.call("an exported function", || {
            api::serve_call(&self.lua, &self.registry, id, call)
        });
    }

    fn run_test(&self, provider: &str, request: TestRequest) {
        self.call(&format!("test provider `{provider}`"), || {
            api::serve_test(&self.lua, &self.env, &self.registry, provider, request)
        });
    }

    fn run_debug_config(&self, job: ConfigJob) {
        let what = format!("configuration provider of `{}`", job.kind);
        self.call(&what, || {
            api::resolve_debug_config(&self.lua, &self.registry, job)
        });
    }

    fn run_debug_event(&self, event: &DebugEvent) {
        let name = api::debug_event_name(event);
        let handlers: Vec<Function> = self
            .registry
            .debug_handlers
            .get::<Table>(name)
            .and_then(|list| {
                list.sequence_values::<Function>()
                    .collect::<Result<Vec<_>>>()
            })
            .unwrap_or_default();
        for handler in handlers {
            self.call(&format!("`{name}` debug handler"), || {
                handler.call::<()>(api::debug_event_table(&self.lua, event)?)
            });
        }
    }

    fn command_table(&self, context: &CommandContext) -> Result<Table> {
        let table = self.lua.create_table()?;
        table.set("file", context.file.as_deref())?;
        table.set("language", context.language.as_deref())?;
        table.set("selection", context.selection.as_str())?;
        table.set("text", context.text.as_deref())?;
        if let Some(args) = &context.args {
            table.set("args", api::json_to_lua(&self.lua, args)?)?;
        }
        Ok(table)
    }

    /// [`Self::guarded`] for entries that count in the profile.
    fn call(&self, what: &str, run: impl FnOnce() -> Result<()>) {
        self.call_within(self.time_limit, what, run);
    }

    /// [`Self::call`] with a time budget other than the extension's.
    fn call_within(&self, limit: Duration, what: &str, run: impl FnOnce() -> Result<()>) {
        let started = Instant::now();
        self.guarded_within(limit, what, run);
        let warn = self
            .profiler
            .call(what, started.elapsed(), self.lua.used_memory(), self.slow);
        if let Some(calls) = warn {
            (self.sink)(Request::SlowExtension {
                extension: self.extension.manifest.id.clone(),
                calls,
            });
        }
    }

    /// Runs one entry into Lua under the time budget and reports failures.
    fn guarded(&self, what: &str, run: impl FnOnce() -> Result<()>) {
        self.guarded_within(self.time_limit, what, run);
    }

    fn guarded_within(&self, limit: Duration, what: &str, run: impl FnOnce() -> Result<()>) {
        self.budget.arm(limit);
        let result = run();
        self.budget.disarm();
        let Err(error) = result else {
            return;
        };
        // A failed job can leave a large heap behind; reclaim it so the
        // next job starts with room under the memory limit.
        let _ = self.lua.gc_collect();
        if self.budget.cancel.load(Ordering::Relaxed) {
            return;
        }
        let id = &self.extension.manifest.id;
        let described = describe(&error);
        let message = match crate::hints::permission_hint(
            &described,
            &self.extension.manifest,
            &self.extension.dir,
        ) {
            Some(hint) => format!("{what} failed: {described}. {hint}"),
            None => format!("{what} failed: {described}"),
        };
        tracing::warn!("[{id}] {message}");
        self.profiler.error(&message);
        (self.sink)(Request::ScriptError {
            extension: id.clone(),
            message,
        });
    }
}

/// Wall-clock deadline for the current entry into Lua, checked from the VM's
/// interrupt callback.
struct Budget {
    start: Instant,
    deadline_ns: AtomicU64,
    expired: AtomicBool,
    ticks: AtomicU32,
    limit: AtomicU64,
    cancel: Arc<AtomicBool>,
}

impl Budget {
    const NO_DEADLINE: u64 = u64::MAX;
    /// The clock is read once per this many interrupts; reading it on every
    /// loop iteration would dominate tight scripts.
    const CLOCK_EVERY: u32 = 64;

    fn new(cancel: Arc<AtomicBool>) -> Self {
        Self {
            start: Instant::now(),
            deadline_ns: AtomicU64::new(Self::NO_DEADLINE),
            expired: AtomicBool::new(false),
            ticks: AtomicU32::new(0),
            limit: AtomicU64::new(0),
            cancel,
        }
    }

    fn now_ns(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_nanos()).unwrap_or(u64::MAX - 1)
    }

    fn arm(&self, limit: Duration) {
        let limit_ns = u64::try_from(limit.as_nanos()).unwrap_or(u64::MAX / 2);
        self.limit.store(limit_ns, Ordering::Relaxed);
        self.expired.store(false, Ordering::Relaxed);
        self.deadline_ns
            .store(self.now_ns().saturating_add(limit_ns), Ordering::Relaxed);
    }

    fn disarm(&self) {
        self.deadline_ns.store(Self::NO_DEADLINE, Ordering::Relaxed);
        self.expired.store(false, Ordering::Relaxed);
    }

    /// Once the deadline passes every later check fails too, so a script that
    /// catches the error with `pcall` cannot keep running.
    fn check(&self) -> Result<VmState> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Error::runtime("the extension is shutting down"));
        }
        if !self.expired.load(Ordering::Relaxed) {
            let tick = self.ticks.fetch_add(1, Ordering::Relaxed);
            if !tick.is_multiple_of(Self::CLOCK_EVERY)
                || self.now_ns() < self.deadline_ns.load(Ordering::Relaxed)
            {
                return Ok(VmState::Continue);
            }
            self.expired.store(true, Ordering::Relaxed);
        }
        let limit = Duration::from_nanos(self.limit.load(Ordering::Relaxed));
        Err(Error::runtime(format!(
            "script exceeded its time budget of {limit:?}"
        )))
    }
}

/// The message of the innermost error, without Lua's stack traceback.
pub(crate) fn describe(error: &Error) -> String {
    match error {
        Error::CallbackError { cause, .. } | Error::WithContext { cause, .. } => describe(cause),
        Error::RuntimeError(message) => strip_traceback(message).to_owned(),
        Error::SyntaxError { message, .. } => format!("syntax error: {}", strip_traceback(message)),
        Error::MemoryError(_) => "out of memory (the extension hit its memory limit)".to_owned(),
        other => other.to_string(),
    }
}

fn strip_traceback(message: &str) -> &str {
    message
        .split_once("\nstack traceback")
        .map_or(message, |(head, _)| head)
        .trim_end()
}

impl EventKind {
    /// The kind a script subscribes to by `name`.
    pub(crate) fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}
