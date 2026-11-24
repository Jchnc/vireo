//! Bridges open editors and language servers.
//!
//! One server runs per language, rooted at the open folder (or at the
//! file's directory without one). Editors never see the protocol: their
//! requests arrive here as events and the answers go back through the
//! view's methods, converted to byte offsets of the right text version.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::str::FromStr as _;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use ropey::Rope;
use vireo_editor_view::{Completion, CompletionKind, Diagnostic, EditorView, Severity};
use vireo_lsp::lsp_types::{
    self, CompletionItemKind, CompletionTextEdit, DiagnosticSeverity, Documentation, NumberOrString,
};
use vireo_lsp::{
    LanguageServer, PositionEncoding, ServerEvent, ServerRegistry, hover_markdown, offset_from_lsp,
    path_from_uri,
};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::notification::Notification;
use vireo_ui::gpui::{App, Context, Entity, EntityId, Task, Window};

use super::Workspace;
use crate::actions::RestartLanguageServers;

/// Text versions kept per document so late diagnostics can be placed on
/// the text they were computed for.
const KEPT_VERSIONS: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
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
}

/// What the server last saw of one open document.
struct Document {
    path: PathBuf,
    language: String,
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
    servers: HashMap<String, Server>,
    documents: HashMap<EntityId, Document>,
    /// Problems reported per file, for the panel and the counts.
    problems: HashMap<PathBuf, Vec<crate::problems_panel::Problem>>,
    /// The diagnostics as the server sent them, for code action requests.
    pub(super) raw_diagnostics: HashMap<PathBuf, Vec<lsp_types::Diagnostic>>,
    events: Option<Task<()>>,
    sender: Option<mpsc::UnboundedSender<(String, u64, ServerEvent)>>,
    /// Counts restarts, so events from servers already replaced are
    /// dropped.
    generation: u64,
    extensions_applied: bool,
}

/// The status bar's summary of the language servers.
pub(crate) struct LspSummary {
    pub errors: usize,
    pub warnings: usize,
    pub activity: Option<String>,
    /// A server that stopped, by name, with why.
    pub stopped: Option<(String, String)>,
    /// Short texts extensions put in the status bar.
    pub extra: Vec<String>,
    /// The checked out branch of the open folder.
    pub branch: Option<crate::branch_summary::BranchSummary>,
    /// The task that ran last.
    pub task: Option<super::tasks::TaskStatus>,
}

fn completion_kind(kind: Option<CompletionItemKind>) -> CompletionKind {
    match kind {
        Some(
            CompletionItemKind::FUNCTION
            | CompletionItemKind::METHOD
            | CompletionItemKind::CONSTRUCTOR,
        ) => CompletionKind::Function,
        Some(
            CompletionItemKind::CLASS
            | CompletionItemKind::STRUCT
            | CompletionItemKind::ENUM
            | CompletionItemKind::INTERFACE
            | CompletionItemKind::TYPE_PARAMETER,
        ) => CompletionKind::Type,
        Some(CompletionItemKind::MODULE) => CompletionKind::Module,
        Some(CompletionItemKind::FIELD | CompletionItemKind::PROPERTY) => CompletionKind::Property,
        Some(CompletionItemKind::VARIABLE) => CompletionKind::Variable,
        Some(
            CompletionItemKind::CONSTANT
            | CompletionItemKind::ENUM_MEMBER
            | CompletionItemKind::VALUE,
        ) => CompletionKind::Constant,
        Some(CompletionItemKind::KEYWORD) => CompletionKind::Keyword,
        _ => CompletionKind::Other,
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
    ) -> mpsc::UnboundedSender<(String, u64, ServerEvent)> {
        if let Some(sender) = &self.lsp.sender {
            return sender.clone();
        }
        let (sender, mut receiver) = mpsc::unbounded::<(String, u64, ServerEvent)>();
        self.lsp.events = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some((language, generation, event)) = receiver.next().await {
                if this
                    .update_in(cx, |this, window, cx| {
                        if generation == this.lsp.generation {
                            this.server_event(&language, event, window, cx);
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

    /// The running server for `language`, started on first use.
    fn server_for(
        &mut self,
        language: &str,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Arc<LanguageServer>> {
        if let Some(server) = self.lsp.servers.get(language) {
            return (server.status != ServerStatus::Exited).then(|| Arc::clone(&server.handle));
        }
        self.apply_extension_servers(cx);
        let config = self.lsp.registry.find(language)?;
        let root = self
            .project
            .as_ref()
            .map(|project| project.root.clone())
            .filter(|root| path.starts_with(root))
            .or_else(|| path.parent().map(Path::to_path_buf))?;
        let sender = self.lsp_events(window, cx);
        let name = language.to_owned();
        let generation = self.lsp.generation;
        let started = LanguageServer::start(&config, &root, move |event| {
            let _ = sender.unbounded_send((name.clone(), generation, event));
        });
        match started {
            Ok(server) => {
                tracing::info!(server = server.name(), root = %root.display(), "language server started");
                let server = Arc::new(server);
                self.lsp.servers.insert(
                    language.to_owned(),
                    Server {
                        handle: Arc::clone(&server),
                        status: ServerStatus::Starting,
                        failure: None,
                        progress: None,
                        tasks: Vec::new(),
                    },
                );
                cx.notify();
                Some(server)
            }
            Err(err) => {
                tracing::warn!(language, "language server failed to start: {err}");
                None
            }
        }
    }

    /// Stops every language server and starts the ones the open documents
    /// need again, as after a folder change or when one stopped.
    pub(super) fn lsp_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lsp.servers.is_empty() {
            return;
        }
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

    pub(super) fn restart_language_servers(
        &mut self,
        _: &RestartLanguageServers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_restart(window, cx);
    }

    /// Applies servers contributed by extensions again, after a reload.
    pub(super) fn lsp_reset_extension_servers(&mut self) {
        self.lsp.extensions_applied = false;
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
                servers.extend(entry.servers);
            }
            self.lsp.registry.set(vireo_lsp::LanguageEntry {
                language: contribution.language.clone(),
                language_id,
                servers,
            });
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
        // Language servers run locally and cannot read remote files.
        if self.remote_fs(&path).is_some() {
            return;
        }
        let (rope, version) = {
            let buffer = view.editor().buffer();
            (buffer.rope().clone(), buffer.version())
        };
        let Some(server) = self.server_for(&language, &path, window, cx) else {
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
                versions: VecDeque::from([(1, version, rope)]),
            },
        );
        self.schedule_inlay_hints(editor, Duration::ZERO, window, cx);
        self.schedule_fold_ranges(editor, Duration::ZERO, window, cx);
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
            .and_then(|document| self.lsp.servers.get(&document.language))
            .is_some_and(|server| server.status != ServerStatus::Exited)
    }

    /// The text the server has of the document of `editor`, with the buffer
    /// version it is from.
    pub(super) fn document_text(&self, editor: &Entity<EditorView>) -> Option<(u64, Rope)> {
        let (_, version, rope) = self.lsp.documents.get(&self.doc_id(editor))?.latest();
        Some((*version, rope.clone()))
    }

    pub(super) fn lsp_close(&mut self, editor: &Entity<EditorView>) {
        self.inlay_tasks.remove(&self.doc_id(editor));
        self.fold_tasks.remove(&self.doc_id(editor));
        let Some(document) = self.lsp.documents.remove(&self.doc_id(editor)) else {
            return;
        };
        if let Some(server) = self.lsp.servers.get(&document.language) {
            let _ = server.handle.did_close(&document.path);
        }
    }

    /// Sends the edits made since the last sync.
    pub(super) fn lsp_changed(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let Some(document) = self.lsp.documents.get_mut(&self.doc_id(editor)) else {
            return;
        };
        let Some(server) = self.lsp.servers.get(&document.language) else {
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
            });
        if same {
            if let Some(document) = self.lsp.documents.get(&self.doc_id(editor))
                && let Some(server) = self.lsp.servers.get(&document.language)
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
        let server = self.lsp.servers.get(&document.language)?;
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

    pub(super) fn lsp_complete(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        trigger: Option<char>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_changed(editor, cx);
        let Some((path, server)) = self.document_server(editor) else {
            return;
        };
        if let Some(trigger) = trigger {
            let triggers = server
                .capabilities()
                .and_then(|capabilities| capabilities.completion_provider.as_ref())
                .and_then(|provider| provider.trigger_characters.clone())
                .unwrap_or_default();
            if !triggers.iter().any(|t| t.starts_with(trigger)) {
                return;
            }
        }
        let buffer = editor.read(cx).editor().buffer();
        let rope = buffer.rope().clone();
        let point = buffer.offset_to_point(offset);
        let encoding = server.position_encoding();
        let request = server.completion(&path, &rope, point, trigger);
        let editor = editor.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(result) = request.await else {
                return;
            };
            let word_start = {
                let mut start = offset;
                let mut chars = rope.chars_at(rope.byte_to_char(offset)).reversed();
                while let Some(c) = chars.next()
                    && (c.is_alphanumeric() || c == '_')
                {
                    start -= c.len_utf8();
                }
                start
            };
            let mut items: Vec<(String, Completion)> = result
                .items
                .into_iter()
                .map(|item| {
                    let (insert_text, replace) = match item.text_edit {
                        Some(CompletionTextEdit::Edit(edit)) => (
                            edit.new_text,
                            lsp_range_to_offsets(&rope, edit.range, encoding),
                        ),
                        Some(CompletionTextEdit::InsertAndReplace(edit)) => (
                            edit.new_text,
                            lsp_range_to_offsets(&rope, edit.insert, encoding),
                        ),
                        None => (
                            item.insert_text
                                .clone()
                                .unwrap_or_else(|| item.label.clone()),
                            word_start..offset,
                        ),
                    };
                    // Snippets insert their default text with the first
                    // placeholder selected.
                    let (insert_text, tab_stops) =
                        if item.insert_text_format == Some(lsp_types::InsertTextFormat::SNIPPET) {
                            vireo_lsp::expand_snippet(&insert_text)
                        } else {
                            (insert_text, Vec::new())
                        };
                    let detail = item
                        .label_details
                        .as_ref()
                        .and_then(|details| details.detail.clone().or(details.description.clone()))
                        .or(item.detail.clone());
                    let sort = item.sort_text.clone().unwrap_or_else(|| item.label.clone());
                    (
                        sort,
                        Completion {
                            filter_text: item.filter_text.unwrap_or_else(|| item.label.clone()),
                            label: item.label,
                            detail: detail.map(|detail| detail.trim().to_owned()),
                            documentation: item.documentation.map(|documentation| {
                                match documentation {
                                    Documentation::String(text) => text,
                                    Documentation::MarkupContent(markup) => markup.value,
                                }
                            }),
                            kind: completion_kind(item.kind),
                            insert_text,
                            replace,
                            tab_stops,
                        },
                    )
                })
                .collect();
            items.sort_by(|a, b| a.0.cmp(&b.0));
            let items = items.into_iter().map(|(_, item)| item).collect();
            editor.update(cx, |view, cx| view.show_completions(items, cx));
        })
        .detach();
    }

    pub(super) fn lsp_hover(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_changed(editor, cx);
        let Some((path, server)) = self.document_server(editor) else {
            editor.update(cx, |view, cx| view.hover_unanswered(offset, cx));
            return;
        };
        let buffer = editor.read(cx).editor().buffer();
        let request = server.hover(&path, buffer.rope(), buffer.offset_to_point(offset));
        let editor = editor.clone();
        cx.spawn_in(window, async move |_, cx| {
            // A server that has nothing to say, or fails, leaves the popup to what the source
            // itself documents.
            let text = request
                .await
                .ok()
                .flatten()
                .map(|hover| hover_markdown(hover.contents))
                .filter(|text| !text.trim().is_empty());
            editor.update(cx, |view, cx| match text {
                Some(text) => view.show_hover(offset, &text, cx),
                None => view.hover_unanswered(offset, cx),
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
        let Some((path, server)) = self.document_server(editor) else {
            go_to_local_definition(editor, offset, window, cx);
            return;
        };
        let buffer = editor.read(cx).editor().buffer();
        let request = server.definition(&path, buffer.rope(), buffer.offset_to_point(offset));
        let encoding = server.position_encoding();
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let location = request
                .await
                .ok()
                .and_then(|locations| locations.into_iter().next());
            let _ = this.update_in(cx, |this, window, cx| {
                match location.and_then(|location| {
                    path_from_uri(&location.uri).map(|target| (target, location.range))
                }) {
                    Some((target, range)) => {
                        this.open_lsp_location(&target, range, encoding, window, cx);
                    }
                    None => go_to_local_definition(&editor, offset, window, cx),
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
            cx.open_url(target);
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
        let path = if let Some(rest) = location.strip_prefix("file://") {
            lsp_types::Uri::from_str(&format!("file://{rest}"))
                .ok()
                .and_then(|uri| path_from_uri(&uri))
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
        let Some(path) = path.filter(|path| path.is_file()) else {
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
        language: &str,
        status: Option<i32>,
        stderr: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::warn!(language, ?status, "language server exited");
        let failure = match (stderr, status) {
            (Some(stderr), _) if !stderr.trim().is_empty() => exit_message(stderr),
            (_, Some(code)) => format!("It exited with code {code}."),
            _ => "It exited.".to_owned(),
        };
        // A server that fails says why on its error output.
        if status != Some(0)
            && let Some(server) = self.lsp.servers.get(language)
        {
            let title = format!("{} stopped", server.handle.name());
            window.push_notification(Notification::warning(failure.clone()).title(title), cx);
        }
        if let Some(server) = self.lsp.servers.get_mut(language) {
            server.status = ServerStatus::Exited;
            server.failure = Some(failure);
            server.progress = None;
            server.tasks.clear();
        }
        self.clear_inlay_hints_of(language, cx);
        self.clear_fold_ranges_of(language, cx);
        cx.notify();
    }

    /// Makes the edits a server asked for while running one of its
    /// commands.
    fn server_edit(
        &mut self,
        language: &str,
        label: Option<String>,
        edit: lsp_types::WorkspaceEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(encoding) = self
            .lsp
            .servers
            .get(language)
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
            window.push_notification(Notification::error(err).title(title), cx);
        }
    }

    /// Whether the server for `language` is in `status`.
    fn has_status(&self, language: &str, status: ServerStatus) -> bool {
        self.lsp
            .servers
            .get(language)
            .is_some_and(|server| server.status == status)
    }

    /// Records the diagnostics of a file and puts them on the editors that
    /// have it open.
    fn server_diagnostics(
        &mut self,
        language: &str,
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
            .get(language)
            .map_or(PositionEncoding::Utf16, |server| {
                server.handle.position_encoding()
            });
        let problems = diagnostics
            .iter()
            .map(|d| crate::problems_panel::Problem {
                level: match severity(d.severity) {
                    Severity::Error => crate::problems_panel::Level::Error,
                    Severity::Warning => crate::problems_panel::Level::Warning,
                    Severity::Information | Severity::Hint => crate::problems_panel::Level::Info,
                },
                message: d.message.clone(),
                source: d.source.clone(),
                range: d.range,
                encoding,
            })
            .collect();
        self.lsp.problems.insert(path.clone(), problems);
        self.lsp
            .raw_diagnostics
            .insert(path.clone(), diagnostics.to_vec());
        let all = self.all_problems();
        self.refresh_problems(all, cx);
        self.apply_diagnostics(language, &path, version, diagnostics, cx);
    }

    fn server_event(
        &mut self,
        language: &str,
        event: ServerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let starting = self.has_status(language, ServerStatus::Starting);
        let finishing = matches!(&event, ServerEvent::Progress { done: true, .. });
        match event {
            ServerEvent::Diagnostics {
                uri,
                version,
                diagnostics,
            } => self.server_diagnostics(language, &uri, version, &diagnostics, cx),
            ServerEvent::Progress {
                token,
                title,
                message,
                percentage,
                done,
            } => {
                if let Some(server) = self.lsp.servers.get_mut(language) {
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
                self.server_edit(language, label, edit, window, cx);
            }
            ServerEvent::InlayHintsStale => self.refresh_inlay_hints(language, window, cx),
            ServerEvent::Exited { status, stderr } => {
                self.server_exited(language, status, stderr.as_deref(), window, cx);
            }
            ServerEvent::LogMessage { message, .. } | ServerEvent::ShowMessage { message, .. } => {
                tracing::debug!(language, "{message}");
            }
        }
        if let Some(server) = self.lsp.servers.get_mut(language)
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
                .get(language)
                .is_some_and(|server| server.tasks.is_empty());
        if idle || (starting && self.has_status(language, ServerStatus::Ready)) {
            self.refresh_outlines(window, cx);
            self.refresh_inlay_hints(language, window, cx);
            self.refresh_fold_ranges(language, window, cx);
        }
        cx.notify();
    }

    fn apply_diagnostics(
        &mut self,
        language: &str,
        path: &Path,
        version: Option<i32>,
        diagnostics: &[lsp_types::Diagnostic],
        cx: &mut Context<Self>,
    ) {
        let Some(encoding) = self
            .lsp
            .servers
            .get(language)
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
            let converted = diagnostics
                .iter()
                .map(|diagnostic| Diagnostic {
                    range: lsp_range_to_offsets(rope, diagnostic.range, encoding),
                    severity: severity(diagnostic.severity),
                    message: diagnostic.message.clone(),
                    source: diagnostic.source.clone(),
                    code: diagnostic.code.as_ref().map(|code| match code {
                        NumberOrString::Number(number) => number.to_string(),
                        NumberOrString::String(text) => text.clone(),
                    }),
                    code_url: diagnostic
                        .code_description
                        .as_ref()
                        .map(|description| description.href.as_str().to_owned()),
                })
                .collect();
            let buffer_version = *buffer_version;
            item.editor.update(cx, |view, cx| {
                view.set_diagnostics(buffer_version, converted, cx);
            });
        }
    }

    /// Every problem the language servers and the tasks reported, by file.
    pub(super) fn all_problems(&self) -> Vec<(PathBuf, Vec<crate::problems_panel::Problem>)> {
        let mut files: BTreeMap<PathBuf, Vec<crate::problems_panel::Problem>> = self
            .lsp
            .problems
            .iter()
            .map(|(path, problems)| (path.clone(), problems.clone()))
            .collect();
        for (path, problems) in self.task_problems() {
            files.entry(path).or_default().extend(problems);
        }
        files.into_iter().collect()
    }

    pub(super) fn lsp_summary(&self) -> LspSummary {
        let level_count = |level| {
            self.lsp
                .problems
                .values()
                .flatten()
                .filter(|problem| problem.level == level)
                .count()
        };
        let (task_errors, task_warnings) = self.task_counts();
        let errors = level_count(crate::problems_panel::Level::Error) + task_errors;
        let warnings = level_count(crate::problems_panel::Level::Warning) + task_warnings;
        let activity = self.lsp.servers.values().find_map(|server| {
            let name = server.handle.name();
            match server.status {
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
        }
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

#[cfg(test)]
mod progress_tests {
    use super::progress_text;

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
