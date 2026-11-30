//! One Luau VM on its own thread.

use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::time::{Duration, Instant};

use mlua::{Error, Function, Lua, LuaOptions, Result, StdLib, Table, VmState};

use crate::api::{self, ApiContext, Registry};
use crate::extension::Extension;
use crate::host::{CommandContext, Event, Limits, Request, RequestSink};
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
}

pub(crate) struct WorkerSpec {
    pub extension: Extension,
    pub sink: RequestSink,
    pub limits: Limits,
    pub cancel: Arc<AtomicBool>,
}

/// Thread body: builds the VM, tells the host whether that worked, runs the
/// entry script, then serves jobs until the host drops the channel.
pub(crate) fn run(
    spec: WorkerSpec,
    jobs: &Receiver<Job>,
    ready: &SyncSender<std::result::Result<(), String>>,
) {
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
    vm.flush_views();
    for job in jobs {
        if vm.budget.cancel.load(Ordering::Relaxed) {
            break;
        }
        match job {
            Job::Command { id, context } => vm.run_command(&id, &context),
            Job::Event(event) => vm.dispatch_event(&event),
            Job::View { view, event, seq } => vm.run_view_event(&view, event, seq),
        }
        vm.flush_views();
    }
}

struct Vm {
    lua: Lua,
    registry: Registry,
    budget: Arc<Budget>,
    extension: Extension,
    sink: RequestSink,
    time_limit: Duration,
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

        let manifest = &spec.extension.manifest;
        let context = Arc::new(ApiContext {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            declared_commands: manifest.commands.iter().map(|c| c.id.clone()).collect(),
            declared_views: manifest.views.iter().map(|v| v.id.clone()).collect(),
            dir: spec.extension.dir.clone(),
            sink: Arc::clone(&spec.sink),
        });
        let registry = api::install(&lua, &context)?;
        lua.sandbox(true)?;

        let budget = Arc::new(Budget::new(spec.cancel));
        let interrupt = Arc::clone(&budget);
        lua.set_interrupt(move |_| interrupt.check());

        Ok(Self {
            lua,
            registry,
            budget,
            extension: spec.extension,
            sink: spec.sink,
            time_limit: spec.limits.time_budget,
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
        self.guarded(&format!("command `{id}`"), || {
            let Some(handler) = self.registry.commands.get::<Option<Function>>(id)? else {
                return Err(Error::runtime("the script did not register this command"));
            };
            handler.call::<()>(self.command_table(context)?)
        });
    }

    fn dispatch_event(&self, event: &Event) {
        let (name, file, language) = match event {
            Event::Saved { file, language } => ("save", file, language),
            Event::Opened { file, language } => ("open", file, language),
        };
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
            self.guarded(&format!("`{name}` handler"), || {
                let table = self.lua.create_table()?;
                table.set("file", file.as_str())?;
                table.set("language", language.as_deref())?;
                handler.call::<()>(table)
            });
        }
    }

    fn run_view_event(&self, view: &str, event: ViewEvent, seq: u64) {
        self.guarded(&format!("view `{view}`"), || {
            self.registry.views.event(view, event, seq)
        });
    }

    /// Draws the views that changed and tells the interface. Each view gets
    /// its own time budget, and a failure is shown by the view itself.
    fn flush_views(&self) {
        for id in self.registry.views.due() {
            self.guarded(&format!("view `{id}`"), || {
                self.registry.views.flush(&id);
                Ok(())
            });
        }
    }

    fn command_table(&self, context: &CommandContext) -> Result<Table> {
        let table = self.lua.create_table()?;
        table.set("file", context.file.as_deref())?;
        table.set("language", context.language.as_deref())?;
        table.set("selection", context.selection.as_str())?;
        table.set("text", context.text.as_deref())?;
        Ok(table)
    }

    /// Runs one entry into Lua under the time budget and reports failures.
    fn guarded(&self, what: &str, run: impl FnOnce() -> Result<()>) {
        self.budget.arm(self.time_limit);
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
        let message = format!("{what} failed: {}", describe(&error));
        tracing::warn!("[{id}] {message}");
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
