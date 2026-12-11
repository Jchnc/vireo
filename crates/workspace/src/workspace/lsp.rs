//! Bridges open editors and language servers.
//!
//! One server runs per language in each folder of the window, rooted at it (or at the
//! directory of the file, for a file outside the folders). Editors never see the protocol: their
//! requests arrive here as events and the answers go back through the
//! view's methods, converted to byte offsets of the right text version.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::future::Future;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::str::FromStr as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc;
use futures::future::{Either, select};
use ropey::Rope;
use vireo_editor_view::{Diagnostic, DiagnosticDetails, EditorView, Severity};
use vireo_extensions::{Provided, ProviderKind, Query};
use vireo_lsp::lsp_types::{self, DiagnosticSeverity, NumberOrString};
use vireo_lsp::safe::{self, Plan as SafePlan, Surroundings};
use vireo_lsp::toolchain::{self, Toolchain};
use vireo_lsp::typescript::Shortfall;
use vireo_lsp::{
    Folder, LanguageServer, Launcher, LocalLauncher, LspError, PositionEncoding, ServerEvent,
    ServerOptions, ServerRegistry, hover_markdown, install_hint, offset_from_lsp, path_from_uri,
};
use vireo_remote::{RemoteFs, RemoteLauncher};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, BackgroundExecutor, Context, Entity, EntityId, Task, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use super::ext_language::{GRACE, Round, position_at};
use super::project::ProjectSource;
use super::tasks::shown_path;
use super::{extension_schema, luau, powershell, typescript};
use crate::actions::RestartLanguageServers;
use crate::tasks::matcher;
use crate::tasks::merge::{self, notes};

/// What a hover asked of a language server: the answers to wait for and what it takes to ask again.
struct Asked {
    first: Pin<Box<dyn Future<Output = Result<Option<lsp_types::Hover>, LspError>> + Send>>,
    definition: Pin<Box<dyn Future<Output = Result<Vec<lsp_types::Location>, LspError>> + Send>>,
    server: Arc<LanguageServer>,
    path: PathBuf,
    rope: Rope,
    point: vireo_editor_core::Point,
}

/// How many times a hover is asked again of a server that said its answer went stale, and how
/// long it is given before each.
const STALE_RETRIES: usize = 4;
const STALE_RETRY: Duration = Duration::from_millis(150);

/// How long a hover may wait for its server before the popup shows what the source says.
const SLOW_HOVER: Duration = Duration::from_millis(400);

/// How much longer than the hover itself a definition is waited for, so that the popup opens
/// with its foot in place instead of growing it later.
const DEFINITION_WAIT: Duration = Duration::from_millis(150);

/// Text versions kept per document so late diagnostics can be placed on
/// the text they were computed for.
const KEPT_VERSIONS: usize = 32;

/// Which server a document is served by: one runs for each language in each
/// folder of the window, so that every folder has the project it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ServerKey {
    /// The folder the server is rooted at; empty for files outside the folders.
    pub(super) root: PathBuf,
    pub(super) language: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ServerStatus {
    Starting,
    Ready,
    Exited,
}

struct Server {
    handle: Arc<LanguageServer>,
    status: ServerStatus,
    /// Why the server stopped, once it has.
    failure: Option<String>,
    progress: Option<String>,
    /// Running operations by token, with their titles: later reports only
    /// send a message, and several operations can overlap.
    tasks: Vec<(String, String)>,
    /// Whether it runs on a host over SSH.
    remote: bool,
    /// When it was started, to tell one that fails at once from one that ran a while.
    started: Instant,
    /// How it was started for a folder that was not trusted, which changes when the folder is.
    standing: Standing,
    /// The folder whose trust decided that, which for a file outside the folders of the window is
    /// the folder the file is in.
    folder: PathBuf,
}

/// How a server was started with respect to the trust of its folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standing {
    /// The folder is trusted, so the server runs whatever its project asks of it.
    Trusted,
    /// The folder is not, and the server runs as it always does: it runs nothing of the project.
    Restricted,
    /// The folder is not, and the server runs in its safe mode, described by the note.
    Safer(&'static str),
}

impl Standing {
    /// Whether a server started like this must be started again now that its folder is `trusted`
    /// or not: one started for a trusted folder when it no longer is, and one limited for a
    /// folder that is trusted now. A server that runs nothing of the project is right either way.
    fn is_stale(self, trusted: bool) -> bool {
        match self {
            Self::Trusted => !trusted,
            Self::Safer(_) => trusted,
            Self::Restricted => false,
        }
    }
}

/// A server that is not started because starting it would run the project's code.
struct Held {
    /// The server's name.
    server: String,
    reason: String,
    /// The folder whose trust held it back.
    folder: PathBuf,
}

/// What limits a language server in a folder that is not trusted, for the status bar.
pub(crate) struct ServerLimit {
    /// The server's name.
    pub server: String,
    /// What is limited about it: what is off, or why it is not started.
    pub what: String,
    /// Whether it is not started at all.
    pub held: bool,
}

impl Server {
    /// What to show of the server's state: one that has answered `initialize` is ready even if
    /// it has sent nothing since, as a server with nothing to report never does.
    fn shown_status(&self) -> ServerStatus {
        shown_status(self.status, self.handle.capabilities().is_some())
    }
}

/// `status` as it is shown, given whether the server has answered `initialize`.
fn shown_status(status: ServerStatus, initialized: bool) -> ServerStatus {
    if status == ServerStatus::Starting && initialized {
        ServerStatus::Ready
    } else {
        status
    }
}

/// What looking for a language's server on a host found.
enum RemoteLookup {
    /// The host is being asked.
    Pending,
    /// The server to start, with the path of its executable on the host.
    Found(vireo_lsp::ServerConfig),
    /// None of the candidates is installed there.
    Missing,
}

/// How many times a server on a host may stop on its own and be started again in a row.
const MAX_RESTARTS: u32 = 3;
/// How long the problems that arrive in a burst, such as a server reporting
/// every file of a project, wait to be listed together.
const PROBLEMS_DELAY: Duration = Duration::from_millis(60);

/// How long a server on a host must run for its earlier failures to be forgiven.
const STABLE_FOR: Duration = Duration::from_secs(60);

/// What the server last saw of one open document.
struct Document {
    path: PathBuf,
    language: String,
    /// The server that has the document open.
    server: ServerKey,
    /// Protocol version and buffer version of each text sent, newest last.
    versions: VecDeque<(i32, u64, Rope)>,
}

impl Document {
    fn latest(&self) -> &(i32, u64, Rope) {
        self.versions
            .back()
            .expect("a document always has its opening text")
    }
}

#[derive(Default)]
pub(super) struct Lsp {
    registry: ServerRegistry,
    servers: HashMap<ServerKey, Server>,
    /// What each server on a host is, as the host said.
    remote: HashMap<ServerKey, RemoteLookup>,
    /// The servers not started because the folder is not trusted, and why.
    held: HashMap<ServerKey, Held>,
    /// Servers on a host that stopped on their own and were started again.
    restarts: HashMap<ServerKey, u32>,
    /// Whether the user was told that the connection to the host is gone.
    connection_lost_told: bool,
    documents: HashMap<EntityId, Document>,
    /// Problems reported per file, for the panel and the counts.
    problems: HashMap<PathBuf, Vec<crate::problems_panel::Problem>>,
    /// The diagnostics as the server sent them, for code action requests.
    pub(super) raw_diagnostics: HashMap<PathBuf, Vec<lsp_types::Diagnostic>>,
    /// The code actions in the list under the cursor of an editor, until one is chosen.
    pub(super) offered: Option<super::code_actions::Offered>,
    /// Pending questions about what the lightbulb says, by editor; a newer one replaces them.
    pub(super) bulb_tasks: HashMap<EntityId, Task<()>>,
    /// The errors and warnings the status bar counts, as of the last time
    /// the problems were listed.
    pub(super) counts: (usize, usize),
    /// The listing of the problems that is waiting for more to arrive; see
    /// [`Workspace::schedule_problems_refresh`].
    problems_refresh: Option<Task<()>>,
    events: Option<Task<()>>,
    sender: Option<mpsc::UnboundedSender<(ServerKey, u64, ServerEvent)>>,
    /// The completion list on show, and the questions about its items.
    pub(super) completion: super::completion::CompletionState,
    /// Counts restarts, so events from servers already replaced are
    /// dropped.
    generation: u64,
    extensions_applied: bool,
    /// The notices about a language that has no server, by the name they are turned off by,
    /// that were shown this run.
    missing_told: HashSet<&'static str>,
}

/// The status bar's summary of the language servers.
pub(crate) struct LspSummary {
    pub errors: usize,
    pub warnings: usize,
    pub activity: Option<String>,
    /// A server that stopped, by name, with why.
    pub stopped: Option<(String, String)>,
    /// Short texts extensions put in the status bar.
    pub extra: Vec<crate::status_bar::ExtraStatus>,
    /// The checked out branch of the open folder.
    pub branch: Option<crate::branch_summary::BranchSummary>,
    /// The task that ran last.
    pub task: Option<super::tasks::TaskStatus>,
    /// The host the window works on, when it is on one.
    pub remote: Option<super::RemoteBadge>,
    /// A folder of the window is restricted, see [`super::restricted`].
    pub restricted: bool,
    /// The servers that run in a safe mode, or not at all, in a folder that is restricted.
    pub limits: Vec<ServerLimit>,
}

/// What the user is told when none of the servers for a language is installed on the host: which
/// they are, how to install the best one, and how to look again.
fn not_installed_message(
    host: &str,
    candidates: &[vireo_lsp::ServerConfig],
    look_again: &str,
) -> String {
    let names: Vec<&str> = candidates
        .iter()
        .map(|server| server.name.as_str())
        .collect();
    let missing = match names.as_slice() {
        [] => "There is no language server".to_owned(),
        [only] => format!("{only} is not installed"),
        [first @ .., last] => format!("None of {} or {last} is installed", first.join(", ")),
    };
    let install = candidates
        .iter()
        .find_map(|server| install_hint(&server.name).map(|hint| (&server.name, hint)))
        .map_or_else(String::new, |(name, hint)| {
            format!(" Install {name} there with `{hint}`, then")
        });
    if install.is_empty() {
        format!("{missing} on {host}. Install one there, then run {look_again}.")
    } else {
        format!("{missing} on {host}.{install} run {look_again}.")
    }
}

fn severity(severity: Option<DiagnosticSeverity>) -> Severity {
    match severity {
        Some(DiagnosticSeverity::WARNING) => Severity::Warning,
        Some(DiagnosticSeverity::INFORMATION) => Severity::Information,
        Some(DiagnosticSeverity::HINT) => Severity::Hint,
        _ => Severity::Error,
    }
}

pub(super) fn lsp_range_to_offsets(
    rope: &Rope,
    range: lsp_types::Range,
    encoding: PositionEncoding,
) -> Range<usize> {
    let start = offset_from_lsp(rope, range.start, encoding);
    let end = offset_from_lsp(rope, range.end, encoding).max(start);
    start..end
}

impl Workspace {
    fn lsp_events(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> mpsc::UnboundedSender<(ServerKey, u64, ServerEvent)> {
        if let Some(sender) = &self.lsp.sender {
            return sender.clone();
        }
        let (sender, mut receiver) = mpsc::unbounded::<(ServerKey, u64, ServerEvent)>();
        self.lsp.events = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some((key, generation, event)) = receiver.next().await {
                if this
                    .update_in(cx, |this, window, cx| {
                        if generation == this.lsp.generation {
                            this.server_event(&key, event, window, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
        self.lsp.sender = Some(sender.clone());
        sender
    }

    /// The running server for `language` in the folder that holds `path`,
    /// started on first use.
    ///
    /// For a file of a remote folder the server runs on the host, once the lookup of what is
    /// installed there has answered; until then there is none.
    pub(super) fn server_for(
        &mut self,
        language: &str,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(ServerKey, Arc<LanguageServer>)> {
        let folder = self.root_for(path).map(Path::to_path_buf);
        let key = ServerKey {
            root: folder.clone().unwrap_or_default(),
            language: language.to_owned(),
        };
        if let Some(server) = self.lsp.servers.get(&key) {
            return (server.status != ServerStatus::Exited)
                .then(|| (key, Arc::clone(&server.handle)));
        }
        if self.lsp.held.contains_key(&key) {
            return None;
        }
        self.apply_extension_servers(cx);
        let root = folder.or_else(|| path.parent().map(Path::to_path_buf))?;
        if let Some(host) = self.remote_mapping(path) {
            // A connection for files only runs nothing on the host, language servers included.
            if !host.session().allows_exec() {
                return None;
            }
            return self.remote_server_for(key, &root, &host, window, cx);
        }
        let editor_services = Some(
            self.window_settings
                .editor
                .powershell_editor_services
                .trim(),
        )
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
        let folder = Folder {
            root: &root,
            trusted: crate::trust::standing(cx, &root).is_trusted(),
            editor_services: editor_services.as_deref(),
        };
        let mut config = match self.lsp.registry.find_in(language, &folder) {
            Ok(config) => config,
            Err(shortfall) => {
                self.tell_no_server(language, shortfall, window, cx);
                return None;
            }
        };
        if language == luau::LANGUAGE
            && let Some(types) = luau::vireo_types(path)
        {
            config.args.push(luau::definitions_argument(&types));
        }
        self.start_server(key, &config, &root, &LocalLauncher, window, cx)
    }

    /// Tells the user, once a run, that there is no server for `language` when it is one that
    /// has a notice for it.
    fn tell_no_server(
        &mut self,
        language: &str,
        shortfall: Shortfall,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A file that opens with the window is opened before the window can show a notification.
        if language == luau::LANGUAGE {
            self.tell_once(luau::MISSING_SERVER_HINT, luau::missing_server, window, cx);
        } else if language == powershell::LANGUAGE {
            self.tell_once(
                powershell::MISSING_SERVER_HINT,
                powershell::missing_server,
                window,
                cx,
            );
        } else if typescript::serves(language) {
            self.tell_once(
                typescript::MISSING_SERVER_HINT,
                move || typescript::missing_server(shortfall),
                window,
                cx,
            );
        }
    }

    /// Shows the notice `make` makes, unless it was shown this run or turned off for good under
    /// `name`.
    fn tell_once(
        &mut self,
        name: &'static str,
        make: impl FnOnce() -> Toast + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.hint_dismissed(name) || !self.lsp.missing_told.insert(name) {
            return;
        }
        cx.defer_in(window, move |_, window, cx| {
            window.push_notification(make(), cx);
        });
    }

    /// Starts the server `config` describes with `launcher`, as the one of `key`, for the folder
    /// `root`.
    fn start_server(
        &mut self,
        key: ServerKey,
        config: &vireo_lsp::ServerConfig,
        root: &Path,
        launcher: &dyn Launcher,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(ServerKey, Arc<LanguageServer>)> {
        // A folder that is not trusted gets the safest start the server has, or none.
        let plan =
            (!crate::trust::standing(cx, root).is_trusted()).then(|| restricted_plan(config, root));
        let (standing, safe) = match plan {
            None => (Standing::Trusted, None),
            Some(SafePlan::Unchanged) => (Standing::Restricted, None),
            Some(SafePlan::Safer(safe)) => (Standing::Safer(safe.note), Some(safe)),
            Some(SafePlan::Held(reason)) => {
                tracing::info!(server = %config.name, %reason, "language server held back");
                let held = Held {
                    server: config.name.clone(),
                    reason,
                    folder: root.to_path_buf(),
                };
                self.lsp.held.insert(key, held);
                cx.notify();
                return None;
            }
        };
        let safe_init = safe
            .as_ref()
            .and_then(|safe| safe.initialization_options.clone());
        let safe_settings = safe.as_ref().and_then(|safe| safe.settings.clone());
        let safe_env = safe.map(|safe| safe.env).unwrap_or_default();
        let sender = self.lsp_events(window, cx);
        let name = key.clone();
        let generation = self.lsp.generation;
        let started = LanguageServer::start_with_options(
            launcher,
            config,
            root,
            ServerOptions {
                initialization_options: safe::merged(
                    java_debug_options(&key.language, root),
                    safe_init.as_ref(),
                ),
                settings: safe::merged(
                    safe::merged(
                        (config.name == vireo_lsp::powershell::NAME)
                            .then(vireo_lsp::powershell::settings),
                        extension_schema::server_settings(
                            &key.language,
                            root,
                            &crate::extensions::debuggers(cx),
                        )
                        .as_ref(),
                    ),
                    safe_settings.as_ref(),
                ),
                env: safe_env,
                pull_diagnostics: config.name == vireo_lsp::typescript::NATIVE,
            },
            move |event| {
                let _ = sender.unbounded_send((name.clone(), generation, event));
            },
        );
        match started {
            Ok(server) => {
                tracing::info!(server = server.name(), root = %root.display(), "language server started");
                let server = Arc::new(server);
                self.lsp.servers.insert(
                    key.clone(),
                    Server {
                        handle: Arc::clone(&server),
                        status: ServerStatus::Starting,
                        failure: None,
                        progress: None,
                        tasks: Vec::new(),
                        remote: vireo_remote::is_remote_path(root),
                        started: Instant::now(),
                        standing,
                        folder: root.to_path_buf(),
                    },
                );
                cx.notify();
                Some((key, server))
            }
            Err(err) => {
                tracing::warn!(language = %key.language, "language server failed to start: {err}");
                None
            }
        }
    }

    /// The server for `language` on the host of `host`, started when it is known which one is
    /// installed there. The first call asks the host, which takes a moment, so it starts nothing:
    /// the documents are opened when the answer is in.
    fn remote_server_for(
        &mut self,
        key: ServerKey,
        root: &Path,
        host: &RemoteFs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(ServerKey, Arc<LanguageServer>)> {
        // A server that is started by a script of its own installation has none to look for.
        if self
            .lsp
            .registry
            .remote_candidates(&key.language)
            .is_empty()
        {
            return None;
        }
        match self.lsp.remote.get(&key) {
            Some(RemoteLookup::Found(config)) => {
                let config = config.clone();
                let launcher = RemoteLauncher::new(host.session().clone());
                self.start_server(key, &config, root, &launcher, window, cx)
            }
            Some(RemoteLookup::Pending | RemoteLookup::Missing) => None,
            None => {
                self.lsp.remote.insert(key.clone(), RemoteLookup::Pending);
                self.look_for_remote_server(key, host, window, cx);
                None
            }
        }
    }

    /// Asks the host which of the servers that handle the language of `key` is installed.
    fn look_for_remote_server(
        &mut self,
        key: ServerKey,
        host: &RemoteFs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let candidates: Vec<String> = self
            .lsp
            .registry
            .remote_candidates(&key.language)
            .iter()
            .map(|server| server.command.to_string_lossy().into_owned())
            .collect();
        let names: Vec<&str> = candidates.iter().map(String::as_str).collect();
        let lookup = host.session().find_programs(&names);
        let generation = self.lsp.generation;
        cx.spawn_in(window, async move |this, cx| {
            let found = lookup.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if generation == this.lsp.generation {
                    this.remote_server_found(&key, found, window, cx);
                }
            });
        })
        .detach();
    }

    /// The host said which servers it has for the language of `key`: they are started for the
    /// documents that waited, or the user is told how to install one.
    fn remote_server_found(
        &mut self,
        key: &ServerKey,
        found: Result<HashMap<String, String>, vireo_remote::RemoteError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (language, host) = (key.language.as_str(), self.remote_host_label(&key.root));
        let found = match found {
            Ok(found) => found,
            Err(err) => {
                // The host did not answer: asking again is what restarting the servers does.
                self.lsp.remote.remove(key);
                window.push_notification(
                    Toast::warning(err.to_string()).title(format!(
                        "Could not look for a {language} language server on {host}"
                    )),
                    cx,
                );
                return;
            }
        };
        let config = self.lsp.registry.find_with(language, |command| {
            found
                .get(command.to_string_lossy().as_ref())
                .map(PathBuf::from)
        });
        let Some(config) = config else {
            self.lsp.remote.insert(key.clone(), RemoteLookup::Missing);
            let message = not_installed_message(
                &host,
                &self.lsp.registry.remote_candidates(language),
                "Restart Language Servers",
            );
            window.push_notification(
                Toast::warning(message).title(format!("No {language} language server on {host}")),
                cx,
            );
            return;
        };
        self.lsp
            .remote
            .insert(key.clone(), RemoteLookup::Found(config));
        self.open_waiting_documents(key, window, cx);
    }

    /// Opens, for the server of `key`, the documents of that language in its folder that have
    /// none yet.
    fn open_waiting_documents(
        &mut self,
        key: &ServerKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let waiting: Vec<_> = self
            .hosts()
            .filter(|editor| {
                let view = editor.read(cx);
                view.language()
                    .is_some_and(|name| name.name() == key.language)
                    && view.path().is_some_and(|path| {
                        self.root_for(path).unwrap_or(Path::new("")) == key.root
                    })
                    && !self.lsp.documents.contains_key(&self.doc_id(editor))
            })
            .cloned()
            .collect();
        for editor in &waiting {
            self.lsp_open(editor, window, cx);
        }
    }

    /// The name of the host of the folder `root`, for what is said to the user.
    fn remote_host_label(&self, root: &Path) -> String {
        match self.project_at(root).map(|project| &project.source) {
            Some(ProjectSource::Remote { label, .. }) => label.clone(),
            _ => "the host".to_owned(),
        }
    }

    /// Stops every language server and starts the ones the open documents
    /// need again, as after a folder change or when one stopped.
    pub(super) fn lsp_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lsp.servers.is_empty() && self.lsp.remote.is_empty() && self.lsp.held.is_empty() {
            return;
        }
        // What was found on the host is looked for again, as after installing a server there.
        self.lsp.remote.clear();
        self.lsp.held.clear();
        self.lsp.restarts.clear();
        self.lsp.connection_lost_told = false;
        self.lsp.generation += 1;
        let servers: Vec<Server> = self.lsp.servers.drain().map(|(_, server)| server).collect();
        // Shutting down waits for each server, so it runs off the UI thread;
        // a server still held by a request is killed when that ends.
        cx.background_executor()
            .spawn(async move {
                for server in servers {
                    if let Ok(server) = Arc::try_unwrap(server.handle) {
                        server.shutdown();
                    }
                }
            })
            .detach();
        self.lsp.documents.clear();
        self.outlines.clear();
        self.lsp.problems.clear();
        self.lsp.raw_diagnostics.clear();
        self.schedule_problems_refresh(cx);
        let editors: Vec<_> = self.hosts().cloned().collect();
        for editor in &editors {
            editor.update(cx, |view, cx| {
                let version = view.editor().buffer().version();
                view.set_diagnostics(version, Vec::new(), cx);
                view.set_inlay_hints(version, Vec::new(), cx);
                view.clear_fold_ranges(cx);
            });
            self.lsp_open(editor, window, cx);
            self.schedule_outline(editor, window, cx);
        }
        cx.notify();
    }

    /// The connection to the host of the folders `roots` is back: the servers that ended with
    /// it start again, and the ones that were not known to be installed there are looked for again.
    /// Servers on other hosts and on this machine keep running.
    pub(super) fn lsp_host_back(
        &mut self,
        roots: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp.connection_lost_told = false;
        self.lsp.remote.retain(|key, lookup| {
            !roots.contains(&key.root) || matches!(lookup, RemoteLookup::Found(_))
        });
        self.lsp
            .restarts
            .retain(|key, _| !roots.contains(&key.root));
        let mut keys: Vec<ServerKey> = self
            .lsp
            .servers
            .iter()
            .filter(|(key, server)| {
                roots.contains(&key.root) && server.status == ServerStatus::Exited
            })
            .map(|(key, _)| key.clone())
            .collect();
        keys.extend(
            self.lsp
                .documents
                .values()
                .map(|document| &document.server)
                .filter(|key| roots.contains(&key.root) && !self.lsp.servers.contains_key(*key))
                .cloned(),
        );
        keys.sort_by(|a, b| (&a.root, &a.language).cmp(&(&b.root, &b.language)));
        keys.dedup();
        for key in &keys {
            self.restart_server(key, window, cx);
        }
    }

    pub(super) fn restart_language_servers(
        &mut self,
        _: &RestartLanguageServers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_restart(window, cx);
    }

    /// The debuggers of extensions changed, and the JSON servers know launch files by what they
    /// were told when they started: they are told again, with the settings that match the
    /// debuggers now. Their documents stay open and no other server is touched.
    pub(crate) fn json_servers_stale(&mut self, cx: &mut Context<Self>) {
        let debuggers = crate::extensions::debuggers(cx);
        for (key, server) in &self.lsp.servers {
            if !matches!(key.language.as_str(), "JSON" | "JSONC") {
                continue;
            }
            if let Some(settings) =
                extension_schema::server_settings(&key.language, &key.root, &debuggers)
            {
                server.handle.update_settings(&settings);
            }
        }
    }

    /// Puts the servers contributed by extensions to use after they were
    /// loaded, or loaded again: the documents already open are offered to
    /// them, as the extensions were not there when those were opened.
    pub(crate) fn extension_servers_loaded(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.lsp.extensions_applied = false;
        let contributes = cx
            .try_global::<crate::extensions::Extensions>()
            .is_some_and(|extensions| !extensions.servers.is_empty());
        if !contributes {
            return;
        }
        self.apply_extension_servers(cx);
        if self.lsp.servers.is_empty() && self.lsp.remote.is_empty() {
            // Nothing runs that would need replacing; files whose language
            // had no server are the ones that wait for one.
            let editors: Vec<_> = self.hosts().cloned().collect();
            for editor in &editors {
                self.lsp_open(editor, window, cx);
            }
        } else {
            self.lsp_restart(window, cx);
        }
    }

    /// Puts servers contributed by extensions ahead of the built-in
    /// candidates for their language, once.
    fn apply_extension_servers(&mut self, cx: &mut Context<Self>) {
        if self.lsp.extensions_applied {
            return;
        }
        let Some(extensions) = cx.try_global::<crate::extensions::Extensions>() else {
            return;
        };
        self.lsp.extensions_applied = true;
        for contribution in &extensions.servers {
            let existing = self
                .lsp
                .registry
                .entries()
                .iter()
                .find(|entry| entry.language.eq_ignore_ascii_case(&contribution.language))
                .cloned();
            self.lsp
                .registry
                .set(with_contribution(existing, contribution));
        }
    }

    /// Tells the language server about an editor's document, if its
    /// language has one installed.
    pub(super) fn lsp_open(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = editor.read(cx);
        let (Some(path), Some(language)) = (
            view.path().map(Path::to_path_buf),
            view.language().map(|language| language.name().to_owned()),
        ) else {
            return;
        };
        let (rope, version) = {
            let buffer = view.editor().buffer();
            (buffer.rope().clone(), buffer.version())
        };
        let Some((key, server)) = self.server_for(&language, &path, window, cx) else {
            return;
        };
        let language_id = self
            .lsp
            .registry
            .language_id(&language)
            .unwrap_or_default()
            .to_owned();
        if let Err(err) = server.did_open(&path, &language_id, 1, &rope) {
            tracing::debug!("didOpen failed: {err}");
            return;
        }
        self.lsp.documents.insert(
            self.doc_id(editor),
            Document {
                path,
                language,
                server: key,
                versions: VecDeque::from([(1, version, rope)]),
            },
        );
        self.schedule_inlay_hints(editor, Duration::ZERO, window, cx);
        self.schedule_fold_ranges(editor, Duration::ZERO, window, cx);
    }

    /// The server that has the document of `editor` open.
    /// Tells `server` of the Java file `path` unless a window of this one has opened it already,
    /// so that the server knows the project it is in even when the file is not on show.
    pub(super) fn open_java_source(&self, server: &LanguageServer, path: &Path) {
        if self
            .lsp
            .documents
            .values()
            .any(|document| document.path == path)
        {
            return;
        }
        if let Ok(text) = std::fs::read_to_string(path) {
            let _ = server.did_open(path, "java", 1, &text.as_str().into());
        }
    }

    pub(super) fn document_server_key(&self, editor: &Entity<EditorView>) -> Option<&ServerKey> {
        Some(&self.lsp.documents.get(&self.doc_id(editor))?.server)
    }

    /// The language of the document of `editor`, when a server has it open.
    pub(super) fn document_language(&self, editor: &Entity<EditorView>) -> Option<&str> {
        let document = self.lsp.documents.get(&self.doc_id(editor))?;
        Some(&document.language)
    }

    /// Whether a language server that has not exited has the document of `editor` open.
    pub(super) fn has_language_server(&self, editor: &Entity<EditorView>) -> bool {
        self.lsp
            .documents
            .get(&self.doc_id(editor))
            .and_then(|document| self.lsp.servers.get(&document.server))
            .is_some_and(|server| server.status != ServerStatus::Exited)
    }

    pub(super) fn lsp_close(&mut self, editor: &Entity<EditorView>) {
        self.inlay_tasks.remove(&self.doc_id(editor));
        self.lsp.bulb_tasks.remove(&self.doc_id(editor));
        self.fold_tasks.remove(&self.doc_id(editor));
        self.ext_inline.forget(self.doc_id(editor));
        let Some(document) = self.lsp.documents.remove(&self.doc_id(editor)) else {
            return;
        };
        if let Some(server) = self.lsp.servers.get(&document.server) {
            let _ = server.handle.did_close(&document.path);
        }
    }

    /// Sends the edits made since the last sync.
    pub(super) fn lsp_changed(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let Some(document) = self.lsp.documents.get_mut(&self.doc_id(editor)) else {
            return;
        };
        let Some(server) = self.lsp.servers.get(&document.server) else {
            return;
        };
        let buffer = editor.read(cx).editor().buffer();
        let (lsp_version, synced, before) = document.latest().clone();
        if synced == buffer.version() {
            return;
        }
        let changes = buffer.changes_since(synced).unwrap_or_default();
        let after = buffer.rope().clone();
        let version = lsp_version + 1;
        if let Err(err) =
            server
                .handle
                .did_change(&document.path, version, Some(&before), &changes, &after)
        {
            tracing::debug!("didChange failed: {err}");
        }
        if document.versions.len() == KEPT_VERSIONS {
            document.versions.pop_front();
        }
        document
            .versions
            .push_back((version, buffer.version(), after));
    }

    /// After a save: reports it, or opens the document anew when Save As
    /// gave it a path or a different language.
    pub(super) fn lsp_saved(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = editor.read(cx);
        let path = view.path().map(Path::to_path_buf);
        let language = view.language().map(|language| language.name().to_owned());
        let same = self
            .lsp
            .documents
            .get(&self.doc_id(editor))
            .is_some_and(|document| {
                Some(&document.path) == path.as_ref()
                    && Some(&document.language) == language.as_ref()
                    // Saved as a file of another folder, which has servers of its own.
                    && path.as_deref().is_none_or(|path| {
                        self.root_for(path).unwrap_or(Path::new("")) == document.server.root
                    })
            });
        if same {
            if let Some(document) = self.lsp.documents.get(&self.doc_id(editor))
                && let Some(server) = self.lsp.servers.get(&document.server)
            {
                let _ = server.handle.did_save(&document.path, None);
            }
        } else {
            self.lsp_close(editor);
            self.lsp_open(editor, window, cx);
            self.schedule_outline(editor, window, cx);
        }
    }

    pub(super) fn document_server(
        &self,
        editor: &Entity<EditorView>,
    ) -> Option<(PathBuf, Arc<LanguageServer>)> {
        let document = self.lsp.documents.get(&self.doc_id(editor))?;
        let server = self.lsp.servers.get(&document.server)?;
        (server.status != ServerStatus::Exited)
            .then(|| (document.path.clone(), Arc::clone(&server.handle)))
    }

    /// The language servers that are running, by name.
    pub(super) fn running_servers(&self) -> Vec<Arc<LanguageServer>> {
        let mut servers: Vec<_> = self
            .lsp
            .servers
            .values()
            .filter(|server| server.status != ServerStatus::Exited)
            .map(|server| Arc::clone(&server.handle))
            .collect();
        servers.sort_by(|a, b| a.name().cmp(b.name()));
        servers
    }

    /// Fills the hover popup at `offset` with what the language server and the hover providers of
    /// extensions say, the server's first. The popup is not held back for a provider once the
    /// server has answered.
    pub(super) fn lsp_hover(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_changed(editor, cx);
        let at = {
            let buffer = editor.read(cx).editor().buffer();
            position_at(buffer.rope(), offset)
        };
        let round = Round::ask(ProviderKind::Hover, editor, (Query::Position(at), None), cx);
        let server = self.document_server(editor);
        if server.is_none() && round.is_none() {
            editor.update(cx, |view, cx| view.hover_unanswered(offset, cx));
            return;
        }
        // Where the symbol is defined is asked together with what it is, so the popup can offer
        // the way there the moment it opens.
        let current = editor.read(cx).path().map(Path::to_path_buf);
        let root = current
            .as_deref()
            .and_then(|path| self.root_for(path))
            .map(Path::to_path_buf);
        let asked = server.map(|(path, server)| {
            let buffer = editor.read(cx).editor().buffer();
            let point = buffer.offset_to_point(offset);
            let rope = buffer.rope().clone();
            Asked {
                first: Box::pin(server.hover(&path, &rope, point)),
                definition: Box::pin(server.definition(&path, &rope, point)),
                server,
                path,
                rope,
                point,
            }
        });
        let editor = editor.clone();
        cx.spawn_in(window, async move |_, cx| {
            let grace = asked.is_some().then_some(GRACE);
            let executor = cx.background_executor().clone();
            let answered = match asked {
                Some(asked) => Some(
                    asked
                        .answer(&executor, || {
                            editor.update(cx, |view, cx| view.hover_unanswered(offset, cx));
                        })
                        .await,
                ),
                None => None,
            };
            let collected = Round::gather(round, grace, cx.background_executor()).await;
            editor.update(cx, |view, cx| {
                let (from_server, offer) = match answered {
                    Some(answered) => {
                        let offer = answered.place.and_then(|location| {
                            let rope = view.editor().buffer().rope().clone();
                            let own = (current.as_deref()
                                == path_from_uri(&location.uri).as_deref())
                            .then(|| {
                                lsp_range_to_offsets(&rope, location.range, answered.encoding)
                            });
                            definition_offer(&location, own, offset, root.as_deref())
                        });
                        (answered.text, offer)
                    }
                    None => (None, None),
                };
                if let Some((label, target)) = offer {
                    view.show_hover_definition(offset, label, target);
                }
                let provided = collected.into_answers(cx);
                let parts = from_server
                    .into_iter()
                    .chain(
                        provided
                            .into_iter()
                            .filter_map(|answer| match answer.provided {
                                Provided::Hover(text) => Some(text),
                                _ => None,
                            }),
                    );
                let text = parts
                    .filter(|text| !text.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n---\n\n");
                if text.is_empty() {
                    view.hover_unanswered(offset, cx);
                } else {
                    view.show_hover(offset, &text, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn lsp_definition(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_changed(editor, cx);
        let (rope, point) = {
            let buffer = editor.read(cx).editor().buffer();
            (buffer.rope().clone(), buffer.offset_to_point(offset))
        };
        let at = position_at(&rope, offset);
        let round = Round::ask(
            ProviderKind::Definition,
            editor,
            (Query::Position(at), None),
            cx,
        );
        let server = self.document_server(editor);
        if server.is_none() && round.is_none() {
            go_to_local_definition(editor, offset, window, cx);
            return;
        }
        let current = editor.read(cx).path().map(Path::to_path_buf);
        let (request, encoding) = match server {
            Some((path, server)) => (
                Some(server.definition(&path, &rope, point)),
                server.position_encoding(),
            ),
            None => (None, PositionEncoding::Utf16),
        };
        let grace = request.is_some().then_some(GRACE);
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            // What the server says goes first; the places providers point at are for when it
            // has none.
            let from_server = match request {
                Some(request) => request
                    .await
                    .ok()
                    .and_then(|locations| locations.into_iter().next())
                    .and_then(|location| {
                        path_from_uri(&location.uri).map(|target| (target, location.range))
                    }),
                None => None,
            };
            let round = round.filter(|_| from_server.is_none());
            let collected = Round::gather(round, grace, cx.background_executor()).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let provided = collected.into_answers(cx);
                if let Some((target, range)) = from_server {
                    this.open_lsp_location(&target, range, encoding, window, cx);
                    return;
                }
                let places = this.provided_places(provided, current.as_deref(), &rope, cx);
                match places.len() {
                    0 => go_to_local_definition(&editor, offset, window, cx),
                    1 => {
                        let (target, range) = &places[0];
                        this.open_lsp_location(target, *range, PositionEncoding::Utf16, window, cx);
                    }
                    _ => {
                        let found = places
                            .into_iter()
                            .map(|(path, range)| (path, range, PositionEncoding::Utf16))
                            .collect();
                        this.show_places(found, "definitions", window, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Opens `path` and selects an LSP range in it.
    pub(super) fn open_lsp_location(
        &mut self,
        path: &Path,
        range: lsp_types::Range,
        encoding: PositionEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_path(path.to_path_buf(), window, cx);
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        if editor.read(cx).path() != Some(path) {
            return;
        }
        editor.update(cx, |view, cx| {
            let range = lsp_range_to_offsets(view.editor().buffer().rope(), range, encoding);
            // Land on the start of the symbol rather than selecting it.
            view.select_range(range.start..range.start, window, cx);
        });
    }

    /// Follows a link clicked in a hover popup: web pages open in the
    /// browser, `file://` URIs and paths relative to the document in a tab,
    /// at the line a `#L12` fragment names.
    pub(super) fn open_editor_link(
        &mut self,
        editor: &Entity<EditorView>,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ["http://", "https://", "mailto:"]
            .iter()
            .any(|scheme| target.starts_with(scheme))
        {
            vireo_ui::link::open(target, cx);
            return;
        }
        if let Some(offset) = target
            .strip_prefix(vireo_editor_view::SYMBOL_LINK)
            .and_then(|digits| digits.parse::<usize>().ok())
        {
            editor.update(cx, |view, cx| view.follow_symbol(offset, window, cx));
            return;
        }
        let (location, fragment) = target.split_once('#').unwrap_or((target, ""));
        // Servers write the line and column of a link as `L12%2C5`.
        let fragment = crate::markdown_preview::percent_decode(fragment);
        // A server on a host names files by their paths there, which it writes in its markdown too.
        let host = editor
            .read(cx)
            .path()
            .and_then(|path| self.remote_mapping(path));
        let path = if let Some(rest) = location.strip_prefix("file://") {
            match host {
                Some(host) if rest.starts_with('/') => {
                    Some(host.to_local(&crate::markdown_preview::percent_decode(rest)))
                }
                _ => lsp_types::Uri::from_str(&format!("file://{rest}"))
                    .ok()
                    .and_then(|uri| path_from_uri(&uri)),
            }
        } else if location.contains("://") {
            None
        } else {
            let base = editor
                .read(cx)
                .path()
                .and_then(Path::parent)
                .map(Path::to_path_buf);
            base.map(|base| base.join(crate::markdown_preview::percent_decode(location)))
        };
        // A share of another machine is opened only from a folder the window shows: on Windows even
        // looking at one connects to its host and offers it the user's credentials, and a link in
        // a hover is text that the project, or a dependency of it, wrote.
        let path = path.filter(|path| !is_foreign_share(path) || self.root_for(path).is_some());
        // A file on a host is opened to find out whether there is one.
        let Some(path) = path.filter(|path| Self::is_remote_file(path) || path.is_file()) else {
            return;
        };
        self.open_path(path.clone(), window, cx);
        let line = fragment
            .strip_prefix('L')
            .and_then(|digits| digits.split(['-', ',', 'C']).next())
            .and_then(|digits| digits.parse::<usize>().ok())
            .map(|line| line.saturating_sub(1));
        let (Some(line), Some(editor)) = (line, self.active_editor().cloned()) else {
            return;
        };
        if editor.read(cx).path() != Some(path.as_path()) {
            return;
        }
        editor.update(cx, |view, cx| {
            let buffer = view.editor().buffer();
            let rope = buffer.rope();
            let start = rope.line_to_byte(line.min(rope.len_lines().saturating_sub(1)));
            drop(buffer);
            view.select_range(start..start, window, cx);
        });
    }

    /// Marks a server stopped, saying why when it failed.
    fn server_exited(
        &mut self,
        key: &ServerKey,
        status: Option<i32>,
        stderr: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::warn!(language = %key.language, ?status, "language server exited");
        let failure = match (stderr, status) {
            (Some(stderr), _) if !stderr.trim().is_empty() => exit_message(stderr),
            (_, Some(code)) => format!("It exited with code {code}."),
            _ => "It exited.".to_owned(),
        };
        let remote = self
            .lsp
            .servers
            .get(key)
            .filter(|server| server.remote)
            .map(|server| server.started.elapsed());
        // One on a host that stopped is started again, or the user is told why it is not.
        let handled = status != Some(0)
            && remote.is_some_and(|ran| self.remote_server_stopped(key, status, ran, window, cx));
        // A server that fails says why on its error output.
        if status != Some(0)
            && !handled
            && let Some(server) = self.lsp.servers.get(key)
        {
            let title = format!("{} stopped", server.handle.name());
            window.push_notification(Toast::warning(failure.clone()).title(title), cx);
        }
        if let Some(server) = self.lsp.servers.get_mut(key) {
            server.status = ServerStatus::Exited;
            server.failure = Some(failure);
            server.progress = None;
            server.tasks.clear();
        }
        self.clear_inlay_hints_of(key, cx);
        self.clear_fold_ranges_of(key, cx);
        cx.notify();
    }

    /// What to do about the server of `key` on a host that stopped after running `ran`: start
    /// it again unless it keeps failing, and say so when the connection or the server is gone
    /// for good. Whether the user need not be told that it stopped.
    fn remote_server_stopped(
        &mut self,
        key: &ServerKey,
        status: Option<i32>,
        ran: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (language, host) = (key.language.as_str(), self.remote_host_label(&key.root));
        let connected = self
            .remote_mapping(&key.root)
            .is_some_and(|host| host.session().is_connected());
        if !connected {
            // Nothing can be started over a connection that is gone, and one message is
            // enough for all the servers that went with it.
            if !std::mem::replace(&mut self.lsp.connection_lost_told, true) {
                window.push_notification(
                    Toast::warning(
                        "The language servers on it stopped. Connect to the host again to bring them back.",
                    )
                    .title(format!("The connection to {host} was lost")),
                    cx,
                );
            }
            return true;
        }
        if status == Some(127) {
            // The shell found no such program: it was removed since it was looked for.
            self.lsp.remote.insert(key.clone(), RemoteLookup::Missing);
            let message = not_installed_message(
                &host,
                &self.lsp.registry.remote_candidates(language),
                "Restart Language Servers",
            );
            window.push_notification(
                Toast::warning(message).title(format!("No {language} language server on {host}")),
                cx,
            );
            return true;
        }
        let attempts = self.lsp.restarts.entry(key.clone()).or_default();
        if ran >= STABLE_FOR {
            *attempts = 0;
        }
        if *attempts >= MAX_RESTARTS {
            return false;
        }
        *attempts += 1;
        let delay = Duration::from_secs(1 << (*attempts - 1));
        tracing::info!(
            language,
            ?delay,
            "starting the language server on the host again"
        );
        let (key, generation) = (key.clone(), self.lsp.generation);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if generation == this.lsp.generation {
                    this.restart_server(&key, window, cx);
                }
            });
        })
        .detach();
        true
    }

    /// Stops the server of `key`, if one is there, and starts one for the documents it served
    /// again.
    fn restart_server(&mut self, key: &ServerKey, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(server) = self.lsp.servers.remove(key) {
            cx.background_executor()
                .spawn(async move {
                    if let Ok(server) = Arc::try_unwrap(server.handle) {
                        server.shutdown();
                    }
                })
                .detach();
        }
        self.lsp
            .documents
            .retain(|_, document| document.server != *key);
        self.open_waiting_documents(key, window, cx);
        cx.notify();
    }

    /// Makes the edits a server asked for while running one of its
    /// commands.
    fn server_edit(
        &mut self,
        key: &ServerKey,
        label: Option<String>,
        edit: lsp_types::WorkspaceEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(encoding) = self
            .lsp
            .servers
            .get(key)
            .map(|server| server.handle.position_encoding())
        else {
            return;
        };
        if let Err(err) =
            self.apply_workspace_edit(vireo_lsp::file_edits(edit), encoding, window, cx)
        {
            let title = label.map_or_else(
                || "The language server's edit failed".to_owned(),
                |label| format!("{label} failed"),
            );
            window.push_notification(Toast::error(err).title(title), cx);
        }
    }

    /// Whether the server for `language` is in `status`.
    fn has_status(&self, key: &ServerKey, status: ServerStatus) -> bool {
        self.lsp
            .servers
            .get(key)
            .is_some_and(|server| server.status == status)
    }

    /// Records the diagnostics of a file and puts them on the editors that
    /// have it open.
    fn server_diagnostics(
        &mut self,
        key: &ServerKey,
        uri: &lsp_types::Uri,
        version: Option<i32>,
        diagnostics: &[lsp_types::Diagnostic],
        cx: &mut Context<Self>,
    ) {
        let Some(path) = path_from_uri(uri) else {
            return;
        };
        let encoding = self
            .lsp
            .servers
            .get(key)
            .map_or(PositionEncoding::Utf16, |server| {
                server.handle.position_encoding()
            });
        let root = self.root_for(&path);
        // What a server says of the toolchain's sources echoes a problem of the project, which
        // lists it; the editors that have them open still underline it.
        let listed = !matcher::is_dependency(&path.to_string_lossy());
        let problems = notes::group(diagnostics, uri)
            .iter()
            .filter(|_| listed)
            .map(|grouped| {
                let d = grouped.head;
                crate::problems_panel::Problem {
                    level: match severity(d.severity) {
                        Severity::Error => crate::problems_panel::Level::Error,
                        Severity::Warning => crate::problems_panel::Level::Warning,
                        Severity::Information | Severity::Hint => {
                            crate::problems_panel::Level::Info
                        }
                    },
                    message: d.message.clone(),
                    source: d.source.clone(),
                    code: d.code.as_ref().map(code_text),
                    code_url: d
                        .code_description
                        .as_ref()
                        .map(|description| description.href.as_str().to_owned()),
                    range: d.range,
                    encoding,
                    related: grouped
                        .places(&path)
                        .into_iter()
                        .map(|place| {
                            let shown = shown_place(&place, root);
                            crate::problems_panel::Related {
                                message: place.message,
                                path: place.path,
                                position: place.position,
                                place: shown,
                            }
                        })
                        .collect(),
                }
            })
            .collect();
        self.lsp.problems.insert(path.clone(), problems);
        self.lsp
            .raw_diagnostics
            .insert(path.clone(), diagnostics.to_vec());
        self.schedule_problems_refresh(cx);
        self.apply_diagnostics(key, (uri, &path), version, diagnostics, cx);
        // What a task reported that the server now shows too is left to it.
        let editors: Vec<_> = self
            .hosts()
            .filter(|editor| editor.read(cx).path() == Some(path.as_path()))
            .cloned()
            .collect();
        for editor in &editors {
            self.apply_task_diagnostics(editor, cx);
            // New problems bring new fixes.
            self.schedule_lightbulb(editor, cx);
        }
    }

    fn server_event(
        &mut self,
        key: &ServerKey,
        event: ServerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let starting = self.has_status(key, ServerStatus::Starting);
        let finishing = matches!(&event, ServerEvent::Progress { done: true, .. });
        match event {
            ServerEvent::Diagnostics {
                uri,
                version,
                diagnostics,
            } => self.server_diagnostics(key, &uri, version, &diagnostics, cx),
            ServerEvent::Progress {
                token,
                title,
                message,
                percentage,
                done,
            } => {
                if let Some(server) = self.lsp.servers.get_mut(key) {
                    server.status = ServerStatus::Ready;
                    if done {
                        server.tasks.retain(|(running, _)| *running != token);
                        // An operation still running is shown, without the
                        // detail it last reported.
                        server.progress = server
                            .tasks
                            .last()
                            .map(|(_, title)| progress_text(Some(title), None, None));
                    } else {
                        if let Some(title) = title {
                            server.tasks.retain(|(running, _)| *running != token);
                            server.tasks.push((token.clone(), title));
                        }
                        let title = server
                            .tasks
                            .iter()
                            .find(|(running, _)| *running == token)
                            .map(|(_, title)| title.as_str());
                        server.progress =
                            Some(progress_text(title, message.as_deref(), percentage));
                    }
                }
            }
            ServerEvent::ApplyEdit { label, edit } => {
                self.server_edit(key, label, edit, window, cx);
            }
            ServerEvent::InlayHintsStale => self.refresh_inlay_hints(key, window, cx),
            ServerEvent::Exited { status, stderr } => {
                self.server_exited(key, status, stderr.as_deref(), window, cx);
            }
            ServerEvent::LogMessage { message, .. } | ServerEvent::ShowMessage { message, .. } => {
                tracing::debug!(language = %key.language, "{message}");
            }
        }
        if let Some(server) = self.lsp.servers.get_mut(key)
            && server.status == ServerStatus::Starting
            && server.handle.capabilities().is_some()
        {
            server.status = ServerStatus::Ready;
        }
        // Symbols and hints asked for before the server was up, or while it
        // was still loading the project, may have come back empty.
        let idle = finishing
            && self
                .lsp
                .servers
                .get(key)
                .is_some_and(|server| server.tasks.is_empty());
        if idle || (starting && self.has_status(key, ServerStatus::Ready)) {
            self.refresh_outlines(window, cx);
            self.refresh_inlay_hints(key, window, cx);
            self.refresh_fold_ranges(key, window, cx);
        }
        cx.notify();
    }

    fn apply_diagnostics(
        &mut self,
        key: &ServerKey,
        (uri, path): (&lsp_types::Uri, &Path),
        version: Option<i32>,
        diagnostics: &[lsp_types::Diagnostic],
        cx: &mut Context<Self>,
    ) {
        let Some(encoding) = self
            .lsp
            .servers
            .get(key)
            .map(|server| server.handle.position_encoding())
        else {
            return;
        };
        for item in &self.items {
            let Some(document) = self.lsp.documents.get(&item.editor.entity_id()) else {
                continue;
            };
            if document.path != path {
                continue;
            }
            // Place them on the text they were computed for; edits since
            // then move them along in the view.
            let (_, buffer_version, rope) = version
                .and_then(|version| document.versions.iter().find(|(v, ..)| *v == version))
                .unwrap_or_else(|| document.latest());
            let root = self.root_for(path);
            let converted = notes::group(diagnostics, uri)
                .iter()
                .map(|grouped| {
                    let diagnostic = grouped.head;
                    Diagnostic {
                        range: lsp_range_to_offsets(rope, diagnostic.range, encoding),
                        severity: severity(diagnostic.severity),
                        message: diagnostic.message.clone(),
                        source: diagnostic.source.clone(),
                        code: diagnostic.code.as_ref().map(code_text),
                        code_url: diagnostic
                            .code_description
                            .as_ref()
                            .map(|description| description.href.as_str().to_owned()),
                        details: DiagnosticDetails {
                            related: grouped
                                .places(path)
                                .iter()
                                .map(|place| related_place(place, root))
                                .collect(),
                            ..DiagnosticDetails::default()
                        },
                    }
                })
                .collect();
            let buffer_version = *buffer_version;
            item.editor.update(cx, |view, cx| {
                view.set_diagnostics(buffer_version, converted, cx);
            });
        }
    }

    /// The problems the language servers report for `path`.
    pub(super) fn served_problems(&self, path: &Path) -> &[crate::problems_panel::Problem] {
        self.lsp.problems.get(path).map_or(&[], Vec::as_slice)
    }

    /// Every problem the language servers and the tasks reported, by file. What both report is
    /// listed once, with the places either points at.
    pub(super) fn all_problems(&self) -> Vec<(PathBuf, Vec<crate::problems_panel::Problem>)> {
        let mut files: BTreeMap<PathBuf, Vec<crate::problems_panel::Problem>> = self
            .lsp
            .problems
            .iter()
            .map(|(path, problems)| (path.clone(), problems.clone()))
            .collect();
        for (path, problems) in self.reported_problems() {
            merge::absorb(files.entry(path).or_default(), problems);
        }
        for (path, problems) in self.extension_problems() {
            files.entry(path).or_default().extend(problems);
        }
        for (path, problems) in &self.extensions_ui.problems {
            files
                .entry(path.clone())
                .or_default()
                .extend(problems.iter().cloned());
        }
        files.into_iter().collect()
    }

    /// Lists the problems of the servers and the tasks in the panel and the
    /// counts shortly, once for all that arrive meanwhile. A server that
    /// reports a whole project sends a list for each of its files, and
    /// merging every list again for each one is quadratic.
    pub(super) fn schedule_problems_refresh(&mut self, cx: &mut Context<Self>) {
        if self.lsp.problems_refresh.is_some() {
            return;
        }
        self.lsp.problems_refresh = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PROBLEMS_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.lsp.problems_refresh = None;
                let all = this.all_problems();
                this.refresh_problems(all, cx);
            });
        }));
    }

    /// The servers that are limited because their folder is not trusted: the ones that run in
    /// a safe mode and the ones held back, in a steady order.
    fn server_limits(&self) -> Vec<ServerLimit> {
        let mut limits: Vec<ServerLimit> = self
            .lsp
            .held
            .values()
            .map(|held| ServerLimit {
                server: held.server.clone(),
                what: format!("not started: {}", held.reason),
                held: true,
            })
            .collect();
        limits.extend(
            self.lsp
                .servers
                .values()
                .filter_map(|server| match server.standing {
                    Standing::Safer(note) => Some(ServerLimit {
                        server: server.handle.name().to_owned(),
                        what: note.to_owned(),
                        held: false,
                    }),
                    _ => None,
                }),
        );
        limits.sort_by(|a, b| (&a.server, &a.what).cmp(&(&b.server, &b.what)));
        limits.dedup_by(|a, b| a.server == b.server && a.what == b.what);
        limits
    }

    /// Whether the trust of a folder changed since its servers were started: one is trusted now
    /// whose servers were limited or held back, or one is not whose servers run as for a trusted
    /// folder. Those servers are to be started again.
    pub(super) fn servers_follow_trust(&self, cx: &App) -> bool {
        let trusted = |root: &Path| crate::trust::standing(cx, root).is_trusted();
        self.lsp.held.values().any(|held| trusted(&held.folder))
            || self
                .lsp
                .servers
                .values()
                .any(|server| server.standing.is_stale(trusted(&server.folder)))
    }

    /// The status bar's summary: the counts are those of the last listing,
    /// which the status bar would otherwise work out again in every frame.
    pub(super) fn lsp_summary(&self) -> LspSummary {
        let (errors, warnings) = self.lsp.counts;
        let activity = self.lsp.servers.values().find_map(|server| {
            let name = server.handle.name();
            match server.shown_status() {
                ServerStatus::Starting => Some(format!("{name}: starting")),
                ServerStatus::Exited => None,
                ServerStatus::Ready => server
                    .progress
                    .as_ref()
                    .map(|progress| format!("{name}: {progress}")),
            }
        });
        let stopped = self.lsp.servers.values().find_map(|server| {
            (server.status == ServerStatus::Exited).then(|| {
                (
                    server.handle.name().to_owned(),
                    server.failure.clone().unwrap_or_default(),
                )
            })
        });
        LspSummary {
            errors,
            warnings,
            activity,
            stopped,
            extra: Vec::new(),
            branch: None,
            task: None,
            remote: None,
            restricted: false,
            limits: self.server_limits(),
        }
    }
}

/// How a server is started for the folder `root`, which is not trusted: what its safe mode is,
/// from what the project holds.
fn restricted_plan(config: &vireo_lsp::ServerConfig, root: &Path) -> SafePlan {
    let local = !vireo_remote::is_remote_path(root);
    let read = |name: &str| safe::Found::read(&root.join(name));
    let exists = |path: &Path| local && path.exists();
    let folders = || {
        std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect()
    };
    let named = |name: &str| files_named(root, name);
    // The toolchain a host has chosen is not known from here either.
    let toolchain = || {
        if local {
            toolchain::user_default(vireo_platform::home_dir().as_deref())
        } else {
            Toolchain::Unmanaged
        }
    };
    safe::plan(
        &config.name,
        &Surroundings {
            root,
            command: &config.command,
            // What a host's project holds is not known from here.
            project: local.then_some(&read as &safe::ProjectFile<'_>),
            exists: &exists,
            folders: &folders,
            named: &named,
            toolchain: &toolchain,
        },
    )
}

/// Whether `path` names a share of another machine (`\\host\share`), which is not the way a folder
/// of a remote host is shown.
fn is_foreign_share(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    !vireo_remote::is_remote_path(path)
        && matches!(
            path.components().next(),
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
        )
}

/// The most folders looked through for the files of a name, past which a project is too big to
/// be told.
const MAX_FOLDERS_LOOKED_THROUGH: usize = 5000;

/// The paths, from `root` and with `/` between their parts, of the files called `name` in the
/// folders inside it, or `None` when there are more folders than are looked through. Links to
/// folders are not followed, and neither are `.git` and `node_modules`.
fn files_named(root: &Path, name: &str) -> Option<Vec<String>> {
    let mut found = Vec::new();
    let mut pending = vec![String::new()];
    let mut looked = 0;
    while let Some(folder) = pending.pop() {
        looked += 1;
        if looked > MAX_FOLDERS_LOOKED_THROUGH {
            return None;
        }
        let Ok(entries) = std::fs::read_dir(root.join(&folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(entry_name) = entry.file_name().into_string() else {
                continue;
            };
            let path = format!("{folder}{entry_name}");
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => {
                    if !matches!(entry_name.as_str(), ".git" | "node_modules") {
                        pending.push(format!("{path}/"));
                    }
                }
                Ok(_) if entry_name == name && !folder.is_empty() => found.push(path),
                _ => {}
            }
        }
    }
    Some(found)
}

/// Where `place` is as people read it: `src/main.rs:10:16`, from `root` when it is inside it.
fn shown_place(place: &notes::Place, root: Option<&Path>) -> String {
    format!(
        "{}:{}:{}",
        shown_path(&place.path.to_string_lossy(), root),
        place.position.line + 1,
        place.position.character + 1
    )
}

/// How the popup of a hover at `offset` names the definition at `location` and the link that opens
/// it: the file as it is shown elsewhere, from `root` when it is inside it, and the line. `own` is
/// where the definition is in the text hovered, when it is in that file, and a word is not
/// offered its own declaration.
fn definition_offer(
    location: &lsp_types::Location,
    own: Option<Range<usize>>,
    offset: usize,
    root: Option<&Path>,
) -> Option<(String, String)> {
    if own.is_some_and(|own| own.start <= offset && offset <= own.end) {
        return None;
    }
    let target = path_from_uri(&location.uri)?;
    let start = location.range.start;
    Some((
        format!(
            "{}:{}",
            shown_path(&target.to_string_lossy(), root),
            start.line + 1
        ),
        format!(
            "{}#L{},{}",
            target.display(),
            start.line + 1,
            start.character + 1
        ),
    ))
}

/// What the language server said of a hover.
struct Answered {
    /// The Markdown of its hover, when it had any.
    text: Option<String>,
    /// Where it said the symbol is defined.
    place: Option<lsp_types::Location>,
    /// In which unit it counts columns.
    encoding: PositionEncoding,
}

impl Asked {
    /// Waits for the server's answers. `slow` runs when the hover is late, so that the popup can
    /// show what the source says meanwhile.
    async fn answer(self, executor: &BackgroundExecutor, slow: impl FnOnce()) -> Answered {
        let encoding = self.server.position_encoding();
        let (definition, hover) = (self.definition, self.first);
        let mut answering = Box::pin(async {
            let mut answer = hover.await;
            // A server that asks for the request again, as rust-analyzer does while it indexes,
            // is asked again.
            for _ in 0..STALE_RETRIES {
                if !answer.as_ref().is_err_and(LspError::is_stale) {
                    break;
                }
                executor.timer(STALE_RETRY).await;
                answer = self.server.hover(&self.path, &self.rope, self.point).await;
            }
            answer
        });
        let answer = match select(&mut answering, executor.timer(SLOW_HOVER)).await {
            Either::Left((answer, _)) => answer,
            Either::Right(((), _)) => {
                slow();
                answering.await
            }
        };
        // A server that has nothing to say, or fails, leaves the popup to what the source itself
        // documents.
        let text = match answer {
            Ok(hover) => hover.map(|hover| hover_markdown(hover.contents)),
            Err(error) => {
                tracing::debug!(%error, "the language server could not hover");
                None
            }
        };
        let place = match select(definition, executor.timer(DEFINITION_WAIT)).await {
            Either::Left((Ok(found), _)) => found.into_iter().next(),
            _ => None,
        };
        Answered {
            text,
            place,
            encoding,
        }
    }
}

/// `place` as the editor lists it under a diagnostic, linking to where it is.
fn related_place(place: &notes::Place, root: Option<&Path>) -> vireo_editor_view::RelatedPlace {
    vireo_editor_view::RelatedPlace {
        message: place.message.clone(),
        place: shown_place(place, root),
        target: format!(
            "{}#L{},{}",
            place.path.display(),
            place.position.line + 1,
            place.position.character + 1
        ),
    }
}

/// A diagnostic's code as text, whether the server sent a number or a string.
fn code_text(code: &NumberOrString) -> String {
    match code {
        NumberOrString::Number(number) => number.to_string(),
        NumberOrString::String(text) => text.clone(),
    }
}

/// What to tell the user when a server stops: the line of its error
/// output that explains it, and how to fix the usual causes.
fn exit_message(stderr: &str) -> String {
    let reason = stderr
        .lines()
        .rev()
        .find(|line| line.to_ascii_lowercase().contains("error"))
        .or_else(|| stderr.lines().last())
        .unwrap_or(stderr)
        .trim();
    let reason = reason
        .strip_prefix("error:")
        .or_else(|| reason.strip_prefix("Error:"))
        .unwrap_or(reason)
        .trim();
    if reason.contains("Unknown binary 'rust-analyzer") {
        return format!(
            "{reason}\nInstall it for this toolchain with: rustup component add rust-analyzer"
        );
    }
    reason.to_owned()
}

/// A short status line for a server's progress report: the operation and
/// how far along it is. Messages that name files or run long, as indexers
/// send for every crate, are left out.
fn progress_text(title: Option<&str>, message: Option<&str>, percentage: Option<u32>) -> String {
    let mut text = title.unwrap_or("Working").to_owned();
    if let Some(message) = message
        .map(str::trim)
        .filter(|m| !m.is_empty() && m.chars().count() <= 24 && !names_a_path(m))
    {
        let _ = write!(text, " ({message})");
    }
    if let Some(percentage) = percentage {
        let _ = write!(text, " {percentage}%");
    }
    text
}

/// Whether `text` holds a file path: a backslash, or a slash next to a
/// letter. Counters such as `3/10` are not paths.
fn names_a_path(text: &str) -> bool {
    let bytes = text.as_bytes();
    text.contains('\\')
        || bytes.iter().enumerate().any(|(at, b)| {
            *b == b'/'
                && [at.checked_sub(1), Some(at + 1)]
                    .into_iter()
                    .flatten()
                    .any(|near| bytes.get(near).is_some_and(u8::is_ascii_alphabetic))
        })
}

/// Goes to the definition of the name at `offset` in `editor`'s own file:
/// without a server, or when it knows of nothing, a definition in the same
/// file still is one.
fn go_to_local_definition(
    editor: &Entity<EditorView>,
    offset: usize,
    window: &mut Window,
    cx: &mut App,
) {
    editor.update(cx, |view, cx| {
        view.go_to_local_definition(offset, window, cx);
    });
}

/// What the Java language server is started with so that it can debug: the plugin of the Java
/// debugger, when there is one on this machine and the server runs on it.
fn java_debug_options(language: &str, root: &Path) -> Option<serde_json::Value> {
    if language != "Java" || vireo_remote::is_remote_path(root) {
        return None;
    }
    let plugin = vireo_dap::java::find_plugin(
        vireo_platform::config_dir().as_deref(),
        vireo_platform::home_dir().as_deref(),
    )?;
    Some(vireo_dap::java::initialization_options(&plugin))
}

/// The entry of the language of `contribution` with its server first, ahead of the candidates
/// `existing` has. Contributing the same server again, as after a reload, leaves it listed once.
fn with_contribution(
    existing: Option<vireo_lsp::LanguageEntry>,
    contribution: &vireo_extensions::ServerContribution,
) -> vireo_lsp::LanguageEntry {
    let mut servers = vec![vireo_lsp::ServerConfig {
        name: contribution.name.clone(),
        command: contribution.command.clone().into(),
        args: contribution.args.clone(),
        language_ids: Vec::new(),
    }];
    let language_id = existing.as_ref().map_or_else(
        || contribution.language.to_lowercase(),
        |entry| entry.language_id.clone(),
    );
    if let Some(entry) = existing {
        servers.extend(
            entry
                .servers
                .into_iter()
                .filter(|server| server.name != contribution.name),
        );
    }
    vireo_lsp::LanguageEntry {
        language: contribution.language.clone(),
        language_id,
        servers,
    }
}

#[cfg(test)]
mod hover_offer_tests {
    use std::path::Path;

    use vireo_lsp::lsp_types::{Location, Position, Range as LspRange};
    use vireo_lsp::uri_from_path;

    use super::definition_offer;

    fn location(path: &Path, line: u32, character: u32) -> Location {
        let position = Position { line, character };
        Location {
            uri: uri_from_path(path).expect("a uri"),
            range: LspRange {
                start: position,
                end: position,
            },
        }
    }

    #[test]
    fn a_definition_is_named_by_its_file_and_line_from_the_folder() {
        let root = std::env::temp_dir().join("hover-offer");
        let path = root.join("src").join("lib.ts");
        let (label, target) =
            definition_offer(&location(&path, 11, 4), None, 5, Some(&root)).expect("an offer");
        let shown = Path::new("src").join("lib.ts");
        assert_eq!(label, format!("{}:12", shown.display()));
        assert_eq!(target, format!("{}#L12,5", path.display()));
    }

    #[test]
    fn a_word_is_not_offered_its_own_declaration() {
        let path = std::env::temp_dir().join("hover-offer").join("a.ts");
        let at = location(&path, 0, 13);
        // The declaration spans the offsets 13 to 22 of the text, and the pointer is on it.
        assert_eq!(definition_offer(&at, Some(13..22), 15, None), None);
        assert_eq!(definition_offer(&at, Some(13..22), 22, None), None);
        // A use further down is offered it.
        assert!(definition_offer(&at, Some(13..22), 80, None).is_some());
    }
}

#[cfg(test)]
mod contribution_tests {
    use vireo_extensions::ServerContribution;
    use vireo_lsp::ServerRegistry;

    use super::with_contribution;

    fn contribution(language: &str) -> ServerContribution {
        ServerContribution {
            language: language.to_owned(),
            name: "my-ls".to_owned(),
            command: "my-ls".to_owned(),
            args: vec!["--stdio".to_owned()],
        }
    }

    #[test]
    fn a_contributed_server_goes_ahead_of_the_built_in_ones() {
        let registry = ServerRegistry::builtin();
        let existing = registry
            .entries()
            .iter()
            .find(|e| e.language == "Rust")
            .cloned();
        let built_in = existing.as_ref().map_or(0, |entry| entry.servers.len());
        let entry = with_contribution(existing, &contribution("Rust"));
        assert_eq!(entry.servers[0].name, "my-ls");
        assert_eq!(entry.servers.len(), built_in + 1);
        assert_eq!(entry.language_id, "rust");
    }

    #[test]
    fn contributing_again_does_not_list_the_server_twice() {
        let once = with_contribution(None, &contribution("Zig"));
        assert_eq!(once.language_id, "zig");
        let twice = with_contribution(Some(once.clone()), &contribution("Zig"));
        assert_eq!(twice, once);
    }
}

#[cfg(test)]
mod progress_tests {
    use super::{ServerStatus, Standing, progress_text, shown_status};

    #[test]
    fn a_server_is_started_again_when_the_trust_of_its_folder_changes_under_it() {
        // Started for a trusted folder, which is not any more: it ran what the project asked.
        assert!(Standing::Trusted.is_stale(false));
        assert!(!Standing::Trusted.is_stale(true));
        // Started in its safe mode, and the folder is trusted now.
        assert!(Standing::Safer("no build scripts").is_stale(true));
        assert!(!Standing::Safer("no build scripts").is_stale(false));
        // One that runs nothing of the project is right either way.
        assert!(!Standing::Restricted.is_stale(true));
        assert!(!Standing::Restricted.is_stale(false));
    }

    #[test]
    fn a_server_that_answered_initialize_is_not_shown_as_starting() {
        assert_eq!(
            shown_status(ServerStatus::Starting, false),
            ServerStatus::Starting
        );
        assert_eq!(
            shown_status(ServerStatus::Starting, true),
            ServerStatus::Ready
        );
        assert_eq!(
            shown_status(ServerStatus::Exited, true),
            ServerStatus::Exited
        );
    }

    #[test]
    fn progress_keeps_short_messages_and_drops_paths() {
        assert_eq!(
            progress_text(
                Some("Indexing"),
                Some("194/747: C:\\cargo\\russh"),
                Some(25)
            ),
            "Indexing 25%"
        );
        assert_eq!(
            progress_text(Some("Building"), Some("3/10"), None),
            "Building (3/10)"
        );
        assert_eq!(progress_text(None, None, Some(5)), "Working 5%");
        let message = super::exit_message(
            "info: syncing\nerror: Unknown binary 'rust-analyzer.exe' in official toolchain 'stable'",
        );
        assert!(message.starts_with("Unknown binary"), "{message}");
        assert!(message.contains("rustup component add rust-analyzer"));
        assert_eq!(super::exit_message("panicked here"), "panicked here");
        assert_eq!(
            progress_text(Some("Loading"), Some("crates/ui"), None),
            "Loading"
        );
    }
}

#[cfg(test)]
mod remote_tests {
    use vireo_lsp::{ServerConfig, ServerRegistry};

    use super::not_installed_message;

    fn servers(names: &[&str]) -> Vec<ServerConfig> {
        names
            .iter()
            .map(|name| ServerConfig {
                name: (*name).to_owned(),
                command: (*name).into(),
                args: Vec::new(),
                language_ids: Vec::new(),
            })
            .collect()
    }

    #[test]
    fn the_message_names_the_server_and_how_to_install_it() {
        assert_eq!(
            not_installed_message(
                "box",
                &servers(&["rust-analyzer"]),
                "Restart Language Servers"
            ),
            "rust-analyzer is not installed on box. Install rust-analyzer there with \
             `rustup component add rust-analyzer`, then run Restart Language Servers."
        );
    }

    #[test]
    fn with_several_candidates_the_best_one_is_suggested() {
        let registry = ServerRegistry::builtin();
        let message = not_installed_message(
            "box",
            registry.candidates("Python"),
            "Restart Language Servers",
        );
        assert!(
            message.starts_with("None of basedpyright, pyright or pylsp is installed on box."),
            "{message}"
        );
        assert!(message.contains("`pip install basedpyright`"), "{message}");
    }

    #[test]
    fn a_server_that_is_not_a_known_one_has_no_command_to_suggest() {
        assert_eq!(
            not_installed_message("box", &servers(&["mine"]), "Restart Language Servers"),
            "mine is not installed on box. Install one there, then run Restart Language Servers."
        );
    }
}

#[cfg(test)]
mod restricted_tests {
    use std::fs;
    use std::path::Path;

    use super::{files_named, is_foreign_share};

    #[test]
    fn the_files_of_a_name_are_found_in_the_folders_inside() {
        let root = tempfile::tempdir().expect("folder");
        for file in [
            "analysis_options.yaml",
            "packages/app/analysis_options.yaml",
            "packages/app/lib/other.yaml",
            "node_modules/x/analysis_options.yaml",
            ".git/analysis_options.yaml",
        ] {
            let path = root.path().join(file);
            fs::create_dir_all(path.parent().expect("parent")).expect("folders");
            fs::write(path, "").expect("file");
        }
        // The file of the folder itself is not among them.
        assert_eq!(
            files_named(root.path(), "analysis_options.yaml"),
            Some(vec!["packages/app/analysis_options.yaml".to_owned()])
        );
    }

    #[test]
    fn a_share_of_another_machine_is_told_from_a_folder_of_a_host() {
        assert!(!is_foreign_share(&std::env::temp_dir()));
        assert!(!is_foreign_share(Path::new("relative/file.rs")));
        assert!(!is_foreign_share(
            &vireo_remote::root_for("box").join("home").join("a.rs")
        ));
        if cfg!(windows) {
            assert!(is_foreign_share(Path::new(r"\\attacker\share\a.rs")));
            assert!(is_foreign_share(Path::new(r"\\?\UNC\attacker\share\a.rs")));
        }
    }
}
