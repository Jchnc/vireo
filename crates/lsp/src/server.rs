//! A running language server process and the requests Vireo makes of it.

use std::future::Future;
use std::io::{BufRead, BufReader, Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, mpsc};
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use lsp_types::{
    CodeAction, CodeActionOrCommand, CompletionItem, CompletionResponse, Diagnostic,
    DocumentChangeOperation, DocumentChanges, DocumentSymbolResponse, GotoDefinitionResponse,
    Hover, Location, LogMessageParams, MessageType, NumberOrString, OneOf, Position,
    ProgressParams, ProgressParamsValue, PublishDiagnosticsParams, ServerCapabilities,
    ShowMessageParams, SignatureHelp, TextDocumentSyncCapability, TextDocumentSyncKind,
    TextDocumentSyncSaveOptions, TextEdit, Uri, WorkDoneProgress, WorkspaceEdit,
    WorkspaceSymbolResponse,
};
use ropey::Rope;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use vireo_editor_core::{Point, TextChange};

use crate::LspError;
use crate::folding::{self, FoldingRange};
use crate::inlays::{self, InlayHint};
use crate::launch::{Launched, Launcher, LocalLauncher, ServerProcess};
use crate::position::{PositionEncoding, lsp_position, lsp_range};
use crate::symbols::{self, Symbol};
use crate::transport::{Callback, Handler, Transport};
use crate::uri::{UriMap, uri_from_path};

mod pull;

use pull::Pull;

// How long a server gets to answer `shutdown` and to exit afterwards.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

// Beyond this many edits in one notification, resending the text is cheaper than checking
// each edit against the later ones.
const MAX_INCREMENTAL_CHANGES: usize = 64;

/// How to start a language server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    /// Name shown to the user and used to tell servers apart.
    pub name: String,
    /// Executable, either a path or a name to look up on `PATH`.
    pub command: PathBuf,
    /// Arguments passed to the executable.
    pub args: Vec<String>,
    /// LSP language ids the server handles, such as `rust` or `typescriptreact`.
    pub language_ids: Vec<String>,
}

/// What a server is configured with besides how it starts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ServerOptions {
    /// Handed to the server in its handshake: what it is configured with before it starts,
    /// such as the bundles that the Java server loads.
    pub initialization_options: Option<Value>,
    /// The settings of the server by section, which it gets when it asks for them with
    /// `workspace/configuration`: `{"evenBetterToml": {"schema": {...}}}` answers a request for
    /// the section `evenBetterToml`, and one for `evenBetterToml.schema` its `schema`.
    pub settings: Option<Value>,
    /// Variables set in the environment of the server's process, such as the toolchain a
    /// server that runs the compiler is pinned to.
    pub env: Vec<(String, String)>,
    /// Ask the server for the diagnostics of a document, with `textDocument/diagnostic`, when it
    /// answers that, as the servers that do not publish them need. Off, a server that
    /// can do both publishes them.
    pub pull_diagnostics: bool,
}

/// Something the server reported on its own initiative.
///
/// Events are delivered in the order the server sent them, on a background thread.
#[derive(Debug, Clone)]
pub enum ServerEvent {
    /// The full set of diagnostics for one document, replacing the previous set.
    Diagnostics {
        /// Document the diagnostics belong to.
        uri: Uri,
        /// Document version the diagnostics were computed for, when the server says.
        version: Option<i32>,
        /// Positions use the server's [`PositionEncoding`].
        diagnostics: Vec<Diagnostic>,
    },
    /// Progress of a long-running server task such as indexing.
    Progress {
        /// Identifies the task across its begin, report and end messages.
        token: String,
        /// Set on the first message of a task.
        title: Option<String>,
        /// Detail of the current step.
        message: Option<String>,
        /// Completion from 0 to 100, when the server knows.
        percentage: Option<u32>,
        /// The task finished.
        done: bool,
    },
    /// A message for the server log (`window/logMessage`).
    LogMessage {
        /// Severity.
        level: MessageType,
        /// Text of the message.
        message: String,
    },
    /// A message the server wants the user to see (`window/showMessage`).
    ShowMessage {
        /// Severity.
        level: MessageType,
        /// Text of the message.
        message: String,
    },
    /// The server asks for edits to be made (`workspace/applyEdit`), as
    /// part of running one of its commands. It is told they were applied.
    ApplyEdit {
        /// What the edit does, to show the user.
        label: Option<String>,
        /// The edits.
        edit: WorkspaceEdit,
    },
    /// The inlay hints the server gave are out of date, for instance once it
    /// has finished indexing (`workspace/inlayHint/refresh`); ask again.
    InlayHintsStale,
    /// The server stopped; every pending request has failed.
    Exited {
        /// Exit code, when the process was ours and reported one.
        status: Option<i32>,
        /// The last lines the process wrote to its error output, which
        /// usually say why it stopped.
        stderr: Option<String>,
    },
}

/// Normalized answer to a completion request.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CompletionResult {
    /// Candidates, in the server's order.
    pub items: Vec<CompletionItem>,
    /// The list is partial and must be requested again as the user types.
    pub is_incomplete: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyncKind {
    None,
    Full,
    Incremental,
}

struct Negotiated {
    capabilities: ServerCapabilities,
    encoding: PositionEncoding,
    sync: SyncKind,
    save: bool,
    save_text: bool,
}

impl Negotiated {
    fn new(capabilities: ServerCapabilities) -> Self {
        let encoding = PositionEncoding::from_kind(capabilities.position_encoding.as_ref());
        let sync = match &capabilities.text_document_sync {
            // A server that says nothing is assumed to want whole documents.
            None => SyncKind::Full,
            Some(TextDocumentSyncCapability::Kind(kind)) => sync_kind(*kind),
            Some(TextDocumentSyncCapability::Options(options)) => {
                options.change.map_or(SyncKind::None, sync_kind)
            }
        };
        let (save, save_text) = match &capabilities.text_document_sync {
            Some(TextDocumentSyncCapability::Options(options)) => match &options.save {
                Some(TextDocumentSyncSaveOptions::Supported(enabled)) => (*enabled, false),
                Some(TextDocumentSyncSaveOptions::SaveOptions(save)) => {
                    (true, save.include_text.unwrap_or(false))
                }
                None => (false, false),
            },
            _ => (false, false),
        };
        Self {
            capabilities,
            encoding,
            sync,
            save,
            save_text,
        }
    }
}

fn sync_kind(kind: TextDocumentSyncKind) -> SyncKind {
    if kind == TextDocumentSyncKind::INCREMENTAL {
        SyncKind::Incremental
    } else if kind == TextDocumentSyncKind::FULL {
        SyncKind::Full
    } else {
        SyncKind::None
    }
}

// Work that needs the negotiated settings. It gets the error instead when the handshake failed.
type Task = Box<dyn FnOnce(Result<&Negotiated, &LspError>) + Send>;

enum Gate {
    Starting(Vec<Task>),
    Ready,
    Failed(LspError),
}

// Everything sent to the server goes through the gate, so what callers issue before the
// handshake ends is replayed in the same order once it has.
struct Core {
    transport: Transport,
    gate: Mutex<Gate>,
    negotiated: OnceLock<Negotiated>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Core {
    fn submit(&self, task: Task) {
        let mut gate = lock(&self.gate);
        match &mut *gate {
            Gate::Starting(queue) => queue.push(task),
            Gate::Ready => task(Ok(self.ready())),
            Gate::Failed(error) => task(Err(error)),
        }
    }

    fn ready(&self) -> &Negotiated {
        self.negotiated
            .get()
            .expect("negotiated settings are stored before the gate opens")
    }

    fn open(&self, negotiated: Negotiated) {
        // Only the handshake thread calls this, once.
        let _ = self.negotiated.set(negotiated);
        let mut gate = lock(&self.gate);
        let Gate::Starting(queue) = std::mem::replace(&mut *gate, Gate::Ready) else {
            return;
        };
        for task in queue {
            task(Ok(self.ready()));
        }
    }

    fn fail(&self, error: &LspError) {
        let mut gate = lock(&self.gate);
        let Gate::Starting(queue) = std::mem::replace(&mut *gate, Gate::Failed(error.clone()))
        else {
            return;
        };
        for task in queue {
            task(Err(error));
        }
    }
}

/// A language server and the connection to it.
///
/// Calls may be made as soon as [`start`](Self::start) returns. The handshake runs in the
/// background and everything issued meanwhile is sent after it, in call order. Messages
/// sent from one thread reach the server in the order they were issued, notifications
/// and requests alike, so a request always sees the document changes made before it.
pub struct LanguageServer {
    name: String,
    core: Arc<Core>,
    process: Option<SharedProcess>,
    settings: SharedSettings,
    /// Set for a server that is asked for its diagnostics.
    pull: Option<Arc<Pull>>,
}

/// Where what the server reports goes. Shared by the threads that report.
#[derive(Clone)]
struct Emit(Arc<Mutex<Sink>>);

/// What receives the events of a server.
type Sink = Box<dyn Fn(ServerEvent) + Send>;

impl Emit {
    fn new(on_event: impl Fn(ServerEvent) + Send + 'static) -> Self {
        Self(Arc::new(Mutex::new(Box::new(on_event))))
    }

    fn send(&self, event: ServerEvent) {
        (lock(&self.0))(event);
    }
}

/// The settings of a server, which its handler answers `workspace/configuration` from and
/// [`LanguageServer::update_settings`] replaces.
type SharedSettings = Arc<Mutex<Option<Value>>>;

/// The process of a server, held by the client and by what watches for its end.
type SharedProcess = Arc<Mutex<Box<dyn ServerProcess>>>;

impl LanguageServer {
    /// Starts the server process for the workspace at `root` and begins the handshake.
    ///
    /// `on_event` runs on a background thread, in order; keep it short, for instance by
    /// forwarding into a channel. Fails when the executable cannot be found or started.
    pub fn start(
        config: &ServerConfig,
        root: &Path,
        on_event: impl Fn(ServerEvent) + Send + 'static,
    ) -> Result<Self, LspError> {
        Self::start_with(&LocalLauncher, config, root, on_event)
    }

    /// Starts the server as `launcher` does, which may run it on another machine, and
    /// begins the handshake. `root` is the folder of the workspace as this machine knows
    /// it. See [`start`](Self::start).
    pub fn start_with(
        launcher: &dyn Launcher,
        config: &ServerConfig,
        root: &Path,
        on_event: impl Fn(ServerEvent) + Send + 'static,
    ) -> Result<Self, LspError> {
        Self::start_with_options(launcher, config, root, ServerOptions::default(), on_event)
    }

    /// Like [`start_with`](Self::start_with), configuring the server with `options`.
    pub fn start_with_options(
        launcher: &dyn Launcher,
        config: &ServerConfig,
        root: &Path,
        options: ServerOptions,
        on_event: impl Fn(ServerEvent) + Send + 'static,
    ) -> Result<Self, LspError> {
        // Checked first so a bad root does not leave a process behind.
        let root_uri = uri_from_path(root)?;
        let Launched {
            reader,
            writer,
            stderr,
            process,
            uri_map,
            local,
        } = launcher.launch(config, root, &options.env)?;
        let tail = drain_stderr(&config.name, stderr);
        let process = Arc::new(Mutex::new(process));
        let wiring = Wiring {
            process: Some((Arc::clone(&process), tail)),
            uri_map,
            local,
            options,
        };
        Self::connect(
            &config.name,
            reader,
            writer,
            wiring,
            &root_uri,
            root,
            on_event,
        )
        .inspect_err(|_| lock(&process).kill())
    }

    pub(crate) fn connect<R, W>(
        name: &str,
        reader: R,
        writer: W,
        wiring: Wiring,
        root_uri: &Uri,
        root: &Path,
        on_event: impl Fn(ServerEvent) + Send + 'static,
    ) -> Result<Self, LspError>
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
    {
        let Wiring {
            process,
            uri_map,
            local,
            options,
        } = wiring;
        // The environment was for the launcher, which has started the process by now.
        let ServerOptions {
            initialization_options,
            settings,
            env: _,
            pull_diagnostics,
        } = options;
        let (process, stderr) = process.unzip();
        let pushed = settings.clone();
        let settings: SharedSettings = Arc::new(Mutex::new(settings));
        let emit = Emit::new(on_event);
        let pull = pull_diagnostics.then(|| Pull::new(emit.clone()));
        let handler = EventHandler {
            emit,
            process: process.clone(),
            stderr,
            settings: Arc::clone(&settings),
            pull: pull.clone(),
        };
        let transport = Transport::spawn(name, reader, writer, Box::new(handler), uri_map)?;
        if let Some(pull) = &pull {
            pull.attach(transport.clone());
        }
        let core = Arc::new(Core {
            transport,
            gate: Mutex::new(Gate::Starting(Vec::new())),
            negotiated: OnceLock::new(),
        });
        // Sent from here so it is the first thing the server receives.
        let answer = core.transport.request_future(
            "initialize",
            initialize_params(
                root_uri,
                root,
                local,
                initialization_options,
                pull_diagnostics,
            ),
        );
        let for_thread = Arc::clone(&core);
        let for_pull = pull.clone();
        std::thread::Builder::new()
            .name(format!("lsp-{name}-handshake"))
            .spawn(move || {
                finish_handshake(&for_thread, answer, pushed.as_ref(), for_pull.as_deref());
            })
            .map_err(|error| LspError::Spawn(error.to_string()))?;
        Ok(Self {
            name: name.to_owned(),
            core,
            process,
            settings,
            pull,
        })
    }

    /// Replaces the settings the server is configured with, as [`ServerOptions::settings`] gave
    /// them, and tells it with `workspace/didChangeConfiguration`; the servers that ask for
    /// their settings are told to ask again, as that notification does for them. The server
    /// keeps running, with its documents open.
    pub fn update_settings(&self, settings: &Value) {
        *lock(&self.settings) = Some(settings.clone());
        self.notify_when_ready(
            "workspace/didChangeConfiguration",
            json!({"settings": settings}),
        );
    }

    /// Name from the [`ServerConfig`].
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What the server announced it can do, or `None` until the handshake has finished.
    pub fn capabilities(&self) -> Option<&ServerCapabilities> {
        self.core.negotiated.get().map(|n| &n.capabilities)
    }

    /// Unit of the columns in every position exchanged with the server. UTF-16 until the
    /// handshake has finished, which is also what the server assumes if it never chooses.
    pub fn position_encoding(&self) -> PositionEncoding {
        self.core
            .negotiated
            .get()
            .map_or(PositionEncoding::Utf16, |n| n.encoding)
    }

    /// Tells the server a document was opened with `text`.
    ///
    /// `text` is copied into a string right away, so avoid opening very large files.
    pub fn did_open(
        &self,
        path: &Path,
        language_id: &str,
        version: i32,
        text: &Rope,
    ) -> Result<(), LspError> {
        let uri = uri_from_path(path)?;
        let params = json!({"textDocument": {
            "uri": uri.as_str(),
            "languageId": language_id,
            "version": version,
            "text": text.to_string(),
        }});
        self.notify_document("textDocument/didOpen", params, uri, Some(version));
        Ok(())
    }

    /// Tells the server a document changed.
    ///
    /// `changes` are those the buffer logged between the version the server has and
    /// `after`, as returned by `Buffer::changes_since`; pass an empty slice when they are
    /// unknown and the whole text is sent. `before` is the text the server has now.
    ///
    /// The edits are sent incrementally when the server supports it and each edit's
    /// position can be derived cheaply and exactly:
    ///
    /// - With UTF-8 positions the buffer's byte columns are used as they are.
    /// - With UTF-16 positions a column depends on the text at that step, which is only
    ///   at hand for a single edit with `before` given. Otherwise the whole text is sent.
    /// - Edits whose inserted text a later edit rewrote, and very long edit lists, are sent
    ///   as the whole text too.
    pub fn did_change(
        &self,
        path: &Path,
        version: i32,
        before: Option<&Rope>,
        changes: &[TextChange],
        after: &Rope,
    ) -> Result<(), LspError> {
        let uri = uri_from_path(path)?;
        let before = before.cloned();
        let changes = changes.to_vec();
        let after = after.clone();
        let transport = self.core.transport.clone();
        let pull = self.pull.clone();
        self.core.submit(Box::new(move |negotiated| {
            let Ok(negotiated) = negotiated else { return };
            if negotiated.sync == SyncKind::None {
                return;
            }
            let content = content_changes(negotiated, before.as_ref(), &changes, &after);
            transport.notify(
                "textDocument/didChange",
                json!({
                    "textDocument": {"uri": uri.as_str(), "version": version},
                    "contentChanges": content,
                }),
            );
            if let Some(pull) = &pull {
                pull.document(&uri, Some(version));
            }
        }));
        Ok(())
    }

    /// Tells the server a document was saved. `text` is only sent when the server asked for it.
    pub fn did_save(&self, path: &Path, text: Option<&Rope>) -> Result<(), LspError> {
        let uri = uri_from_path(path)?;
        let text = text.cloned();
        let transport = self.core.transport.clone();
        let pull = self.pull.clone();
        self.core.submit(Box::new(move |negotiated| {
            let Ok(negotiated) = negotiated else { return };
            if !negotiated.save {
                return;
            }
            let mut params = json!({"textDocument": {"uri": uri.as_str()}});
            if let (true, Some(text)) = (negotiated.save_text, &text) {
                params["text"] = Value::String(text.to_string());
            }
            transport.notify("textDocument/didSave", params);
            // What a save changes, such as the files of other documents, is for the server to
            // say with a refresh.
            if let Some(pull) = &pull {
                pull.document(&uri, None);
            }
        }));
        Ok(())
    }

    /// Tells the server a document was closed.
    pub fn did_close(&self, path: &Path) -> Result<(), LspError> {
        let uri = uri_from_path(path)?;
        let params = json!({"textDocument": {"uri": uri.as_str()}});
        if let Some(pull) = &self.pull {
            pull.forget(&uri);
        }
        self.notify_when_ready("textDocument/didClose", params);
        Ok(())
    }

    /// Hover information at `point`. `rope` is the text the server currently has.
    pub fn hover(
        &self,
        path: &Path,
        rope: &Rope,
        point: Point,
    ) -> impl Future<Output = Result<Option<Hover>, LspError>> + Send + use<> {
        self.request(
            "textDocument/hover",
            position_params(path, rope, point, None),
        )
    }

    /// Where the symbol at `point` is defined; links are reduced to their target selection.
    pub fn definition(
        &self,
        path: &Path,
        rope: &Rope,
        point: Point,
    ) -> impl Future<Output = Result<Vec<Location>, LspError>> + Send + use<> {
        let answer = self.request::<Value, _>(
            "textDocument/definition",
            position_params(path, rope, point, None),
        );
        async move { definition_locations(answer.await?) }
    }

    /// Completion candidates at `point`. `trigger` is the character that was just typed
    /// when it is one the server listed as a trigger character.
    pub fn completion(
        &self,
        path: &Path,
        rope: &Rope,
        point: Point,
        trigger: Option<char>,
    ) -> impl Future<Output = Result<CompletionResult, LspError>> + Send + use<> {
        let context = match trigger {
            Some(character) => json!({"triggerKind": 2, "triggerCharacter": character.to_string()}),
            None => json!({"triggerKind": 1}),
        };
        let answer = self.request::<Value, _>(
            "textDocument/completion",
            position_params(path, rope, point, Some(context)),
        );
        async move { completion_result(answer.await?) }
    }

    /// Whether the server fills in the documentation, the detail and the edits
    /// of a completion item when asked (`completionItem/resolve`). False until
    /// the handshake has finished.
    pub fn supports_completion_resolve(&self) -> bool {
        self.capabilities()
            .and_then(|capabilities| capabilities.completion_provider.as_ref())
            .and_then(|provider| provider.resolve_provider)
            .unwrap_or(false)
    }

    /// Fills in the details the server left out of a completion item.
    pub fn resolve_completion(
        &self,
        item: &CompletionItem,
    ) -> impl Future<Output = Result<CompletionItem, LspError>> + Send + use<> {
        let params =
            serde_json::to_value(item).map_err(|error| LspError::Protocol(error.to_string()));
        self.request("completionItem/resolve", move |_| params)
    }

    /// Signature help for the call surrounding `point`.
    pub fn signature_help(
        &self,
        path: &Path,
        rope: &Rope,
        point: Point,
    ) -> impl Future<Output = Result<Option<SignatureHelp>, LspError>> + Send + use<> {
        self.request(
            "textDocument/signatureHelp",
            position_params(path, rope, point, None),
        )
    }

    /// Every place the symbol at `point` is used, the declaration included.
    pub fn references(
        &self,
        path: &Path,
        rope: &Rope,
        point: Point,
    ) -> impl Future<Output = Result<Vec<Location>, LspError>> + Send + use<> {
        let answer = self.request::<Option<Vec<Location>>, _>(
            "textDocument/references",
            position_params(path, rope, point, Some(json!({"includeDeclaration": true}))),
        );
        async move { Ok(answer.await?.unwrap_or_default()) }
    }

    /// The edits that rename the symbol at `point` to `new_name`, by file.
    pub fn rename(
        &self,
        path: &Path,
        rope: &Rope,
        point: Point,
        new_name: &str,
    ) -> impl Future<Output = Result<Vec<FileEdits>, LspError>> + Send + use<> {
        let params = position_params(path, rope, point, None);
        let new_name = new_name.to_owned();
        let answer = self.request::<Option<WorkspaceEdit>, _>("textDocument/rename", move |n| {
            let mut value = params(n)?;
            value["newName"] = Value::String(new_name);
            Ok(value)
        });
        async move { Ok(answer.await?.map(file_edits).unwrap_or_default()) }
    }

    /// The symbols of a document in the order they appear; nested ones follow the symbol that
    /// holds them.
    pub fn document_symbols(
        &self,
        path: &Path,
    ) -> impl Future<Output = Result<Vec<Symbol>, LspError>> + Send + use<> {
        let uri = uri_from_path(path);
        let params = uri
            .clone()
            .map(|uri| json!({"textDocument": {"uri": uri.as_str()}}));
        let answer = self.request::<Option<DocumentSymbolResponse>, _>(
            "textDocument/documentSymbol",
            move |_| params,
        );
        async move {
            let Some(response) = answer.await? else {
                return Ok(Vec::new());
            };
            Ok(symbols::document_symbols(&uri?, response))
        }
    }

    /// The symbols across the workspace whose names match `query`, best matches first.
    pub fn workspace_symbols(
        &self,
        query: &str,
    ) -> impl Future<Output = Result<Vec<Symbol>, LspError>> + Send + use<> {
        let query = query.to_owned();
        let answer = self
            .request::<Option<WorkspaceSymbolResponse>, _>("workspace/symbol", move |_| {
                Ok(json!({"query": query}))
            });
        async move {
            Ok(answer
                .await?
                .map(symbols::workspace_symbols)
                .unwrap_or_default())
        }
    }

    /// Whether the server announced inlay hints. False until the handshake
    /// has finished.
    pub fn supports_inlay_hints(&self) -> bool {
        self.capabilities().is_some_and(inlays::supported)
    }

    /// The inlay hints within `range`. `rope` is the text the server
    /// currently has; hint positions use the server's encoding.
    pub fn inlay_hints(
        &self,
        path: &Path,
        rope: &Rope,
        range: Range<Point>,
    ) -> impl Future<Output = Result<Vec<InlayHint>, LspError>> + Send + use<> {
        let uri = uri_from_path(path);
        let rope = rope.clone();
        let answer = self.request::<Option<Vec<lsp_types::InlayHint>>, _>(
            "textDocument/inlayHint",
            move |negotiated| {
                let range = lsp_range(&rope, range, negotiated.encoding);
                Ok(json!({
                    "textDocument": {"uri": uri?.as_str()},
                    "range": serde_json::to_value(range)
                        .map_err(|error| LspError::Protocol(error.to_string()))?,
                }))
            },
        );
        async move { Ok(inlays::inlay_hints(answer.await?.unwrap_or_default())) }
    }

    /// Whether the server announced folding ranges. False until the handshake
    /// has finished.
    pub fn supports_folding_ranges(&self) -> bool {
        self.capabilities().is_some_and(folding::supported)
    }

    /// The ranges of lines the server says can be folded, in its order.
    pub fn folding_ranges(
        &self,
        path: &Path,
    ) -> impl Future<Output = Result<Vec<FoldingRange>, LspError>> + Send + use<> {
        let params = uri_from_path(path).map(|uri| json!({"textDocument": {"uri": uri.as_str()}}));
        let answer = self
            .request::<Option<Vec<folding::RawRange>>, _>("textDocument/foldingRange", move |_| {
                params
            });
        async move { Ok(folding::folding_ranges(answer.await?.unwrap_or_default())) }
    }

    /// Edits that format the whole document with the given indentation.
    pub fn formatting(
        &self,
        path: &Path,
        tab_size: u32,
        insert_spaces: bool,
    ) -> impl Future<Output = Result<Vec<TextEdit>, LspError>> + Send + use<> {
        let uri = uri_from_path(path);
        let answer =
            self.request::<Option<Vec<TextEdit>>, _>("textDocument/formatting", move |_| {
                Ok(json!({
                    "textDocument": {"uri": uri?.as_str()},
                    "options": {"tabSize": tab_size, "insertSpaces": insert_spaces},
                }))
            });
        async move { Ok(answer.await?.unwrap_or_default()) }
    }

    /// Edits that format `range` of the document, whose text is `rope`, with the given
    /// indentation.
    pub fn range_formatting(
        &self,
        path: &Path,
        rope: &Rope,
        range: Range<Point>,
        tab_size: u32,
        insert_spaces: bool,
    ) -> impl Future<Output = Result<Vec<TextEdit>, LspError>> + Send + use<> {
        let uri = uri_from_path(path);
        let rope = rope.clone();
        let answer = self.request::<Option<Vec<TextEdit>>, _>(
            "textDocument/rangeFormatting",
            move |negotiated| {
                let range = lsp_range(&rope, range, negotiated.encoding);
                Ok(json!({
                    "textDocument": {"uri": uri?.as_str()},
                    "range": serde_json::to_value(range)
                        .map_err(|error| LspError::Protocol(error.to_string()))?,
                    "options": {"tabSize": tab_size, "insertSpaces": insert_spaces},
                }))
            },
        );
        async move { Ok(answer.await?.unwrap_or_default()) }
    }

    /// Fixes and refactorings for `range`, given the diagnostics there.
    pub fn code_actions(
        &self,
        path: &Path,
        rope: &Rope,
        range: Range<Point>,
        diagnostics: Vec<Diagnostic>,
    ) -> impl Future<Output = Result<Vec<CodeAction>, LspError>> + Send + use<> {
        let uri = uri_from_path(path);
        let rope = rope.clone();
        let answer = self.request::<Option<Vec<CodeActionOrCommand>>, _>(
            "textDocument/codeAction",
            move |negotiated| {
                let range = lsp_range(&rope, range, negotiated.encoding);
                Ok(json!({
                    "textDocument": {"uri": uri?.as_str()},
                    "range": serde_json::to_value(range)
                        .map_err(|error| LspError::Protocol(error.to_string()))?,
                    "context": {"diagnostics": diagnostics},
                }))
            },
        );
        async move {
            Ok(answer
                .await?
                .unwrap_or_default()
                .into_iter()
                .map(|item| match item {
                    CodeActionOrCommand::CodeAction(action) => action,
                    // A bare command is an action that only runs it.
                    CodeActionOrCommand::Command(command) => CodeAction {
                        title: command.title.clone(),
                        command: Some(command),
                        ..CodeAction::default()
                    },
                })
                .collect())
        }
    }

    /// Fills in the edit of an action the server sent without one.
    pub fn resolve_code_action(
        &self,
        action: CodeAction,
    ) -> impl Future<Output = Result<CodeAction, LspError>> + Send + use<> {
        self.request("codeAction/resolve", move |_| {
            serde_json::to_value(action).map_err(|error| LspError::Protocol(error.to_string()))
        })
    }

    /// Runs a command of the server, such as one attached to a code action.
    pub fn execute_command(
        &self,
        command: lsp_types::Command,
    ) -> impl Future<Output = Result<Value, LspError>> + Send + use<> {
        self.request("workspace/executeCommand", move |_| {
            Ok(json!({
                "command": command.command,
                "arguments": command.arguments.unwrap_or_default(),
            }))
        })
    }

    /// Asks the server to shut down and waits for it, killing the process if it lingers
    /// past about two seconds. Blocks, so call it off the UI thread.
    pub fn shutdown(self) {
        let deadline = Instant::now() + SHUTDOWN_GRACE;
        let (sender, receiver) = mpsc::channel();
        self.dispatch(
            "shutdown",
            |_| Ok(Value::Null),
            Box::new(move |result| {
                let _ = sender.send(result);
            }),
        );
        // A server that never answers is killed below like one that never exits.
        let _ = receiver.recv_timeout(SHUTDOWN_GRACE);
        self.notify_when_ready("exit", Value::Null);
        if let Some(process) = &self.process {
            while Instant::now() < deadline {
                if lock(process).try_exit().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        // Drop kills what is left.
    }

    /// Sends a notification about the document `uri`, which is then asked about when the server
    /// is asked for diagnostics.
    fn notify_document(&self, method: &'static str, params: Value, uri: Uri, version: Option<i32>) {
        let transport = self.core.transport.clone();
        let pull = self.pull.clone();
        self.core.submit(Box::new(move |negotiated| {
            if negotiated.is_err() {
                return;
            }
            transport.notify(method, params);
            if let Some(pull) = &pull {
                pull.document(&uri, version);
            }
        }));
    }

    fn notify_when_ready(&self, method: &'static str, params: Value) {
        let transport = self.core.transport.clone();
        self.core.submit(Box::new(move |negotiated| {
            if negotiated.is_ok() {
                transport.notify(method, params);
            }
        }));
    }

    fn dispatch(
        &self,
        method: &'static str,
        params: impl FnOnce(&Negotiated) -> Result<Value, LspError> + Send + 'static,
        callback: Callback,
    ) {
        let transport = self.core.transport.clone();
        self.core.submit(Box::new(move |negotiated| {
            match negotiated.map_err(Clone::clone).and_then(params) {
                Ok(params) => transport.request(method, params, callback),
                Err(error) => callback(Err(error)),
            }
        }));
    }

    // The request is queued when this is called, not when the future is first polled,
    // which is what keeps it ordered with the notifications around it.
    fn request<T, P>(
        &self,
        method: &'static str,
        params: P,
    ) -> impl Future<Output = Result<T, LspError>> + Send + use<T, P>
    where
        T: DeserializeOwned + Send + 'static,
        P: FnOnce(&Negotiated) -> Result<Value, LspError> + Send + 'static,
    {
        let (sender, receiver) = oneshot::channel();
        self.dispatch(
            method,
            params,
            Box::new(move |result| {
                let _ = sender.send(result);
            }),
        );
        async move {
            let value = receiver.await.unwrap_or(Err(LspError::ServerExited))?;
            serde_json::from_value(value).map_err(|error| LspError::Protocol(error.to_string()))
        }
    }
}

impl Drop for LanguageServer {
    fn drop(&mut self) {
        if let Some(process) = &self.process {
            lock(process).kill();
        }
    }
}

/// Ends the handshake: tells the server it may start and, when there are settings, what they are,
/// as the servers that wait to be told rather than ask for them (the JSON server is one) need.
fn finish_handshake(
    core: &Core,
    answer: impl Future<Output = Result<Value, LspError>>,
    settings: Option<&Value>,
    pull: Option<&Pull>,
) {
    match futures::executor::block_on(answer) {
        Ok(result) => {
            let capabilities = result.get("capabilities").cloned().unwrap_or(Value::Null);
            let capabilities = serde_json::from_value(capabilities).unwrap_or_else(|error| {
                tracing::warn!(%error, "unreadable server capabilities, assuming none");
                ServerCapabilities::default()
            });
            if let Some(pull) = pull
                && capabilities.diagnostic_provider.is_some()
            {
                pull.enable();
            }
            core.transport.notify("initialized", json!({}));
            if let Some(settings) = settings {
                core.transport.notify(
                    "workspace/didChangeConfiguration",
                    json!({"settings": settings}),
                );
            }
            core.open(Negotiated::new(capabilities));
        }
        Err(error) => {
            tracing::warn!(%error, "language server handshake failed");
            core.fail(&LspError::Initialize(error.to_string()));
        }
    }
}

// Every `SymbolKind` of the protocol, so servers need not fall back to the older ones.
const SYMBOL_KINDS: std::ops::RangeInclusive<u32> = 1..=26;

fn client_capabilities(pull_diagnostics: bool) -> Value {
    let symbol_kinds = json!({"valueSet": SYMBOL_KINDS.collect::<Vec<u32>>()});
    let mut capabilities = json!({
        "general": {"positionEncodings": ["utf-8", "utf-16"]},
        "textDocument": {
            "synchronization": {
                "dynamicRegistration": false,
                "willSave": false,
                "willSaveWaitUntil": false,
                "didSave": true,
            },
            "completion": {
                "dynamicRegistration": false,
                "contextSupport": true,
                "completionItem": {
                    "snippetSupport": true,
                    "labelDetailsSupport": true,
                    "insertReplaceSupport": false,
                    "documentationFormat": ["markdown", "plaintext"],
                    "resolveSupport": {
                        "properties": ["documentation", "detail", "additionalTextEdits"],
                    },
                },
            },
            "hover": {
                "dynamicRegistration": false,
                "contentFormat": ["markdown", "plaintext"],
            },
            "definition": {"dynamicRegistration": false, "linkSupport": true},
            "references": {"dynamicRegistration": false},
            "rename": {"dynamicRegistration": false, "prepareSupport": false},
            "formatting": {"dynamicRegistration": false},
            "rangeFormatting": {"dynamicRegistration": false},
            "inlayHint": {"dynamicRegistration": false},
            "foldingRange": {"dynamicRegistration": false, "lineFoldingOnly": true},
            "documentSymbol": {
                "dynamicRegistration": false,
                "hierarchicalDocumentSymbolSupport": true,
                "symbolKind": symbol_kinds,
            },
            "codeAction": {
                "dynamicRegistration": false,
                "isPreferredSupport": true,
                "dataSupport": true,
                "resolveSupport": {"properties": ["edit"]},
                "codeActionLiteralSupport": {"codeActionKind": {"valueSet": [
                    "", "quickfix", "refactor", "refactor.extract", "refactor.inline",
                    "refactor.rewrite", "source", "source.organizeImports",
                ]}},
            },
            "publishDiagnostics": {"relatedInformation": false, "versionSupport": true},
            "signatureHelp": {
                "dynamicRegistration": false,
                "signatureInformation": {
                    "documentationFormat": ["markdown", "plaintext"],
                },
            },
        },
        "window": {"workDoneProgress": true},
        "workspace": {
            "applyEdit": true,
            "configuration": true,
            "workspaceFolders": true,
            "workspaceEdit": {"documentChanges": true},
            "inlayHint": {"refreshSupport": true},
            "symbol": {"dynamicRegistration": false, "symbolKind": symbol_kinds},
        },
    });
    if pull_diagnostics {
        capabilities["textDocument"]["diagnostic"] =
            json!({"dynamicRegistration": false, "relatedDocumentSupport": false});
        capabilities["workspace"]["diagnostics"] = json!({"refreshSupport": true});
    }
    capabilities
}

fn initialize_params(
    root_uri: &Uri,
    root: &Path,
    local: bool,
    initialization_options: Option<Value>,
    pull_diagnostics: bool,
) -> Value {
    let folder = root.file_name().map_or_else(
        || "workspace".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    let mut params = json!({
        // A server on another machine cannot see this process, and would end as soon as it
        // failed to find it.
        "processId": local.then(std::process::id),
        "clientInfo": {"name": "Vireo", "version": env!("CARGO_PKG_VERSION")},
        "rootUri": root_uri.as_str(),
        "workspaceFolders": [{"uri": root_uri.as_str(), "name": folder}],
        "capabilities": client_capabilities(pull_diagnostics),
    });
    if let Some(options) = initialization_options {
        params["initializationOptions"] = options;
    }
    params
}

fn position_json(position: Position) -> Value {
    json!({"line": position.line, "character": position.character})
}

fn position_params(
    path: &Path,
    rope: &Rope,
    point: Point,
    context: Option<Value>,
) -> impl FnOnce(&Negotiated) -> Result<Value, LspError> + Send + use<> {
    let uri = uri_from_path(path);
    let rope = rope.clone();
    move |negotiated| {
        let uri = uri?;
        let position = lsp_position(&rope, point, negotiated.encoding);
        let mut params = json!({
            "textDocument": {"uri": uri.as_str()},
            "position": position_json(position),
        });
        if let Some(context) = context {
            params["context"] = context;
        }
        Ok(params)
    }
}

/// Text edits for one file, from a rename or another workspace edit.
#[derive(Debug, Clone, PartialEq)]
pub struct FileEdits {
    /// The file the edits apply to.
    pub uri: Uri,
    /// Edits in the server's position encoding, against the file as the
    /// server last saw it.
    pub edits: Vec<TextEdit>,
}

/// Flattens both shapes of a workspace edit into edits per file; file
/// creations, renames and deletions are not supported and are skipped.
pub fn file_edits(edit: WorkspaceEdit) -> Vec<FileEdits> {
    let mut out: Vec<FileEdits> = Vec::new();
    if let Some(changes) = edit.document_changes {
        let documents = match changes {
            DocumentChanges::Edits(edits) => edits,
            DocumentChanges::Operations(operations) => operations
                .into_iter()
                .filter_map(|operation| match operation {
                    DocumentChangeOperation::Edit(edit) => Some(edit),
                    DocumentChangeOperation::Op(_) => None,
                })
                .collect(),
        };
        for document in documents {
            out.push(FileEdits {
                uri: document.text_document.uri,
                edits: document
                    .edits
                    .into_iter()
                    .map(|edit| match edit {
                        OneOf::Left(edit) => edit,
                        OneOf::Right(annotated) => annotated.text_edit,
                    })
                    .collect(),
            });
        }
    } else if let Some(changes) = edit.changes {
        out.extend(
            changes
                .into_iter()
                .map(|(uri, edits)| FileEdits { uri, edits }),
        );
    }
    out
}

fn definition_locations(value: Value) -> Result<Vec<Location>, LspError> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    let response: GotoDefinitionResponse =
        serde_json::from_value(value).map_err(|error| LspError::Protocol(error.to_string()))?;
    Ok(match response {
        GotoDefinitionResponse::Scalar(location) => vec![location],
        GotoDefinitionResponse::Array(locations) => locations,
        GotoDefinitionResponse::Link(links) => links
            .into_iter()
            .map(|link| Location::new(link.target_uri, link.target_selection_range))
            .collect(),
    })
}

fn completion_result(value: Value) -> Result<CompletionResult, LspError> {
    if value.is_null() {
        return Ok(CompletionResult::default());
    }
    let response: CompletionResponse =
        serde_json::from_value(value).map_err(|error| LspError::Protocol(error.to_string()))?;
    Ok(match response {
        CompletionResponse::Array(items) => CompletionResult {
            items,
            is_incomplete: false,
        },
        CompletionResponse::List(list) => CompletionResult {
            items: list.items,
            is_incomplete: list.is_incomplete,
        },
    })
}

fn content_changes(
    negotiated: &Negotiated,
    before: Option<&Rope>,
    changes: &[TextChange],
    after: &Rope,
) -> Vec<Value> {
    if negotiated.sync == SyncKind::Incremental
        && let Some(edits) = incremental_changes(negotiated.encoding, before, changes, after)
    {
        return edits;
    }
    vec![json!({"text": after.to_string()})]
}

// `None` means the edits cannot be expressed exactly and the whole text must be sent.
fn incremental_changes(
    encoding: PositionEncoding,
    before: Option<&Rope>,
    changes: &[TextChange],
    after: &Rope,
) -> Option<Vec<Value>> {
    if changes.is_empty() || changes.len() > MAX_INCREMENTAL_CHANGES {
        return None;
    }
    let mut edits = Vec::with_capacity(changes.len());
    for (index, change) in changes.iter().enumerate() {
        let (start, end) = match encoding {
            PositionEncoding::Utf8 => (
                Position::new(
                    to_u32(change.start_point.row)?,
                    to_u32(change.start_point.column)?,
                ),
                Position::new(
                    to_u32(change.old_end_point.row)?,
                    to_u32(change.old_end_point.column)?,
                ),
            ),
            // The line text at this step is only known for the first edit, from `before`.
            PositionEncoding::Utf16 if changes.len() == 1 => {
                let before = before?;
                (
                    lsp_position(before, change.start_point, encoding),
                    lsp_position(before, change.old_end_point, encoding),
                )
            }
            PositionEncoding::Utf16 => return None,
        };
        let inserted = inserted_range(change, &changes[index + 1..])?;
        let text = after.get_byte_slice(inserted)?.to_string();
        edits.push(json!({
            "range": {"start": position_json(start), "end": position_json(end)},
            "text": text,
        }));
    }
    Some(edits)
}

fn to_u32(value: usize) -> Option<u32> {
    u32::try_from(value).ok()
}

// Where the text `change` inserted ended up once `later` edits were applied, or `None` if
// one of them touched it. Edits before the insertion shift it; edits after leave it alone.
fn inserted_range(change: &TextChange, later: &[TextChange]) -> Option<Range<usize>> {
    let (mut start, mut end) = (change.start, change.new_end);
    if start == end {
        return Some(start..end);
    }
    for next in later {
        if next.old_end <= start {
            start = start - next.old_end + next.new_end;
            end = end - next.old_end + next.new_end;
        } else if next.start < end {
            return None;
        }
    }
    Some(start..end)
}

struct EventHandler {
    emit: Emit,
    process: Option<SharedProcess>,
    stderr: Option<Arc<StderrTail>>,
    settings: SharedSettings,
    pull: Option<Arc<Pull>>,
}

impl Handler for EventHandler {
    fn notification(&mut self, method: &str, params: Value) {
        let event = match method {
            "textDocument/publishDiagnostics" => parse::<PublishDiagnosticsParams>(method, params)
                .map(|params| ServerEvent::Diagnostics {
                    uri: params.uri,
                    version: params.version,
                    diagnostics: params.diagnostics,
                }),
            "$/progress" => parse::<ProgressParams>(method, params).map(progress_event),
            "window/logMessage" => {
                parse::<LogMessageParams>(method, params).map(|params| ServerEvent::LogMessage {
                    level: params.typ,
                    message: params.message,
                })
            }
            "window/showMessage" => {
                parse::<ShowMessageParams>(method, params).map(|params| ServerEvent::ShowMessage {
                    level: params.typ,
                    message: params.message,
                })
            }
            _ => {
                tracing::trace!(method, "ignoring server notification");
                None
            }
        };
        if let Some(event) = event {
            self.emit.send(event);
        }
    }

    fn request(&mut self, method: &str, params: &Value) -> Option<Value> {
        if method == "workspace/configuration" {
            return lock(&self.settings)
                .as_ref()
                .map(|settings| configuration(settings, params));
        }
        if method == "workspace/inlayHint/refresh" {
            self.emit.send(ServerEvent::InlayHintsStale);
            return Some(Value::Null);
        }
        if method == "workspace/diagnostic/refresh" {
            if let Some(pull) = &self.pull {
                pull.refresh();
            }
            return Some(Value::Null);
        }
        if method != "workspace/applyEdit" {
            return None;
        }
        let params = parse::<lsp_types::ApplyWorkspaceEditParams>(method, params.clone())?;
        self.emit.send(ServerEvent::ApplyEdit {
            label: params.label,
            edit: params.edit,
        });
        // The edit is made on the UI thread after this answer; servers only
        // use the answer to report a failure, which the editor shows itself.
        Some(json!({"applied": true}))
    }

    fn closed(self: Box<Self>) {
        let status = self
            .process
            .as_ref()
            .and_then(|process| wait_for_exit(process, SHUTDOWN_GRACE));
        let stderr = self.stderr.as_ref().and_then(|tail| tail.text());
        self.emit.send(ServerEvent::Exited { status, stderr });
    }
}

/// The answer to a `workspace/configuration` request: for each item the part of `settings`
/// its section names, `null` for a section they have none for, and all of them for an item
/// without a section.
fn configuration(settings: &Value, params: &Value) -> Value {
    let items = params
        .get("items")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    items
        .iter()
        .map(|item| match item.get("section").and_then(Value::as_str) {
            None => settings.clone(),
            Some(section) => section
                .split('.')
                .try_fold(settings, |value, key| value.get(key))
                .cloned()
                .unwrap_or(Value::Null),
        })
        .collect()
}

fn parse<T: DeserializeOwned>(method: &str, params: Value) -> Option<T> {
    serde_json::from_value(params)
        .inspect_err(|error| tracing::warn!(method, %error, "unreadable server notification"))
        .ok()
}

fn progress_event(params: ProgressParams) -> ServerEvent {
    let token = match params.token {
        NumberOrString::Number(number) => number.to_string(),
        NumberOrString::String(text) => text,
    };
    let ProgressParamsValue::WorkDone(progress) = params.value;
    let (title, message, percentage, done) = match progress {
        WorkDoneProgress::Begin(begin) => {
            (Some(begin.title), begin.message, begin.percentage, false)
        }
        WorkDoneProgress::Report(report) => (None, report.message, report.percentage, false),
        WorkDoneProgress::End(end) => (None, end.message, None, true),
    };
    ServerEvent::Progress {
        token,
        title,
        message,
        percentage,
        done,
    }
}

// The streams are closed, so the process is exiting or stuck; kill it if it does not go on its own.
fn wait_for_exit(process: &Mutex<Box<dyn ServerProcess>>, grace: Duration) -> Option<i32> {
    let deadline = Instant::now() + grace;
    loop {
        {
            let mut process = lock(process);
            match process.try_exit() {
                Some(status) => return status,
                None if Instant::now() >= deadline => {
                    process.kill();
                    return process.wait();
                }
                None => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// How a connection reaches the server behind it.
#[derive(Default)]
pub(crate) struct Wiring {
    /// The process and what it said on its error output; `None` for a connection that has
    /// none.
    pub(crate) process: Option<(SharedProcess, Arc<StderrTail>)>,
    /// How the URIs of files differ from the server's, when they do.
    pub(crate) uri_map: Option<UriMap>,
    /// Whether the server runs on this machine.
    pub(crate) local: bool,
    /// What the server is configured with.
    pub(crate) options: ServerOptions,
}

/// The last lines a server wrote to its error output.
pub(crate) struct StderrTail {
    lines: Mutex<std::collections::VecDeque<String>>,
    done: std::sync::atomic::AtomicBool,
}

impl StderrTail {
    const LINES: usize = 6;

    fn push(&self, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let mut lines = lock(&self.lines);
        if lines.len() == Self::LINES {
            lines.pop_front();
        }
        lines.push_back(line.to_owned());
    }

    /// The lines, once the stream has ended or after a short wait: a server
    /// that fails at once writes its reason just before it exits.
    fn text(&self) -> Option<String> {
        let deadline = Instant::now() + Duration::from_millis(300);
        while !self.done.load(std::sync::atomic::Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let lines = lock(&self.lines);
        (!lines.is_empty()).then(|| lines.iter().cloned().collect::<Vec<_>>().join("\n"))
    }
}

// A server that logs to stderr would block once the pipe fills if nobody read it.
fn drain_stderr(name: &str, stderr: impl Read + Send + 'static) -> Arc<StderrTail> {
    let tail = Arc::new(StderrTail {
        lines: Mutex::new(std::collections::VecDeque::new()),
        done: std::sync::atomic::AtomicBool::new(false),
    });
    let reader_tail = Arc::clone(&tail);
    let name = name.to_owned();
    let spawned = std::thread::Builder::new()
        .name(format!("lsp-{name}-stderr"))
        .spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let text = String::from_utf8_lossy(&line);
                        tracing::debug!(server = %name, "{}", text.trim_end());
                        reader_tail.push(&text);
                    }
                }
            }
            reader_tail
                .done
                .store(true, std::sync::atomic::Ordering::Release);
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not start stderr reader");
        tail.done.store(true, std::sync::atomic::Ordering::Release);
    }
    tail
}

#[cfg(test)]
mod tests;
