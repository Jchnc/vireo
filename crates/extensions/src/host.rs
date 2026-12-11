use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ropey::Rope;
use serde_json::{Map, Value};
use vireo_fs::PathChange;

use crate::api::{ConfigJob, ProvideJob, Resolution};
use crate::claims::{owner_of_id, settle_claims};
use crate::debuggers::DebugEvent;
use crate::decoration::Decoration;
use crate::error::ExtensionError;
use crate::extension::Extension;
use crate::languages::{
    ExtensionDiagnostic, ProviderInfo, ProviderKind, ProviderRequest, Provision,
};
use crate::manifest::Activation;
use crate::profile::{Activity, FunctionCost, Profile, Profiler};
use crate::snapshot::{DocumentSnapshot, EditorSnapshot, Folder, Position, Shared};
use crate::system::{
    FileEdits, FileMark, TerminalEvent, TerminalSpec, TestItem, TestJob, TestOutcome, TestRequest,
};
use crate::ui::{ViewEvent, ViewTool, ViewUpdate, base_of};
use crate::worker::{self, Job, WorkerSpec};

/// Largest document sent to a command as `ctx.text`; bigger ones are omitted.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;

/// Stack of each extension thread; Luau recurses natively when compiling.
const WORKER_STACK_BYTES: usize = 4 * 1024 * 1024;

/// How many messages of web pages wait for an extension that has not started yet. A page says
/// little before its script answers, so reaching this means a script that never starts.
const MAX_WAITING_MESSAGES: usize = 256;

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

/// Names a question a script asked, so the interface can answer it later
/// with [`Host::answer`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Token {
    /// Extension id.
    pub extension: String,
    pub(crate) id: u64,
}

/// A change to the text of the active document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    /// Start of the replaced range.
    pub start: Position,
    /// End of the replaced range; the same as `start` to insert.
    pub end: Position,
    /// What takes the range's place.
    pub text: String,
}

/// A choice offered by `vireo.window.pick`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickItem {
    /// The main text of the row.
    pub label: String,
    /// Muted text after the label.
    pub detail: Option<String>,
}

/// Where the content of a web page comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebSource {
    /// A document the script wrote.
    Html(String),
    /// An HTML file of the extension folder, by its path inside it.
    File(String),
}

/// What a page does to the document it edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentChange {
    /// Its text is this now, unsaved.
    Set(String),
    /// Write it to the file.
    Save,
    /// Throw the changes away and read the file again.
    Revert,
}

/// What a script asks the interface to do. Delivered on the extension's own
/// thread, so handlers must forward to the UI thread instead of working inline.
///
/// A request with a [`Token`] is a question: answer it with [`Host::answer`]
/// when it is settled, or the script waits for ever.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Show a notification. Answer with the number of the action chosen, from
    /// 0, or with `null` when it went without one: closed, or faded.
    ShowMessage {
        /// Extension id.
        extension: String,
        /// Severity.
        level: Level,
        /// Message body.
        text: String,
        /// Buttons to offer, in order; empty for none.
        actions: Vec<String>,
        /// Set when the script wants to know the choice.
        token: Option<Token>,
    },
    /// Set or clear (`text: None`) a status bar item.
    SetStatus {
        /// Extension id.
        extension: String,
        /// Item key: the `id` of a declared item, or a name of the script's own.
        key: String,
        /// New text; `None` removes the item.
        text: Option<String>,
        /// Name of a Lucide icon; `None` keeps what the manifest declares.
        icon: Option<String>,
        /// Tooltip; `None` keeps what the manifest declares.
        tooltip: Option<String>,
    },
    /// Insert text at the cursor of the active editor.
    InsertText(String),
    /// Replace the selection of the active editor.
    ReplaceSelection(String),
    /// Apply edits to a document as one undo step. Answer `true`, or an error
    /// when the document is not the one the script read: it is no longer
    /// open or `version` is not its version.
    Edit {
        /// Extension id.
        extension: String,
        /// Path of the document the positions refer to.
        file: Option<String>,
        /// [`EditorSnapshot::version`] the positions were taken from.
        version: u64,
        /// The edits, in positions of that version; they do not overlap.
        edits: Vec<TextEdit>,
        /// Set when the script wants to know the outcome.
        token: Option<Token>,
    },
    /// Select the text from `start` to `end` in the document of `file` and
    /// scroll it into view; an empty range is a cursor.
    Select {
        /// Extension id.
        extension: String,
        /// Path of the document the positions refer to.
        file: Option<String>,
        /// Where the selection starts.
        start: Position,
        /// Where it ends.
        end: Position,
    },
    /// Open a file in the workspace.
    OpenFile(String),
    /// A view's tree changed, or its render function failed.
    ViewUpdate(ViewUpdate),
    /// Set or clear (`count: None`) the count on a view's icon.
    ViewBadge {
        /// Extension id.
        extension: String,
        /// Id of the view.
        view: String,
        /// The count to show.
        count: Option<u32>,
    },
    /// Set the buttons in the header of a view, or with `None` put back those the manifest
    /// declares.
    ViewTools {
        /// Extension id.
        extension: String,
        /// Id of the view.
        view: String,
        /// The tools, in order.
        tools: Option<Vec<ViewTool>>,
    },
    /// Replace the marks this extension draws in `file`; none removes them.
    Decorate {
        /// Extension id.
        extension: String,
        /// Path of the document.
        file: String,
        /// The marks, sorted by line.
        items: Arc<[Decoration]>,
    },
    /// Remove every mark this extension draws, in every file.
    ClearDecorations {
        /// Extension id.
        extension: String,
    },
    /// Ask the person to pick one of `items`. Answer with the number of the
    /// choice, from 0, or `null` when it was dismissed.
    Pick {
        /// Extension id.
        extension: String,
        /// The choices.
        items: Vec<PickItem>,
        /// Hint shown in the filter field.
        placeholder: Option<String>,
        /// The question.
        token: Token,
    },
    /// Ask the person to type a line of text. Answer with the text, or `null`
    /// when it was dismissed.
    Input {
        /// Extension id.
        extension: String,
        /// What the text is for.
        prompt: Option<String>,
        /// Hint shown while the field is empty.
        placeholder: Option<String>,
        /// Text the field starts with.
        value: String,
        /// The question.
        token: Token,
    },
    /// Read the clipboard. Answer with its text, or `null` when it holds none.
    ReadClipboard {
        /// The question.
        token: Token,
    },
    /// Put text on the clipboard.
    WriteClipboard(String),
    /// Run a command by its id: the palette label of a built-in command, or
    /// the id of an extension's.
    RunCommand {
        /// Extension id.
        extension: String,
        /// The command.
        id: String,
    },
    /// Open a page in a tab of the editor area, or bring its tab forward. A page the manifest
    /// declares is described by the manifest unless the script gives more.
    OpenPage {
        /// Extension id.
        extension: String,
        /// Id of the page.
        page: String,
        /// Tells the tabs of one page apart: a document, or a name the script chose.
        instance: Option<String>,
        /// The title of the tab; the manifest's, or the id, when left out.
        title: Option<String>,
        /// Lucide icon name of the tab.
        icon: Option<String>,
        /// What a web page shows, when it is not the file the manifest declares.
        web: Option<WebSource>,
    },
    /// Change the title or icon of a page's tab.
    PageMeta {
        /// Extension id.
        extension: String,
        /// Key of the page: its id, and its instance after a `#`.
        key: String,
        /// The new title.
        title: Option<String>,
        /// The new Lucide icon name.
        icon: Option<String>,
    },
    /// Close a page's tab.
    ClosePage {
        /// Extension id.
        extension: String,
        /// Key of the page.
        key: String,
    },
    /// Send a message to the web page `key` shows, which its `onmessage` hears.
    WebviewPost {
        /// Extension id.
        extension: String,
        /// Key of the page.
        key: String,
        /// The message, as JSON.
        message: Value,
    },
    /// Something a page did to the document it edits.
    Document {
        /// Extension id.
        extension: String,
        /// Key of the page.
        key: String,
        /// What it did.
        change: DocumentChange,
    },
    /// Apply edits to several files as one change. With `preview` the person sees the changes
    /// first and may decline. Answer with `{ "applied": <files>, "skipped": [{ "path", "reason" }] }`,
    /// or `null` when the person declined.
    ApplyEdits {
        /// Extension id.
        extension: String,
        /// What the change is, as the preview titles it.
        title: Option<String>,
        /// Whether the person confirms before anything changes.
        preview: bool,
        /// The files and their edits.
        files: Vec<FileEdits>,
        /// The question.
        token: Token,
    },
    /// Start a terminal. Its lines and its end come back through [`Host::terminal_event`].
    OpenTerminal {
        /// Extension id.
        extension: String,
        /// Number the extension names the terminal by.
        id: u64,
        /// How it starts.
        spec: TerminalSpec,
    },
    /// Type into a terminal an extension started.
    TerminalInput {
        /// Extension id.
        extension: String,
        /// The terminal.
        id: u64,
        /// What to type; a line break presses Enter.
        text: String,
    },
    /// Close a terminal an extension started, ending its program.
    CloseTerminal {
        /// Extension id.
        extension: String,
        /// The terminal.
        id: u64,
    },
    /// Run one of the extension's own tasks, or any task of the project. Answer with
    /// `{ "outcome": "succeeded" | "failed" | "stopped", "code": <exit code or null> }`, or an
    /// error when no task has that name.
    RunTask {
        /// Extension id.
        extension: String,
        /// The name of a task: the extension's own, or `source: name` as the list shows it.
        name: String,
        /// Set when the script wants to know how it ended.
        token: Option<Token>,
    },
    /// Show, update or end a progress notice.
    Progress {
        /// Extension id.
        extension: String,
        /// Number the extension names the notice by.
        id: u64,
        /// What is going on.
        title: String,
        /// What it is on now.
        detail: Option<String>,
        /// How far it is, in percent; `None` while that is not known.
        percent: Option<u8>,
        /// Whether the person may cancel it; [`Host::cancel_progress`] tells the script.
        cancellable: bool,
        /// Whether it is over.
        done: bool,
    },
    /// Replace the marks this extension draws on files and folders in the explorer.
    DecorateFiles {
        /// Extension id.
        extension: String,
        /// The marks; none removes them.
        marks: Arc<[FileMark]>,
    },
    /// A provider lists its tests, replacing what it listed before.
    TestsListed {
        /// Extension id.
        extension: String,
        /// The provider id.
        provider: String,
        /// The tests.
        tests: Vec<TestItem>,
    },
    /// A run reports how some tests went.
    TestResults {
        /// Extension id.
        extension: String,
        /// The provider id.
        provider: String,
        /// The run, as [`TestRunRequest::run`](crate::TestRunRequest).
        run: u64,
        /// What happened.
        results: Vec<TestOutcome>,
    },
    /// A run prints text for the person to read, as a program prints to its terminal.
    TestOutput {
        /// Extension id.
        extension: String,
        /// The provider id.
        provider: String,
        /// The run, as [`TestRunRequest::run`](crate::TestRunRequest).
        run: u64,
        /// What it printed, as it came.
        text: String,
    },
    /// A listing or a run of a provider ended; `error` says why when it failed.
    TestJobEnded {
        /// Extension id.
        extension: String,
        /// The provider id.
        provider: String,
        /// Which job.
        job: TestJob,
        /// What went wrong, when something did.
        error: Option<String>,
    },
    /// An extension keeps taking long: [`Limits::slow_limit`] of its calls took
    /// [`Limits::slow_call`] or more within the last minute. Sent once, until its calls calm
    /// down and it happens again.
    SlowExtension {
        /// Extension id.
        extension: String,
        /// How many slow calls the last minute held.
        calls: u32,
    },
    /// A script failed or ran out of time or memory; the extension stays usable.
    ScriptError {
        /// Extension id.
        extension: String,
        /// Short description without a stack trace.
        message: String,
    },
    /// The script sends the adapter of the running debugging session a request of its own.
    /// Answer with the adapter's answer, or an error when no session of the extension's
    /// debuggers runs.
    DebugRequest {
        /// Extension id.
        extension: String,
        /// The command, as the adapter names it.
        command: String,
        /// What it carries.
        arguments: Value,
        /// Set when the script wants the answer.
        token: Option<Token>,
    },
    /// The script reads the call stack of the stopped program of the running session. Answer
    /// with the frames of the thread that stopped, top first, as a list of
    /// `{ id, name, file, line, column }`, or an error when no session of the extension's
    /// debuggers is stopped.
    DebugStack {
        /// Extension id.
        extension: String,
        /// Answered with the frames.
        token: Token,
    },
    /// The script reads the variables of the frame it is looking at in the stopped program of the
    /// running session. Answer with a list of `{ name, variables = { { name, value, type } } }`,
    /// one for each scope that is cheap to read, or an error when no session of the extension's
    /// debuggers is stopped.
    DebugVariables {
        /// Extension id.
        extension: String,
        /// Answered with the scopes.
        token: Token,
    },
    /// The script starts a debugging session with a configuration of one of its debuggers.
    /// Answer with `true` once it started, or an error that says why it did not.
    StartDebugging {
        /// Extension id.
        extension: String,
        /// The configuration, as launch.json writes one.
        config: Value,
        /// Set when the script wants to know.
        token: Option<Token>,
    },
    /// A script registered a language provider, so what the interface asked before may now be
    /// answered.
    ProvidersChanged {
        /// Extension id.
        extension: String,
    },
    /// Replace what a diagnostics collection reports for `file`; no items clears them.
    Diagnostics {
        /// Extension id.
        extension: String,
        /// Name of the collection, as the script gave it to `vireo.diagnostics.create`.
        collection: String,
        /// Path of the file.
        file: String,
        /// The text the positions are of and its version, when the file is the active editor.
        text: Option<(u64, Rope)>,
        /// The diagnostics.
        items: Vec<ExtensionDiagnostic>,
    },
    /// Remove what a diagnostics collection reports for `file`, or for every file.
    ClearDiagnostics {
        /// Extension id.
        extension: String,
        /// Name of the collection.
        collection: String,
        /// Path of the file; every file when unset.
        file: Option<String>,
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
    /// What the command is given as `ctx.args`: the `args` of a code action or a code lens
    /// that ran it.
    pub args: Option<Value>,
}

/// The kinds of [`Event`], by the name a script subscribes with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EventKind {
    Open,
    Save,
    Change,
    ActiveEditor,
    Selection,
    Folders,
}

impl EventKind {
    pub(crate) const ALL: [Self; 6] = [
        Self::Open,
        Self::Save,
        Self::Change,
        Self::ActiveEditor,
        Self::Selection,
        Self::Folders,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Save => "save",
            Self::Change => "change",
            Self::ActiveEditor => "active_editor",
            Self::Selection => "selection",
            Self::Folders => "folders",
        }
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }

    /// Kinds that fire often: one waiting in an extension's queue absorbs
    /// the ones that follow, as the handler reads the latest state anyway.
    fn coalesces(self) -> bool {
        matches!(self, Self::Change | Self::Selection)
    }
}

/// Which events an extension hears, and which already wait for it.
#[derive(Default)]
pub(crate) struct Interest {
    /// Set once the main script has run, so what it subscribed to is known.
    started: AtomicBool,
    subscribed: AtomicU8,
    queued: AtomicU8,
    /// Whether the script watches files, which is what it asks to hear file changes for.
    watching: AtomicBool,
}

impl Interest {
    pub(crate) fn subscribe(&self, kind: EventKind) {
        self.subscribed.fetch_or(kind.bit(), Ordering::Relaxed);
    }

    pub(crate) fn start(&self) {
        self.started.store(true, Ordering::Release);
    }

    /// The script watches files from now on.
    pub(crate) fn watch(&self) {
        self.watching.store(true, Ordering::Relaxed);
    }

    fn is_watching(&self) -> bool {
        self.watching.load(Ordering::Relaxed)
    }

    /// An extension whose main script has not finished may still subscribe.
    fn wants(&self, kind: EventKind) -> bool {
        !self.started.load(Ordering::Acquire)
            || self.subscribed.load(Ordering::Relaxed) & kind.bit() != 0
    }

    /// Whether the event must be queued; false when an equal one waits.
    fn enqueue(&self, kind: EventKind) -> bool {
        !kind.coalesces() || self.queued.fetch_or(kind.bit(), Ordering::AcqRel) & kind.bit() == 0
    }

    pub(crate) fn dequeue(&self, kind: EventKind) {
        self.queued.fetch_and(!kind.bit(), Ordering::AcqRel);
    }
}

/// Editor events a script can subscribe to with `vireo.on`.
///
/// `Changed` and `SelectionChanged` fire often: the sender should debounce
/// or throttle them, and the host queues at most one of each per extension.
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
    /// The text of the active file changed.
    Changed {
        /// Path of the file.
        file: Option<String>,
        /// Language of the file, if detected.
        language: Option<String>,
    },
    /// Another editor became the active one, or none is open.
    ActiveEditorChanged {
        /// Path of the file.
        file: Option<String>,
        /// Language of the file, if detected.
        language: Option<String>,
    },
    /// The selection or cursor of the active file moved.
    SelectionChanged {
        /// Path of the file.
        file: Option<String>,
        /// Language of the file, if detected.
        language: Option<String>,
    },
    /// A folder was opened, added or removed, or the folders were replaced.
    FoldersChanged,
}

impl Event {
    pub(crate) fn kind(&self) -> EventKind {
        match self {
            Self::Saved { .. } => EventKind::Save,
            Self::Opened { .. } => EventKind::Open,
            Self::Changed { .. } => EventKind::Change,
            Self::ActiveEditorChanged { .. } => EventKind::ActiveEditor,
            Self::SelectionChanged { .. } => EventKind::Selection,
            Self::FoldersChanged => EventKind::Folders,
        }
    }

    /// What a handler receives: the file and its language.
    pub(crate) fn payload(&self) -> (Option<&str>, Option<&str>) {
        match self {
            Self::Saved { file, language } | Self::Opened { file, language } => {
                (Some(file), language.as_deref())
            }
            Self::Changed { file, language }
            | Self::ActiveEditorChanged { file, language }
            | Self::SelectionChanged { file, language } => (file.as_deref(), language.as_deref()),
            Self::FoldersChanged => (None, None),
        }
    }

    /// Only opening and saving start an extension; the rest reach the ones
    /// that already run.
    fn activates(&self, activation: &Activation) -> bool {
        let language = match self {
            Self::Saved { language, .. } => {
                if matches!(activation, Activation::OnSave) {
                    return true;
                }
                language
            }
            Self::Opened { language, .. } => language,
            _ => return false,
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
    /// How long an entry into the script may take before it counts as slow. Slow calls are
    /// not stopped, only counted: the monitor shows them and [`Request::SlowExtension`] warns
    /// about them.
    pub slow_call: Duration,
    /// How many slow calls within a minute make an extension one that is warned about.
    pub slow_limit: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            time_budget: Duration::from_secs(2),
            memory_bytes: 64 * 1024 * 1024,
            slow_call: Duration::from_millis(200),
            slow_limit: 3,
        }
    }
}

struct Worker {
    jobs: Sender<Job>,
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
    interest: Arc<Interest>,
    profiler: Arc<Profiler>,
}

#[derive(Default)]
struct State {
    registered: Vec<Extension>,
    /// Command id → id of the extension that declares it.
    commands: HashMap<String, String>,
    /// View id → id of the extension that declares it.
    views: HashMap<String, String>,
    /// Page id → id of the extension that declares it.
    pages: HashMap<String, String>,
    /// Test provider id → id of the extension that declares it.
    providers: HashMap<String, String>,
    /// Debugger type → id of the extension that declares it.
    debuggers: HashMap<String, String>,
    workers: HashMap<String, Worker>,
    /// Extensions being started, so that two that depend on each other do not wait for ever.
    starting: Vec<String>,
    /// What web pages said to an extension that was not running yet, in order, by extension: the
    /// page may say its first word before the script is up, and it is heard once it is.
    waiting: HashMap<String, Vec<Job>>,
}

/// Runs extension scripts, one Luau VM per extension, each on its own thread.
///
/// All methods take `&self` and return quickly: scripts never run on the
/// calling thread.
pub struct Host {
    sink: RequestSink,
    limits: Limits,
    shared: Arc<Shared>,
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
            shared: Arc::new(Shared::default()),
            state: Mutex::new(State::default()),
        }
    }

    /// Replaces the set of known extensions and rebuilds the command map.
    ///
    /// Extensions that are already running keep running. When two extensions
    /// declare the same command id the first one keeps it.
    pub fn register(&self, extensions: &[Extension]) {
        // An id goes to the extension it belongs to, whatever order they come in.
        let (extensions, _) = settle_claims(extensions);
        let mut state = self.lock();
        state.registered.clone_from(&extensions);
        state.commands.clear();
        state.views.clear();
        state.pages.clear();
        state.providers.clear();
        state.debuggers.clear();
        for extension in &extensions {
            for debugger in &extension.manifest.debuggers {
                state
                    .debuggers
                    .entry(debugger.kind.clone())
                    .or_insert_with(|| extension.manifest.id.clone());
            }
            for provider in &extension.manifest.test_providers {
                state
                    .providers
                    .entry(provider.id.clone())
                    .or_insert_with(|| extension.manifest.id.clone());
            }
            for page in &extension.manifest.pages {
                state
                    .pages
                    .entry(page.id.clone())
                    .or_insert_with(|| extension.manifest.id.clone());
            }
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
        self.activate_because(extension, "Started by Vireo")
    }

    /// [`activate`](Self::activate), saying why: the monitor shows `reason` as what started
    /// the extension.
    pub fn activate_because(
        &self,
        extension: &Extension,
        reason: &str,
    ) -> Result<(), ExtensionError> {
        self.activate_locked(&mut self.lock(), extension, reason)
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
            self.activate_locked(&mut state, &extension, &format!("onCommand:{command_id}"))?;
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
        let base = base_of(view_id);
        let owner = Self::owner_of(&state, base)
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
            let lazy = extension.manifest.activation.iter().any(|activation| {
                matches!(activation, Activation::OnView(id) | Activation::OnPage(id) if id == base)
            });
            if !lazy {
                return Err(ExtensionError::ViewNotActivated {
                    extension: owner,
                    view: view_id.to_owned(),
                });
            }
            self.activate_locked(&mut state, &extension, &format!("onView:{view_id}"))?;
        }
        let job = Job::View {
            view: view_id.to_owned(),
            event,
            seq,
        };
        Self::send_or_fail(&mut state, owner, job)
    }

    /// Tells a web page's extension what the page posted. A page can speak before its script is
    /// running, since the script starts when the tab opens and the page loads in the meantime: what
    /// it says waits, in order, and the script hears it as soon as it has started.
    pub fn webview_message(&self, key: &str, message: Value) -> Result<(), ExtensionError> {
        let mut state = self.lock();
        let owner = Self::owner_of(&state, base_of(key))
            .ok_or_else(|| ExtensionError::UnknownView(key.to_owned()))?;
        let job = Job::Web {
            key: key.to_owned(),
            message,
        };
        if state.workers.contains_key(&owner) {
            return Self::send_or_fail(&mut state, owner, job);
        }
        let waiting = state.waiting.entry(owner.clone()).or_default();
        if waiting.len() >= MAX_WAITING_MESSAGES {
            return Err(ExtensionError::Start {
                extension: owner,
                message: "too many messages came from its web pages before it started".to_owned(),
            });
        }
        waiting.push(job);
        Ok(())
    }

    /// Tells the interface's idea of the document of the page `key`: what it holds, or `None`
    /// when the page has none any more. Call it before the page is shown, so that the script
    /// finds the document there, and again whenever the text or the file changed on the
    /// interface's side; then call [`Host::document_changed`].
    pub fn set_document(&self, key: &str, document: Option<DocumentSnapshot>) {
        self.shared.set_document(key, document);
    }

    /// Tells the page `key` that its document was changed by something other than the script:
    /// a revert, or the file changing on disk. The page is drawn again.
    pub fn document_changed(&self, key: &str) -> Result<(), ExtensionError> {
        let mut state = self.lock();
        let Some(owner) = Self::owner_of(&state, base_of(key)) else {
            return Ok(());
        };
        if !state.workers.contains_key(&owner) {
            return Ok(());
        }
        Self::send_or_fail(
            &mut state,
            owner,
            Job::Document {
                key: key.to_owned(),
            },
        )
    }

    /// Tells the extension of the page `key` that its tab was closed, which runs the `on_close`
    /// the script gave. Nothing happens when the script is not running.
    pub fn page_closed(&self, key: &str) -> Result<(), ExtensionError> {
        let mut state = self.lock();
        let Some(owner) = Self::owner_of(&state, base_of(key)) else {
            return Ok(());
        };
        // What the page said before its script was up is of no use to a tab that is gone.
        if let Some(waiting) = state.waiting.get_mut(&owner) {
            waiting.retain(
                |job| !matches!(job, Job::Web { key: waiting_key, .. } if waiting_key == key),
            );
        }
        if !state.workers.contains_key(&owner) {
            return Ok(());
        }
        Self::send_or_fail(
            &mut state,
            owner,
            Job::PageClosed {
                key: key.to_owned(),
            },
        )
    }

    /// The extension a view or page belongs to: the one that declares it, or for a page the
    /// script made up, the one whose id it starts with.
    fn owner_of(state: &State, base: &str) -> Option<String> {
        state
            .views
            .get(base)
            .or_else(|| state.pages.get(base))
            .cloned()
            .or_else(|| {
                owner_of_id(
                    state
                        .registered
                        .iter()
                        .map(|extension| extension.manifest.id.as_str()),
                    base,
                )
                .filter(|owner| state.workers.contains_key(*owner))
                .map(str::to_owned)
            })
    }

    fn send_or_fail(state: &mut State, owner: String, job: Job) -> Result<(), ExtensionError> {
        if Self::send(state, &owner, job) {
            Ok(())
        } else {
            Err(ExtensionError::Start {
                extension: owner,
                message: "the extension thread has stopped".to_owned(),
            })
        }
    }

    /// Delivers an editor event to the running extensions that subscribed to
    /// it, and first starts the ones whose activation matches it (`onSave`,
    /// `onLanguage:<name>`). Failures are reported as [`Request::ScriptError`].
    pub fn emit(&self, event: Event) {
        self.activate_matching(|activation| event.activates(activation));
        let kind = event.kind();
        let event = Arc::new(event);
        let mut state = self.lock();
        let ids: Vec<String> = state
            .workers
            .iter()
            .filter(|(_, worker)| worker.interest.wants(kind) && worker.interest.enqueue(kind))
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            Self::send(&mut state, &id, Job::Event(Arc::clone(&event)));
        }
    }

    /// Tells the extensions that watch files what changed in the open folders: one batch of net
    /// changes, as [`ProjectWatcher`](vireo_fs::ChangeBatch) folds them. An extension that does
    /// not watch is not woken, and each one that does matches the paths against its own globs on
    /// its own thread, so this costs the caller one queue push per watcher.
    pub fn files_changed(&self, changes: Vec<PathChange>) {
        if changes.is_empty() {
            return;
        }
        let changes = Arc::new(changes);
        let mut state = self.lock();
        let ids: Vec<String> = state
            .workers
            .iter()
            .filter(|(_, worker)| worker.interest.is_watching())
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            Self::send(&mut state, &id, Job::Files(Arc::clone(&changes)));
        }
    }

    /// Delivers what happened in a terminal an extension started with
    /// [`Request::OpenTerminal`]. Dropped when the extension no longer runs.
    pub fn terminal_event(&self, extension: &str, id: u64, event: TerminalEvent) {
        let mut state = self.lock();
        Self::send(&mut state, extension, Job::Terminal { id, event });
    }

    /// Tells an extension that the person cancelled the progress notice `id`.
    pub fn cancel_progress(&self, extension: &str, id: u64) {
        let mut state = self.lock();
        Self::send(&mut state, extension, Job::Cancel(id));
    }

    /// Asks the test provider `provider` to list its tests, run some of them or stop a run,
    /// first starting its extension when that lists `onTests` and is not running. The provider
    /// answers with [`Request::TestsListed`], [`Request::TestResults`] and
    /// [`Request::TestJobEnded`].
    pub fn test_request(&self, provider: &str, request: TestRequest) -> Result<(), ExtensionError> {
        let mut state = self.lock();
        let owner = state
            .providers
            .get(provider)
            .cloned()
            .ok_or_else(|| ExtensionError::UnknownProvider(provider.to_owned()))?;
        if !state.workers.contains_key(&owner) {
            let extension = state
                .registered
                .iter()
                .find(|extension| extension.manifest.id == owner)
                .cloned()
                .ok_or_else(|| ExtensionError::UnknownProvider(provider.to_owned()))?;
            self.activate_locked(&mut state, &extension, "onTests")?;
        }
        let job = Job::Test {
            provider: provider.to_owned(),
            request,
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

    /// Lets the script of the extension that declares the debugger `kind` fill in `config`, the
    /// configuration of a session about to start, starting the extension first when it is not
    /// running. The answer is the configuration to start with, or nothing when the script gave
    /// the session up; an extension without a provider answers with `config` as it is.
    pub fn resolve_debug_config(
        &self,
        kind: &str,
        config: Value,
    ) -> Result<futures::channel::oneshot::Receiver<Resolution>, ExtensionError> {
        let mut state = self.lock();
        let owner = state
            .debuggers
            .get(kind)
            .cloned()
            .ok_or_else(|| ExtensionError::UnknownDebugger(kind.to_owned()))?;
        if !state.workers.contains_key(&owner) {
            let extension = state
                .registered
                .iter()
                .find(|extension| extension.manifest.id == owner)
                .cloned()
                .ok_or_else(|| ExtensionError::UnknownDebugger(kind.to_owned()))?;
            self.activate_locked(&mut state, &extension, &format!("onDebug:{kind}"))?;
        }
        let (reply, answer) = futures::channel::oneshot::channel();
        let folder = self
            .shared
            .folders()
            .first()
            .map(|path| path.display().to_string());
        let job = Job::DebugConfig(Box::new(ConfigJob {
            kind: kind.to_owned(),
            config,
            folder,
            reply,
        }));
        if Self::send(&mut state, &owner, job) {
            Ok(answer)
        } else {
            Err(ExtensionError::Start {
                extension: owner,
                message: "the extension thread has stopped".to_owned(),
            })
        }
    }

    /// Tells the extension what happened in a session of one of its debuggers. Dropped when the
    /// extension is not running, or has nothing listening.
    pub fn debug_event(&self, extension: &str, event: DebugEvent) {
        let mut state = self.lock();
        Self::send(&mut state, extension, Job::Debug(event));
    }

    /// The extension that declares the debugger `kind`, whether it runs or not.
    pub fn debugger_owner(&self, kind: &str) -> Option<String> {
        self.lock().debuggers.get(kind).cloned()
    }

    /// Tells extensions what the active editor holds. Call before emitting
    /// the event that reports the change, so handlers read the new state.
    pub fn set_editor(&self, editor: Option<EditorSnapshot>) {
        self.shared.set_editor(editor);
    }

    /// Tells extensions which folders are open, the first one being the
    /// project root, and the file system each is on.
    pub fn set_folders(&self, folders: Vec<Folder>) {
        self.shared.set_folders(folders);
    }

    /// Tells extensions which file the open workspace is saved in, if it is. What they keep
    /// for the workspace (`vireo.storage` with the `"workspace"` scope) is kept for this
    /// file, so it stays as folders are added and removed; without one, it is kept for the
    /// open folder, or for the set of open folders.
    pub fn set_workspace_file(&self, file: Option<PathBuf>) {
        self.shared.set_workspace_file(file);
    }

    /// Keeps what extensions store (`vireo.storage`) in `dir`, one folder for each. Without
    /// it nothing is kept between runs.
    pub fn set_storage_dir(&self, dir: PathBuf) {
        self.shared.storage.set_dir(dir);
    }

    /// Deletes what the extension `id` stored. Called when it is uninstalled, so that nothing it
    /// kept is read by an extension that takes its id later.
    pub fn forget_storage(&self, id: &str) {
        self.shared.storage.forget(id);
    }

    /// Gives an extension the values people set for its settings, by key. The
    /// running extension hears about the keys that changed.
    pub fn set_settings(&self, extension: &str, values: Map<String, Value>) {
        let changed = self.shared.replace_settings(extension, values);
        let mut state = self.lock();
        let Some(registered) = state
            .registered
            .iter()
            .find(|registered| registered.manifest.id == extension)
            .cloned()
        else {
            return;
        };
        for key in changed {
            let value = crate::api::setting_value(&self.shared, &registered.manifest, &key);
            if let Some(value) = value {
                Self::send(&mut state, extension, Job::Setting { key, value });
            }
        }
    }

    /// The providers of `kind` for a document in `language` at `path`, which running extensions
    /// registered. Cheap, and empty without running a script: call it freely, and before
    /// working anything out for a request.
    pub fn providers(
        &self,
        kind: ProviderKind,
        language: Option<&str>,
        path: Option<&str>,
    ) -> Vec<ProviderInfo> {
        self.shared.providers.find(kind, language, path)
    }

    /// What the running extension `extension` provides, each kind with the languages and
    /// patterns it is for, in the order it registered them.
    pub fn provided_by(&self, extension: &str) -> Vec<(ProviderKind, String)> {
        self.shared.providers.of(extension)
    }

    /// Whether any running extension registered a provider of `kind`.
    pub fn has_providers(&self, kind: ProviderKind) -> bool {
        self.shared.providers.any(kind)
    }

    /// Asks `provider` and returns at once with where the answer will arrive. The request is
    /// dropped without running when it is cancelled, or its deadline passed, before the
    /// extension's thread gets to it.
    pub fn provide(&self, provider: &ProviderInfo, request: ProviderRequest) -> Provision {
        let (reply, answer) = futures::channel::oneshot::channel();
        let job = Job::Provide(Box::new(ProvideJob {
            provider: provider.id,
            kind: provider.kind,
            request,
            deadline_at: Instant::now() + provider.deadline,
            reply,
        }));
        let mut state = self.lock();
        // A stopped extension drops the job, which ends the wait of whoever holds the answer.
        Self::send(&mut state, &provider.extension, job);
        Provision {
            answer,
            deadline: provider.deadline,
        }
    }

    /// Answers the question `token` names.
    pub fn answer(&self, token: &Token, answer: Result<Value, String>) {
        let mut state = self.lock();
        Self::send(
            &mut state,
            &token.extension,
            Job::Answer {
                id: token.id,
                answer,
            },
        );
    }

    /// Whether the extension's VM thread is running.
    pub fn is_active(&self, extension_id: &str) -> bool {
        self.lock().workers.contains_key(extension_id)
    }

    /// What the running extension has cost so far; `None` when it is not running.
    pub fn profile(&self, extension_id: &str) -> Option<Profile> {
        self.lock()
            .workers
            .get(extension_id)
            .map(|worker| worker.profiler.read())
    }

    /// The cost of every running extension, by id.
    pub fn profiles(&self) -> Vec<(String, Profile)> {
        let state = self.lock();
        let mut all: Vec<(String, Profile)> = state
            .workers
            .iter()
            .map(|(id, worker)| (id.clone(), worker.profiler.read()))
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }

    /// Everything the monitor shows of the running extension: its cost, why it started, what it
    /// holds, its last minute and its errors. `None` when it is not running.
    pub fn activity(&self, extension_id: &str) -> Option<Activity> {
        let profiler = Arc::clone(&self.lock().workers.get(extension_id)?.profiler);
        Some(self.read_activity(extension_id, &profiler))
    }

    /// [`activity`](Self::activity) of every running extension, by id.
    pub fn activities(&self) -> Vec<(String, Activity)> {
        let profilers: Vec<(String, Arc<Profiler>)> = self
            .lock()
            .workers
            .iter()
            .map(|(id, worker)| (id.clone(), Arc::clone(&worker.profiler)))
            .collect();
        let mut all: Vec<(String, Activity)> = profilers
            .into_iter()
            .map(|(id, profiler)| {
                let activity = self.read_activity(&id, &profiler);
                (id, activity)
            })
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }

    fn read_activity(&self, id: &str, profiler: &Profiler) -> Activity {
        let providers = u32::try_from(self.shared.providers.of(id).len()).unwrap_or(u32::MAX);
        profiler.activity(providers)
    }

    /// Starts counting the calls of a running extension by the function that was entered,
    /// from nothing. [`end_capture`](Self::end_capture) says what it counted.
    pub fn begin_capture(&self, extension_id: &str) {
        if let Some(worker) = self.lock().workers.get(extension_id) {
            worker.profiler.begin_capture();
        }
    }

    /// Stops the capture and returns the calls it counted, the one that took longest in all
    /// first. Empty when none was running or the extension has stopped.
    pub fn end_capture(&self, extension_id: &str) -> Vec<FunctionCost> {
        self.lock()
            .workers
            .get(extension_id)
            .map(|worker| worker.profiler.end_capture())
            .unwrap_or_default()
    }

    /// Stops one extension: its running script is interrupted, queued work is
    /// dropped and its thread is joined. Does nothing when it is not running.
    pub fn deactivate(&self, extension_id: &str) {
        let worker = {
            let mut state = self.lock();
            state.waiting.remove(extension_id);
            state.workers.remove(extension_id)
        };
        self.shared.providers.remove(extension_id);
        self.shared.remove_mailbox(extension_id);
        self.stop(worker);
    }

    /// Stops every extension: running scripts are interrupted, queued work is
    /// dropped and the threads are joined.
    pub fn deactivate_all(&self) {
        let drained: Vec<(String, Worker)> = self.lock().workers.drain().collect();
        let workers: Vec<Worker> = drained
            .into_iter()
            .map(|(id, worker)| {
                self.shared.providers.remove(&id);
                worker
            })
            .collect();
        self.shared.clear_mailboxes();
        // All are told before any is waited for, so they stop side by side.
        for worker in &workers {
            worker.cancel.store(true, Ordering::Relaxed);
        }
        self.stop(workers);
    }

    /// Interrupts the workers and waits for their threads to end.
    fn stop(&self, workers: impl IntoIterator<Item = Worker>) {
        for worker in workers {
            worker.cancel.store(true, Ordering::Relaxed);
            // The thread's own handle keeps the queue open, so say stop.
            let _ = worker.jobs.send(Job::Stop);
            if worker.thread.join().is_err() {
                tracing::warn!("an extension thread panicked");
            }
        }
        // What the scripts stored is on disk before whatever starts next reads it.
        self.shared.storage.flush();
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn activate_matching(&self, matches: impl Fn(&Activation) -> bool) {
        let mut failures = Vec::new();
        {
            let mut state = self.lock();
            let due: Vec<(Extension, String)> = state
                .registered
                .iter()
                .filter(|extension| !state.workers.contains_key(&extension.manifest.id))
                .filter_map(|extension| {
                    let event = extension.manifest.activation.iter().find(|a| matches(a))?;
                    Some((extension.clone(), event.to_string()))
                })
                .collect();
            for (extension, reason) in due {
                if let Err(error) = self.activate_locked(&mut state, &extension, &reason) {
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

    /// Starts the extensions `extension` depends on, so that they are there when its script
    /// asks for them. One that is missing, switched off or fails to start is left out: the script
    /// finds `vireo.extensions.get` returning nothing for it.
    fn activate_dependencies(&self, state: &mut State, extension: &Extension) {
        state.starting.push(extension.manifest.id.clone());
        for dependency in &extension.manifest.dependencies {
            let Some(found) = state
                .registered
                .iter()
                .find(|registered| &registered.manifest.id == dependency)
                .cloned()
            else {
                continue;
            };
            let reason = format!("Needed by {}", extension.manifest.name);
            if let Err(error) = self.activate_locked(state, &found, &reason) {
                tracing::warn!(
                    "cannot start `{dependency}`, which `{}` needs: {error}",
                    extension.manifest.id
                );
            }
        }
        state.starting.retain(|id| id != &extension.manifest.id);
    }

    fn activate_locked(
        &self,
        state: &mut State,
        extension: &Extension,
        reason: &str,
    ) -> Result<(), ExtensionError> {
        let id = &extension.manifest.id;
        if state.workers.contains_key(id) || state.starting.contains(id) {
            return Ok(());
        }
        let started = self.start_locked(state, extension, reason);
        match &started {
            // The script is up: it hears first what its pages said while it was not.
            Ok(()) => {
                for job in state.waiting.remove(id).unwrap_or_default() {
                    Self::send(state, id, job);
                }
            }
            // It will not run, so what was said to it is not going to be heard.
            Err(_) => {
                state.waiting.remove(id);
            }
        }
        started
    }

    fn start_locked(
        &self,
        state: &mut State,
        extension: &Extension,
        reason: &str,
    ) -> Result<(), ExtensionError> {
        let id = extension.manifest.id.clone();
        self.activate_dependencies(state, extension);
        let start_error = |message: String| ExtensionError::Start {
            extension: id.clone(),
            message,
        };
        // A thread that died left its providers behind; the script registers them again.
        self.shared.providers.remove(&id);

        let (jobs, queue) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let interest = Arc::new(Interest::default());
        let profiler = Arc::new(Profiler::starting(reason));
        let spec = WorkerSpec {
            extension: extension.clone(),
            sink: Arc::clone(&self.sink),
            limits: self.limits,
            cancel: Arc::clone(&cancel),
            shared: Arc::clone(&self.shared),
            interest: Arc::clone(&interest),
            profiler: Arc::clone(&profiler),
            jobs: jobs.clone(),
        };
        let thread = thread::Builder::new()
            .name(format!("ext-{id}"))
            .stack_size(WORKER_STACK_BYTES)
            .spawn(move || worker::run(spec, &queue, &ready_tx))
            .map_err(|error| start_error(format!("cannot start a thread: {error}")))?;

        match ready_rx.recv() {
            Ok(Ok(())) => {
                self.shared.add_mailbox(&id, jobs.clone());
                state.workers.insert(
                    id.clone(),
                    Worker {
                        jobs,
                        cancel,
                        thread,
                        interest,
                        profiler,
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
