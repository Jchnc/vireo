use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::error::ExtensionError;
use crate::extension::Extension;
use crate::manifest::Activation;
use crate::ui::{ViewEvent, ViewUpdate};
use crate::worker::{self, Job, WorkerSpec};

/// Largest document sent to a command as `ctx.text`; bigger ones are omitted.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;

/// Stack of each extension thread; Luau recurses natively when compiling.
const WORKER_STACK_BYTES: usize = 4 * 1024 * 1024;

pub(crate) type RequestSink = Arc<dyn Fn(Request) + Send + Sync>;

/// Severity of a message shown by `vireo.window.show_message`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Level {
    /// Plain information.
    #[default]
    Info,
    /// Something the user may want to act on.
    Warning,
    /// Something failed.
    Error,
}

/// What a script asks the interface to do. Delivered on the extension's own
/// thread, so handlers must forward to the UI thread instead of working inline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Show a notification.
    ShowMessage {
        /// Extension id.
        extension: String,
        /// Severity.
        level: Level,
        /// Message body.
        text: String,
    },
    /// Set or clear (`text: None`) a status bar item.
    SetStatus {
        /// Extension id.
        extension: String,
        /// Item key, unique per extension.
        key: String,
        /// New text; `None` removes the item.
        text: Option<String>,
    },
    /// Insert text at the cursor of the active editor.
    InsertText(String),
    /// Replace the selection of the active editor.
    ReplaceSelection(String),
    /// Open a file in the workspace.
    OpenFile(String),
    /// A view's tree changed, or its render function failed.
    ViewUpdate(ViewUpdate),
    /// A script failed or ran out of time or memory; the extension stays usable.
    ScriptError {
        /// Extension id.
        extension: String,
        /// Short description without a stack trace.
        message: String,
    },
}

/// Editor state passed to a command handler as `ctx`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandContext {
    /// Path of the active file.
    pub file: Option<String>,
    /// Language of the active file as Vireo names it.
    pub language: Option<String>,
    /// Selected text; empty when there is no selection.
    pub selection: String,
    /// The whole document. Dropped when larger than [`MAX_TEXT_BYTES`].
    pub text: Option<String>,
}

/// Editor events a script can subscribe to with `vireo.on`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A file was saved.
    Saved {
        /// Path of the file.
        file: String,
        /// Language of the file, if detected.
        language: Option<String>,
    },
    /// A file was opened.
    Opened {
        /// Path of the file.
        file: String,
        /// Language of the file, if detected.
        language: Option<String>,
    },
}

impl Event {
    fn activates(&self, activation: &Activation) -> bool {
        let language = match self {
            Self::Saved { language, .. } => {
                if matches!(activation, Activation::OnSave) {
                    return true;
                }
                language
            }
            Self::Opened { language, .. } => language,
        };
        match (activation, language) {
            (Activation::OnLanguage(wanted), Some(actual)) => wanted.eq_ignore_ascii_case(actual),
            _ => false,
        }
    }
}

/// Resource limits applied to every extension VM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Wall-clock time of one entry into the script: the main chunk, a
    /// command or a single event handler.
    pub time_budget: Duration,
    /// Memory one VM may allocate, in bytes.
    pub memory_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            time_budget: Duration::from_secs(2),
            memory_bytes: 64 * 1024 * 1024,
        }
    }
}

struct Worker {
    jobs: Sender<Job>,
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

#[derive(Default)]
struct State {
    registered: Vec<Extension>,
    /// Command id → id of the extension that declares it.
    commands: HashMap<String, String>,
    /// View id → id of the extension that declares it.
    views: HashMap<String, String>,
    workers: HashMap<String, Worker>,
}

/// Runs extension scripts, one Luau VM per extension, each on its own thread.
///
/// All methods take `&self` and return quickly: scripts never run on the
/// calling thread.
pub struct Host {
    sink: RequestSink,
    limits: Limits,
    state: Mutex<State>,
}

impl Host {
    /// Creates a host with the default [`Limits`]. `on_request` is called from
    /// extension threads for every [`Request`].
    pub fn new(on_request: impl Fn(Request) + Send + Sync + 'static) -> Self {
        Self::with_limits(on_request, Limits::default())
    }

    /// Creates a host with custom limits.
    pub fn with_limits(
        on_request: impl Fn(Request) + Send + Sync + 'static,
        limits: Limits,
    ) -> Self {
        Self {
            sink: Arc::new(on_request),
            limits,
            state: Mutex::new(State::default()),
        }
    }

    /// Replaces the set of known extensions and rebuilds the command map.
    ///
    /// Extensions that are already running keep running. When two extensions
    /// declare the same command id the first one keeps it.
    pub fn register(&self, extensions: &[Extension]) {
        let mut state = self.lock();
        state.registered = extensions.to_vec();
        state.commands.clear();
        state.views.clear();
        for extension in extensions {
            for view in &extension.manifest.views {
                state
                    .views
                    .entry(view.id.clone())
                    .or_insert_with(|| extension.manifest.id.clone());
            }
            for command in &extension.manifest.commands {
                state
                    .commands
                    .entry(command.id.clone())
                    .or_insert_with(|| extension.manifest.id.clone());
            }
        }
    }

    /// Starts the extension's VM thread and queues its `main` script.
    ///
    /// Returns once the VM is ready; the script itself runs in the
    /// background and reports failures as [`Request::ScriptError`]. Activating
    /// a running extension does nothing.
    pub fn activate(&self, extension: &Extension) -> Result<(), ExtensionError> {
        self.activate_locked(&mut self.lock(), extension)
    }

    /// Activates every registered extension that lists `onStartup`.
    /// Failures are reported as [`Request::ScriptError`].
    pub fn activate_on_startup(&self) {
        self.activate_matching(|activation| matches!(activation, Activation::OnStartup));
    }

    /// Runs a command, activating its extension first when its activation
    /// includes `onCommand:<id>`.
    pub fn run_command(
        &self,
        command_id: &str,
        mut context: CommandContext,
    ) -> Result<(), ExtensionError> {
        if context
            .text
            .as_ref()
            .is_some_and(|text| text.len() > MAX_TEXT_BYTES)
        {
            context.text = None;
        }
        let mut state = self.lock();
        let owner = state
            .commands
            .get(command_id)
            .cloned()
            .ok_or_else(|| ExtensionError::UnknownCommand(command_id.to_owned()))?;
        if !state.workers.contains_key(&owner) {
            let extension = state
                .registered
                .iter()
                .find(|extension| extension.manifest.id == owner)
                .cloned()
                .ok_or_else(|| ExtensionError::UnknownCommand(command_id.to_owned()))?;
            let lazy = extension.manifest.activation.iter().any(
                |activation| matches!(activation, Activation::OnCommand(id) if id == command_id),
            );
            if !lazy {
                return Err(ExtensionError::NotActivated {
                    extension: owner,
                    command: command_id.to_owned(),
                });
            }
            self.activate_locked(&mut state, &extension)?;
        }
        let job = Job::Command {
            id: command_id.to_owned(),
            context,
        };
        if Self::send(&mut state, &owner, job) {
            Ok(())
        } else {
            Err(ExtensionError::Start {
                extension: owner,
                message: "the extension thread has stopped".to_owned(),
            })
        }
    }

    /// Delivers an event of the interface to a view, first starting its
    /// extension when it is [`ViewEvent::Show`] and the extension's activation
    /// includes `onView:<id>`. `seq` numbers the events of the interface; the
    /// update that reflects it carries it back. Events for a view whose
    /// extension is not running are dropped.
    pub fn view_event(
        &self,
        view_id: &str,
        event: ViewEvent,
        seq: u64,
    ) -> Result<(), ExtensionError> {
        let mut state = self.lock();
        let owner = state
            .views
            .get(view_id)
            .cloned()
            .ok_or_else(|| ExtensionError::UnknownView(view_id.to_owned()))?;
        if !state.workers.contains_key(&owner) {
            if !matches!(event, ViewEvent::Show) {
                return Ok(());
            }
            let extension = state
                .registered
                .iter()
                .find(|extension| extension.manifest.id == owner)
                .cloned()
                .ok_or_else(|| ExtensionError::UnknownView(view_id.to_owned()))?;
            let lazy =
                extension.manifest.activation.iter().any(
                    |activation| matches!(activation, Activation::OnView(id) if id == view_id),
                );
            if !lazy {
                return Err(ExtensionError::ViewNotActivated {
                    extension: owner,
                    view: view_id.to_owned(),
                });
            }
            self.activate_locked(&mut state, &extension)?;
        }
        let job = Job::View {
            view: view_id.to_owned(),
            event,
            seq,
        };
        if Self::send(&mut state, &owner, job) {
            Ok(())
        } else {
            Err(ExtensionError::Start {
                extension: owner,
                message: "the extension thread has stopped".to_owned(),
            })
        }
    }

    /// Delivers an editor event to every running extension and first starts
    /// the ones whose activation matches it (`onSave`, `onLanguage:<name>`).
    /// Extensions that did not subscribe ignore it. Failures are reported as
    /// [`Request::ScriptError`].
    pub fn emit(&self, event: Event) {
        self.activate_matching(|activation| event.activates(activation));
        let event = Arc::new(event);
        let mut state = self.lock();
        let ids: Vec<String> = state.workers.keys().cloned().collect();
        for id in ids {
            Self::send(&mut state, &id, Job::Event(Arc::clone(&event)));
        }
    }

    /// Whether the extension's VM thread is running.
    pub fn is_active(&self, extension_id: &str) -> bool {
        self.lock().workers.contains_key(extension_id)
    }

    /// Stops every extension: running scripts are interrupted, queued work is
    /// dropped and the threads are joined.
    pub fn deactivate_all(&self) {
        let workers: Vec<Worker> = self
            .lock()
            .workers
            .drain()
            .map(|(_, worker)| worker)
            .collect();
        for worker in &workers {
            worker.cancel.store(true, Ordering::Relaxed);
        }
        for worker in workers {
            drop(worker.jobs);
            if worker.thread.join().is_err() {
                tracing::warn!("an extension thread panicked");
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn activate_matching(&self, matches: impl Fn(&Activation) -> bool) {
        let mut failures = Vec::new();
        {
            let mut state = self.lock();
            let due: Vec<Extension> = state
                .registered
                .iter()
                .filter(|extension| !state.workers.contains_key(&extension.manifest.id))
                .filter(|extension| extension.manifest.activation.iter().any(&matches))
                .cloned()
                .collect();
            for extension in due {
                if let Err(error) = self.activate_locked(&mut state, &extension) {
                    failures.push((extension.manifest.id.clone(), error));
                }
            }
        }
        // Reported after the lock is released: the callback may call back into the host.
        for (extension, error) in failures {
            (self.sink)(Request::ScriptError {
                extension,
                message: error.to_string(),
            });
        }
    }

    fn activate_locked(
        &self,
        state: &mut State,
        extension: &Extension,
    ) -> Result<(), ExtensionError> {
        let id = extension.manifest.id.clone();
        if state.workers.contains_key(&id) {
            return Ok(());
        }
        let start_error = |message: String| ExtensionError::Start {
            extension: id.clone(),
            message,
        };

        let (jobs, queue) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let spec = WorkerSpec {
            extension: extension.clone(),
            sink: Arc::clone(&self.sink),
            limits: self.limits,
            cancel: Arc::clone(&cancel),
        };
        let thread = thread::Builder::new()
            .name(format!("ext-{id}"))
            .stack_size(WORKER_STACK_BYTES)
            .spawn(move || worker::run(spec, &queue, &ready_tx))
            .map_err(|error| start_error(format!("cannot start a thread: {error}")))?;

        match ready_rx.recv() {
            Ok(Ok(())) => {
                state.workers.insert(
                    id.clone(),
                    Worker {
                        jobs,
                        cancel,
                        thread,
                    },
                );
                Ok(())
            }
            Ok(Err(message)) => {
                let _ = thread.join();
                Err(start_error(format!("cannot create the Luau VM: {message}")))
            }
            Err(_) => {
                let _ = thread.join();
                Err(start_error(
                    "the extension thread stopped during startup".to_owned(),
                ))
            }
        }
    }

    /// Queues a job; a worker whose thread died is forgotten so the next
    /// activation starts a fresh one. Returns whether the job was queued.
    fn send(state: &mut State, id: &str, job: Job) -> bool {
        let Some(worker) = state.workers.get(id) else {
            return false;
        };
        if worker.jobs.send(job).is_ok() {
            return true;
        }
        tracing::warn!("extension `{id}` stopped unexpectedly");
        state.workers.remove(id);
        false
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.deactivate_all();
    }
}
