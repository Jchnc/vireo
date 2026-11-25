//! The request tab itself: what it holds, how a request goes in and out of its fields, and how it
//! is sent and its answer taken.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use futures::StreamExt as _;
use futures::channel::mpsc;
use vireo_chirp::curl;
use vireo_chirp::draft::{Auth, BodyKind, Draft, Pair, Part};
use vireo_chirp::history::Item;
use vireo_chirp::view::{self, EventParser, Kind, Outcome, PRETTY_LIMIT, SHOWN_LIMIT};
use vireo_chirp::{
    Answer as Named, Cancel, Context as PrepareContext, Dynamic, Event, Head, Request, Response,
    SendError, Variables, prepare, spawn,
};
use vireo_editor_core::{Buffer, Editor};
use vireo_editor_view::{Appearance, EditorView, LineNumbers, RunState};
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::{
    AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, Image,
    ImageFormat, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Task, Window, div, px, relative,
};
use vireo_ui::toast::Toast;

use super::hub::Hub;
use super::pretty::{self, Shown};
use super::table::{PairTable, TableEvent};
use super::{FocusAddress, KEY_CONTEXT, NextSection, PreviousSection, StopRequest};
use crate::actions::{CopyRequestAsCurl, ImportRequestFromCurl, Save, SendRequest};

/// How wide the window must be for the list of history to be open in a new tab.
const RAIL_MIN_WINDOW: f32 = 1100.0;

/// How many characters one change of the address must add for it to be a paste.
const PASTE_LENGTH: usize = 6;

/// A request of a `.http` file, which the tab was opened for.
#[derive(Clone)]
pub(crate) struct Origin {
    /// The file.
    pub file: PathBuf,
    /// What names the request in the file, as the key of its button in the gutter.
    pub key: String,
    /// The name `# @name` gives it, which later requests can refer to.
    pub name: Option<String>,
    /// The variables the file declares above it, in order.
    pub variables: Vec<(String, String)>,
}

/// What the tab asks of the window.
pub(crate) enum ChirpEvent {
    /// A request of a file is being sent, or was answered: how its button looks now.
    Ran {
        file: PathBuf,
        key: String,
        state: Option<RunState>,
    },
    /// The request is to be saved in a collection.
    Save {
        request: Request,
        /// The collection and the title it was opened from, when it was.
        from: Option<(String, String)>,
    },
    /// A file is to be shown, at a line.
    Open { path: PathBuf, line: usize },
}

impl EventEmitter<ChirpEvent> for ChirpView {}

/// The parts of the request the tab lists.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Params,
    Headers,
    Body,
    Auth,
    Environment,
}

impl Section {
    pub(super) const ALL: [Self; 5] = [
        Self::Params,
        Self::Headers,
        Self::Body,
        Self::Auth,
        Self::Environment,
    ];
}

/// The parts of the answer the tab lists.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Reply {
    Body,
    Headers,
    Cookies,
}

/// How the body of the answer is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Pretty,
    Raw,
    Preview,
}

/// The list beside the request.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Rail {
    History,
    Saved,
}

/// How the request signs in; the fields it uses are the two of the tab's.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AuthKind {
    None,
    Bearer,
    Basic,
    ApiKey,
}

/// A request that is on its way.
pub(super) struct Sending {
    pub cancel: Cancel,
    _task: Task<()>,
}

/// An event of a stream, as the list shows it.
pub(super) struct Streamed {
    pub name: String,
    pub data: String,
}

/// The answer, taken apart for showing.
pub(super) struct Answer {
    pub response: Response,
    pub kind: Kind,
    /// The body as text, when it is text and not too large.
    pub text: Option<String>,
    /// The body laid out, once the formatter is done.
    pub pretty: Option<Shown>,
    pub pretty_view: Option<Entity<EditorView>>,
    pub raw_view: Option<Entity<EditorView>>,
    pub image: Option<Arc<Image>>,
    /// Whether the user asked to see a body that is over the limit.
    pub forced: bool,
    /// Whether the formatter is still at work.
    pub formatting: bool,
}

impl Answer {
    /// Whether the body is too large to show without asking.
    pub(super) fn too_large(&self) -> bool {
        self.response.body.len() > SHOWN_LIMIT && !self.forced
    }

    /// Whether the body is too large to be laid out, and shows as it came.
    pub(super) fn unformatted(&self) -> bool {
        self.response.body.len() > PRETTY_LIMIT
    }
}

/// What the answer pane shows.
pub(super) enum Phase {
    /// Nothing was sent yet.
    Idle,
    /// The request is on its way.
    Sending,
    /// A stream of events: open while it goes on, stopped once it was cancelled.
    Streaming { head: Head, open: bool },
    /// The answer is here.
    Done(Box<Answer>),
    /// There was none.
    Failed(String),
}

/// A request tab.
pub(crate) struct ChirpView {
    pub(super) hub: Entity<Hub>,
    pub(super) focus: FocusHandle,
    pub(super) draft: Draft,
    pub(super) origin: Option<Origin>,
    /// The collection and the title the request was opened from, which saving writes back to.
    pub(super) saved_as: Option<(String, String)>,
    pub(super) title: Option<String>,
    pub(super) url: Entity<InputState>,
    pub(super) params: Entity<PairTable>,
    pub(super) headers: Entity<PairTable>,
    pub(super) form: Entity<PairTable>,
    pub(super) parts: Entity<PairTable>,
    pub(super) variables: Entity<PairTable>,
    pub(super) body: Entity<EditorView>,
    pub(super) file: Entity<InputState>,
    pub(super) auth_a: Entity<InputState>,
    pub(super) auth_b: Entity<InputState>,
    pub(super) auth_kind: AuthKind,
    pub(super) in_query: bool,
    pub(super) section: Section,
    pub(super) reply: Reply,
    pub(super) mode: Mode,
    pub(super) rail: Rail,
    pub(super) rail_open: bool,
    pub(super) phase: Phase,
    /// The names of the variables the last request left unfilled.
    pub(super) unresolved: Vec<String>,
    pub(super) sending: Option<Sending>,
    pub(super) stream: Vec<Streamed>,
    parser: EventParser,
    generation: u64,
    /// How long the address was after the last change, to tell a paste from typing.
    address_len: usize,
    pub(super) scroll: vireo_ui::gpui::ScrollHandle,
    pub(super) reply_scroll: vireo_ui::gpui::ScrollHandle,
    pub(super) rail_scroll: vireo_ui::gpui::ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ChirpView {
    fn focus_handle(&self, cx: &vireo_ui::gpui::App) -> FocusHandle {
        self.url.focus_handle(cx)
    }
}

/// How the editors inside the tab look: the text of a body or of an answer, with its numbers.
fn appearance(numbers: bool) -> Appearance {
    Appearance {
        line_numbers: if numbers {
            LineNumbers::On
        } else {
            LineNumbers::Off
        },
        highlight_active_line: false,
        minimap: false,
        sticky_scroll: false,
        run_buttons: false,
        indent_guides: false,
        ..Appearance::default()
    }
}

/// An editor over `text`, colored as the language `language`.
pub(super) fn editor(
    text: &str,
    language: Option<&str>,
    numbers: bool,
    window: &mut Window,
    cx: &mut Context<ChirpView>,
) -> Entity<EditorView> {
    cx.new(|cx| {
        let mut view = EditorView::new(Editor::new(Buffer::new(text)), window, cx);
        view.set_appearance(appearance(numbers), window, cx);
        if let Some(language) = language
            && let Some(language) = vireo_editor_view::languages(cx).by_name(language)
        {
            view.set_language(Some(language), cx);
        }
        view
    })
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

impl ChirpView {
    pub(crate) fn new(hub: Entity<Hub>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com/api"));
        let table = |id, key, value, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| PairTable::new(id, key, value, window, cx))
        };
        let params = table("chirp-params", "Parameter", "Value", window, cx);
        let headers = table("chirp-headers", "Header", "Value", window, cx);
        let form = table("chirp-form", "Field", "Value", window, cx);
        let parts = table(
            "chirp-parts",
            "Field",
            "Value, or @path of a file",
            window,
            cx,
        );
        let variables = table("chirp-variables", "Variable", "Value", window, cx);
        let body = editor("", None, false, window, cx);
        let file = cx.new(|cx| InputState::new(window, cx).placeholder("Path of the file to send"));
        let auth_a = cx.new(|cx| InputState::new(window, cx));
        let auth_b = cx.new(|cx| InputState::new(window, cx));
        let mut subscriptions = vec![
            cx.subscribe_in(&url, window, Self::url_event),
            cx.observe(&hub, |_, _, cx| cx.notify()),
        ];
        subscriptions.push(cx.subscribe_in(
            &params,
            window,
            |this, table, _: &TableEvent, window, cx| this.params_edited(table, window, cx),
        ));
        for other in [&headers, &form, &parts, &variables] {
            subscriptions.push(cx.subscribe(other, |_, _, _: &TableEvent, cx| cx.notify()));
        }
        Self {
            hub,
            focus: cx.focus_handle(),
            draft: Draft::default(),
            origin: None,
            saved_as: None,
            title: None,
            url,
            params,
            headers,
            form,
            parts,
            variables,
            body,
            file,
            auth_a,
            auth_b,
            auth_kind: AuthKind::None,
            in_query: false,
            section: Section::Params,
            reply: Reply::Body,
            mode: Mode::Pretty,
            rail: Rail::History,
            rail_open: window.viewport_size().width > px(RAIL_MIN_WINDOW),
            phase: Phase::Idle,
            unresolved: Vec::new(),
            sending: None,
            stream: Vec::new(),
            parser: EventParser::default(),
            generation: 0,
            address_len: 0,
            scroll: vireo_ui::gpui::ScrollHandle::new(),
            reply_scroll: vireo_ui::gpui::ScrollHandle::new(),
            rail_scroll: vireo_ui::gpui::ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    /// What the tab is called.
    pub(crate) fn name(&self, cx: &vireo_ui::gpui::App) -> String {
        if let Some(title) = &self.title {
            return title.clone();
        }
        let url = self.url.read(cx).value().to_string();
        let url = url.trim();
        if url.is_empty() {
            return "New Request".to_owned();
        }
        let path = url
            .split_once("://")
            .map_or(url, |(_, rest)| rest)
            .trim_end_matches('/');
        format!("{} {}", self.draft.method, path)
    }

    /// Closes the list beside the request, to leave room in a tab that is narrow.
    pub(crate) fn hide_rail(&mut self) {
        self.rail_open = false;
    }

    /// The `.http` file the request in the tab came from.
    pub(crate) fn origin_file(&self) -> Option<&std::path::Path> {
        self.origin.as_ref().map(|origin| origin.file.as_path())
    }

    // ---- The fields and the draft --------------------------------------------------------

    fn url_event(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let text = input.read(cx).value().to_string();
                // A command pasted into the address is read as a request; one that is being typed
                // is left alone until it is whole.
                let pasted = text.len() > self.address_len + PASTE_LENGTH;
                self.address_len = text.len();
                if pasted && text.trim_start().starts_with("curl ") {
                    self.import_curl(&text, window, cx);
                    return;
                }
                if text == self.draft.url {
                    return;
                }
                self.draft.set_url(&text);
                let pairs = self.draft.params.clone();
                self.params
                    .update(cx, |table, cx| table.set_pairs(&pairs, window, cx));
                cx.notify();
            }
            InputEvent::PressEnter { .. } => self.send(window, cx),
            _ => {}
        }
    }

    fn params_edited(
        &mut self,
        table: &Entity<PairTable>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pairs = table.read(cx).pairs(cx);
        if pairs == self.draft.params {
            return;
        }
        self.draft.set_params(pairs);
        let url = self.draft.url.clone();
        if self.url.read(cx).value() != url.as_str() {
            self.url
                .update(cx, |input, cx| input.set_value(url, window, cx));
        }
        cx.notify();
    }

    /// Shows `request` in the fields, in place of what they held.
    pub(crate) fn load(
        &mut self,
        request: &Request,
        origin: Option<Origin>,
        title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.draft = Draft::from_request(request);
        self.origin = origin;
        self.title = title;
        self.saved_as = None;
        let draft = self.draft.clone();
        self.url.update(cx, |input, cx| {
            input.set_value(draft.url.clone(), window, cx);
        });
        self.params
            .update(cx, |table, cx| table.set_pairs(&draft.params, window, cx));
        self.headers
            .update(cx, |table, cx| table.set_pairs(&draft.headers, window, cx));
        self.form
            .update(cx, |table, cx| table.set_pairs(&draft.form, window, cx));
        let parts: Vec<Pair> = draft
            .parts
            .iter()
            .map(|part| Pair {
                enabled: part.enabled,
                key: part.name.clone(),
                value: if part.file {
                    format!("@{}", part.value)
                } else {
                    part.value.clone()
                },
            })
            .collect();
        self.parts
            .update(cx, |table, cx| table.set_pairs(&parts, window, cx));
        let language = match draft.body_kind {
            BodyKind::Json => Some("JSON"),
            BodyKind::Xml => Some("HTML"),
            _ => None,
        };
        self.body = editor(&draft.text, language, false, window, cx);
        self.file.update(cx, |input, cx| {
            input.set_value(draft.file.clone(), window, cx);
        });
        let (kind, a, b, in_query) = match &draft.auth {
            Auth::None => (AuthKind::None, String::new(), String::new(), false),
            Auth::Bearer(token) => (AuthKind::Bearer, token.clone(), String::new(), false),
            Auth::Basic { user, password } => {
                (AuthKind::Basic, user.clone(), password.clone(), false)
            }
            Auth::ApiKey {
                name,
                value,
                in_query,
            } => (AuthKind::ApiKey, name.clone(), value.clone(), *in_query),
        };
        self.auth_kind = kind;
        self.in_query = in_query;
        self.auth_a
            .update(cx, |input, cx| input.set_value(a, window, cx));
        self.auth_b
            .update(cx, |input, cx| input.set_value(b, window, cx));
        self.section = if draft.body_kind != BodyKind::None {
            Section::Body
        } else if !draft.params.is_empty() {
            Section::Params
        } else {
            Section::Headers
        };
        cx.notify();
    }

    /// Reads the fields into the draft.
    fn collect(&mut self, cx: &mut Context<Self>) {
        self.draft.url = self.url.read(cx).value().to_string();
        self.draft.headers = self.headers.read(cx).pairs(cx);
        self.draft.form = self.form.read(cx).pairs(cx);
        self.draft.parts = self
            .parts
            .read(cx)
            .pairs(cx)
            .into_iter()
            .map(|pair| match pair.value.strip_prefix('@') {
                Some(path) => Part {
                    enabled: pair.enabled,
                    name: pair.key,
                    value: path.trim().to_owned(),
                    file: true,
                },
                None => Part {
                    enabled: pair.enabled,
                    name: pair.key,
                    value: pair.value,
                    file: false,
                },
            })
            .collect();
        self.draft.text = self.body.read(cx).editor().buffer().rope().to_string();
        self.draft.file = self.file.read(cx).value().to_string();
        let (a, b) = (
            self.auth_a.read(cx).value().to_string(),
            self.auth_b.read(cx).value().to_string(),
        );
        self.draft.auth = match self.auth_kind {
            AuthKind::None => Auth::None,
            AuthKind::Bearer => Auth::Bearer(a),
            AuthKind::Basic => Auth::Basic {
                user: a,
                password: b,
            },
            AuthKind::ApiKey => Auth::ApiKey {
                name: a,
                value: b,
                in_query: self.in_query,
            },
        };
    }

    /// The request the fields describe, as it is before its variables are filled in.
    pub(crate) fn request(&mut self, cx: &mut Context<Self>) -> Request {
        self.collect(cx);
        self.draft.to_request()
    }

    /// The variables a request of this tab is sent with: the environment's, the tab's own, and
    /// those of the file it came from, which win.
    fn variables_now(&self, cx: &vireo_ui::gpui::App) -> Variables {
        let hub = self.hub.read(cx);
        let mut variables = Variables::default();
        variables.extend(hub.environments.variables(hub.environment.as_deref()));
        variables.extend(
            self.variables
                .read(cx)
                .pairs(cx)
                .into_iter()
                .filter(|pair| pair.enabled && !pair.key.is_empty())
                .map(|pair| (pair.key, pair.value)),
        );
        if let Some(origin) = &self.origin {
            variables.extend(origin.variables.iter().cloned());
        }
        for (name, answer) in &hub.answers {
            variables.answer(name.clone(), answer.clone());
        }
        variables
    }

    // ---- cURL ------------------------------------------------------------------------------

    /// Puts the request, with its variables filled in, on the clipboard as a cURL command.
    pub(crate) fn copy_curl(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let request = self.request(cx);
        let variables = self.variables_now(cx);
        let (filled, _) = vireo_chirp::fill(&request, &variables, &mut Dynamic::new());
        cx.write_to_clipboard(ClipboardItem::new_string(curl::to_curl(&filled)));
        window.push_notification(
            Toast::success("The command is on the clipboard").title("Copied as cURL"),
            cx,
        );
    }

    /// Reads a cURL command in place of the request.
    pub(crate) fn import_curl(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match curl::from_curl(command) {
            Ok(imported) => {
                self.load(&imported.request, None, None, window, cx);
                if !imported.ignored.is_empty() {
                    window.push_notification(
                        Toast::warning(format!("Left out: {}", imported.ignored.join(", ")))
                            .title("Some options of the command are not used"),
                        cx,
                    );
                }
            }
            Err(error) => window.push_notification(
                Toast::error(error.to_string()).title("That is not a cURL command"),
                cx,
            ),
        }
    }

    /// Reads the cURL command on the clipboard.
    pub(crate) fn paste_curl(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        match text {
            Some(text) if text.trim_start().starts_with("curl") => {
                self.import_curl(&text, window, cx);
            }
            _ => window.push_notification(
                Toast::info("Copy a command that starts with curl, then try again")
                    .title("There is no cURL command on the clipboard"),
                cx,
            ),
        }
    }

    // ---- Sending ---------------------------------------------------------------------------

    /// Sends the request, when none is on its way.
    pub(crate) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending.is_some() {
            return;
        }
        let request = self.request(cx);
        if request.url.trim().is_empty() {
            self.focus_address(window, cx);
            return;
        }
        let variables = self.variables_now(cx);
        let (session, options, environment, directory) = {
            let hub = self.hub.read(cx);
            (
                hub.session.clone(),
                hub.options.clone(),
                hub.environment.clone(),
                self.origin
                    .as_ref()
                    .and_then(|origin| origin.file.parent().map(std::path::Path::to_path_buf))
                    .or_else(|| hub.root.clone()),
            )
        };
        let mut dynamic = Dynamic::new();
        let prepared = prepare(
            &request,
            &mut PrepareContext {
                variables: &variables,
                dynamic: &mut dynamic,
                directory: directory.as_deref(),
            },
        );
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.phase = Phase::Failed(error.to_string());
                self.reply = Reply::Body;
                cx.notify();
                return;
            }
        };
        self.unresolved.clone_from(&prepared.unresolved);
        self.generation += 1;
        let generation = self.generation;
        let (sender, mut receiver) = mpsc::unbounded();
        let cancel = spawn(session, prepared, options, move |event| {
            let _ = sender.unbounded_send(event);
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = receiver.next().await {
                let done = matches!(event, Event::Done(_));
                if this
                    .update_in(cx, |this, window, cx| {
                        this.engine_event(
                            generation,
                            &request,
                            environment.clone(),
                            event,
                            window,
                            cx,
                        );
                    })
                    .is_err()
                    || done
                {
                    break;
                }
            }
        });
        self.sending = Some(Sending {
            cancel,
            _task: task,
        });
        self.phase = Phase::Sending;
        self.stream.clear();
        self.parser = EventParser::default();
        self.reply = Reply::Body;
        self.ran(Some(RunState::Running), cx);
        cx.notify();
    }

    /// Stops the request that is on its way.
    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        let Some(sending) = self.sending.take() else {
            return;
        };
        sending.cancel.cancel();
        // The engine may be waiting on the network, which it cannot be told to leave; what it
        // brings back is not wanted.
        self.generation += 1;
        if let Phase::Streaming { open, .. } = &mut self.phase {
            *open = false;
        } else {
            self.phase = Phase::Failed(SendError::Cancelled.to_string());
        }
        self.ran(None, cx);
        cx.notify();
    }

    fn ran(&self, state: Option<RunState>, cx: &mut Context<Self>) {
        if let Some(origin) = &self.origin {
            cx.emit(ChirpEvent::Ran {
                file: origin.file.clone(),
                key: origin.key.clone(),
                state,
            });
        }
    }

    fn engine_event(
        &mut self,
        generation: u64,
        request: &Request,
        environment: Option<String>,
        event: Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if generation != self.generation {
            return;
        }
        match event {
            Event::Head(head) => {
                if head.is_event_stream() {
                    self.phase = Phase::Streaming { head, open: true };
                    self.reply = Reply::Body;
                    cx.notify();
                }
            }
            Event::Chunk(chunk) => {
                for event in self.parser.push(&chunk) {
                    self.stream.push(Streamed {
                        name: event.name,
                        data: event.data,
                    });
                }
                if self.stream.len() > 2000 {
                    self.stream.drain(..self.stream.len() - 2000);
                }
                cx.notify();
            }
            Event::Done(result) => {
                self.sending = None;
                self.finish(request, environment, result, window, cx);
            }
        }
    }

    fn finish(
        &mut self,
        request: &Request,
        environment: Option<String>,
        result: Result<Response, SendError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut item = Item {
            at: now(),
            request: request.clone(),
            environment,
            status: None,
            elapsed_ms: 0,
            size: 0,
            error: None,
        };
        let state = match result {
            Ok(response) => {
                item.status = Some(response.head.status);
                item.elapsed_ms = u64::try_from(response.elapsed.as_millis()).unwrap_or(u64::MAX);
                item.size = response.body.len() as u64;
                let good = !matches!(
                    Outcome::of(response.head.status),
                    Outcome::ClientError | Outcome::ServerError
                );
                self.remember_named(&response, cx);
                self.show(response, window, cx);
                if good {
                    RunState::Passed
                } else {
                    RunState::Failed
                }
            }
            Err(error) => {
                item.error = Some(error.to_string());
                self.phase = Phase::Failed(error.to_string());
                RunState::Failed
            }
        };
        self.hub.update(cx, |hub, cx| hub.record(item, cx));
        self.ran(Some(state), cx);
        cx.notify();
    }

    /// Keeps the answer of a named request, for the requests that refer to it.
    fn remember_named(&self, response: &Response, cx: &mut Context<Self>) {
        let Some(name) = self.origin.as_ref().and_then(|origin| origin.name.clone()) else {
            return;
        };
        let answer = Named {
            status: response.head.status,
            headers: response
                .head
                .headers
                .iter()
                .map(|header| (header.name.clone(), header.value.clone()))
                .collect(),
            body: String::from_utf8_lossy(&response.body).into_owned(),
        };
        self.hub.update(cx, |hub, _| {
            hub.answers.insert(name, answer);
        });
    }

    /// Takes the answer apart and shows it, laying the body out in the background.
    fn show(&mut self, response: Response, window: &mut Window, cx: &mut Context<Self>) {
        let media = response.head.media_type();
        let kind = view::kind(response.head.header("content-type"), &response.body);
        let big = response.body.len() > SHOWN_LIMIT;
        let text = (!big && matches!(kind, Kind::Json | Kind::Xml | Kind::Html | Kind::Text))
            .then(|| view::text(&response.body))
            .flatten();
        let image = (kind == Kind::Image)
            .then(|| image_format(&response.body))
            .flatten()
            .map(|format| Arc::new(Image::from_bytes(format, response.body.clone())));
        let layout = text.is_some()
            && !big
            && response.body.len() <= PRETTY_LIMIT
            && matches!(kind, Kind::Json | Kind::Xml | Kind::Html);
        self.mode = match kind {
            Kind::Image if image.is_some() => Mode::Preview,
            Kind::Json | Kind::Xml | Kind::Html if layout => Mode::Pretty,
            _ => Mode::Raw,
        };
        let generation = self.generation;
        let raw = text.clone();
        self.phase = Phase::Done(Box::new(Answer {
            response,
            kind,
            text,
            pretty: None,
            pretty_view: None,
            raw_view: None,
            image,
            forced: false,
            formatting: layout,
        }));
        if layout {
            let source = raw.unwrap_or_default();
            cx.spawn_in(window, async move |this, cx| {
                let shown = cx
                    .background_spawn(
                        async move { pretty::pretty(kind, media.as_deref(), &source) },
                    )
                    .await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.pretty_ready(generation, shown, window, cx);
                });
            })
            .detach();
        } else {
            self.ensure_view(window, cx);
        }
    }

    fn pretty_ready(
        &mut self,
        generation: u64,
        shown: Shown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if generation != self.generation {
            return;
        }
        if let Phase::Done(answer) = &mut self.phase {
            answer.pretty = Some(shown);
            answer.formatting = false;
        }
        self.ensure_view(window, cx);
        cx.notify();
    }

    /// Makes the editor that shows the body in the mode chosen, when there is not one yet.
    pub(super) fn ensure_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = self.mode;
        let Phase::Done(answer) = &mut self.phase else {
            return;
        };
        if answer.too_large() {
            return;
        }
        let media = answer.response.head.media_type();
        let language = pretty::language_of(answer.kind, media.as_deref());
        let (text, language, slot) = match mode {
            Mode::Pretty => match &answer.pretty {
                Some(shown) => (shown.text.clone(), shown.language, &mut answer.pretty_view),
                None => return,
            },
            Mode::Raw => {
                let body = &answer.response.body;
                let slice = &body[..body.len().min(SHOWN_LIMIT)];
                let Some(text) = answer.text.clone().or_else(|| view::text(slice)) else {
                    return;
                };
                (text, language, &mut answer.raw_view)
            }
            Mode::Preview => return,
        };
        if slot.is_some() {
            return;
        }
        *slot = Some(editor(&text, language, true, window, cx));
    }

    /// Shows the body in `mode`.
    pub(super) fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = mode;
        self.ensure_view(window, cx);
        cx.notify();
    }

    /// Shows a body that is over the limit, as far as the limit goes.
    pub(super) fn show_anyway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Phase::Done(answer) = &mut self.phase {
            answer.forced = true;
            let body = &answer.response.body;
            answer.text = view::text(&body[..body.len().min(SHOWN_LIMIT)]);
        }
        self.mode = Mode::Raw;
        self.ensure_view(window, cx);
        cx.notify();
    }

    // ---- The answer on its way out ---------------------------------------------------------

    /// Puts the body of the answer on the clipboard, as it is shown.
    pub(super) fn copy_body(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Phase::Done(answer) = &self.phase else {
            return;
        };
        let text = match (self.mode, &answer.pretty) {
            (Mode::Pretty, Some(shown)) => Some(shown.text.clone()),
            _ => view::text(&answer.response.body),
        };
        match text {
            Some(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                window.push_notification(
                    Toast::success("The body is on the clipboard").title("Copied"),
                    cx,
                );
            }
            None => window.push_notification(
                Toast::info("The body is not text. Save it to a file instead.")
                    .title("Nothing to copy"),
                cx,
            ),
        }
    }

    /// Asks where to put the body, and writes it there.
    pub(super) fn save_body(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Phase::Done(answer) = &self.phase else {
            return;
        };
        let name = view::save_name(&answer.response.head);
        let bytes = answer.response.body.clone();
        let directory = self
            .hub
            .read(cx)
            .root
            .clone()
            .or_else(std::env::home_dir)
            .unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&directory, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let written = cx
                .background_spawn({
                    let path = path.clone();
                    async move { std::fs::write(&path, bytes) }
                })
                .await;
            let _ = this.update_in(cx, |_, window, cx| {
                let toast = match written {
                    Ok(()) => Toast::file(&path).title("Saved"),
                    Err(error) => Toast::error(error.to_string()).title("The body was not saved"),
                };
                window.push_notification(toast, cx);
            });
        })
        .detach();
    }

    /// Puts the header list of the answer on the clipboard.
    pub(super) fn copy_headers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Phase::Done(answer) = &self.phase else {
            return;
        };
        let text: String =
            answer
                .response
                .head
                .headers
                .iter()
                .fold(String::new(), |mut text, header| {
                    let _ = writeln!(text, "{}: {}", header.name, header.value);
                    text
                });
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        window.push_notification(
            Toast::success("The headers are on the clipboard").title("Copied"),
            cx,
        );
    }

    // ---- Other things the tab does ---------------------------------------------------------

    pub(crate) fn focus_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.url.focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Asks the window to save the request in a collection.
    pub(crate) fn save(&mut self, cx: &mut Context<Self>) {
        let request = self.request(cx);
        cx.emit(ChirpEvent::Save {
            request,
            from: self.saved_as.clone(),
        });
    }

    /// Notes where the request is saved, so that saving again writes to the same place.
    pub(crate) fn saved(&mut self, collection: String, title: String, cx: &mut Context<Self>) {
        self.title = Some(title.clone());
        self.saved_as = Some((collection, title));
        cx.notify();
    }

    /// Chooses the section of the request that shows.
    pub(super) fn step_section(&mut self, forward: bool, cx: &mut Context<Self>) {
        let at = Section::ALL
            .iter()
            .position(|section| *section == self.section)
            .unwrap_or(0);
        let count = Section::ALL.len();
        self.section = Section::ALL[if forward {
            (at + 1) % count
        } else {
            (at + count - 1) % count
        }];
        cx.notify();
    }
}

/// The format of a picture, from its first bytes.
fn image_format(bytes: &[u8]) -> Option<ImageFormat> {
    match view::image_extension(bytes)? {
        "png" => Some(ImageFormat::Png),
        "jpg" => Some(ImageFormat::Jpeg),
        "gif" => Some(ImageFormat::Gif),
        "webp" => Some(ImageFormat::Webp),
        "bmp" => Some(ImageFormat::Bmp),
        _ => None,
    }
}

impl Render for ChirpView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let rail = self.rail_open.then(|| self.render_rail(cx));
        let main = vireo_ui::gpui::component::v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(self.render_bar(cx))
            .child(
                div()
                    .flex_none()
                    .h(relative(0.42))
                    .min_h(px(150.0))
                    .child(self.render_request(cx)),
            )
            .child(div().flex_none().h(px(1.0)).w_full().bg(theme.border))
            .child(div().flex_1().min_h_0().child(self.render_response(cx)));
        vireo_ui::gpui::component::h_flex()
            .id("chirp")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .text_size(vireo_ui::zoom::zoomed(13.0))
            .on_action(cx.listener(|this, _: &SendRequest, window, cx| this.send(window, cx)))
            .on_action(cx.listener(|this, _: &StopRequest, _, cx| this.cancel(cx)))
            .on_action(
                cx.listener(|this, _: &FocusAddress, window, cx| this.focus_address(window, cx)),
            )
            .on_action(cx.listener(|this, _: &NextSection, _, cx| this.step_section(true, cx)))
            .on_action(cx.listener(|this, _: &PreviousSection, _, cx| this.step_section(false, cx)))
            .on_action(cx.listener(|this, _: &Save, _, cx| this.save(cx)))
            .on_action(
                cx.listener(|this, _: &CopyRequestAsCurl, window, cx| this.copy_curl(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ImportRequestFromCurl, window, cx| {
                this.paste_curl(window, cx);
            }))
            .children(rail)
            .child(main)
    }
}
