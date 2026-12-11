//! The form that adds a connection or changes one, as a card over the window.
//!
//! It is the confirmation card of the interface with fields in it, so it looks and answers as
//! that one does: [`ask`] opens it and resolves with what was filled in, or with nothing when it
//! was cancelled. The fields are in three sections (the machine, how to sign in, the folder to
//! open) and a fourth that is folded away until it is wanted; a switch in the heading shows the
//! same connection as JSON text instead, which reads and writes the same fields. Every field is
//! checked as a whole by [`vireo_remote::Draft`] when the form is saved or tried, and what is
//! wrong is said under the field once it was looked at. Trying a connection runs a real sign-in
//! with what is filled in, and says what works.
//!
//! Passwords and passphrases are never in the JSON text and never leave the keychain except to
//! be typed into a masked field, see [`vireo_remote::KEPT_IN_KEYCHAIN`].

use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use futures::channel::{mpsc, oneshot};
use futures::future::BoxFuture;
use futures::{FutureExt as _, StreamExt as _};
use vireo_editor_core::{Buffer, Editor};
use vireo_editor_view::actions::CollapseSelections;
use vireo_editor_view::{Appearance, EditorEvent, EditorView, LineNumbers};
use vireo_remote::{
    AuthChoice, ConnectOptions, Connection, ConnectionKind, Draft, Field, FolderCheck, JsonProblem,
    JsonSecrets, PasswordAnswer, Problem, Programs, Prompts, Report, SavedAnswers, Secret, Tint,
};
use vireo_ui::form::{
    Button, ButtonKind, CheckField, FieldSize, IconButton, Segment, SegmentedControl, TextArea,
    TextField,
};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState, TextareaState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, WindowExt as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, div, px,
};
use vireo_ui::loading::Spinner;
use vireo_ui::popup_scrollbar;
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;

use crate::card::{self, Answer, INSET, finding};
use crate::connections;
use crate::remote_panel::tint_color;
use crate::secret_field;
use zeroize::Zeroizing;

/// Width of the card.
const WIDTH: f32 = 580.0;

/// Height from which the body of the card scrolls.
const BODY_MAX_HEIGHT: f32 = 600.0;

/// What the card takes besides its body: the heading, the buttons and the room above and below.
const CHROME_HEIGHT: f32 = 170.0;

/// Width of the column the labels are set in, so that every field starts at the same place.
const LABEL_WIDTH: f32 = 84.0;

/// Width of the field of the port.
const PORT_WIDTH: f32 = 76.0;

/// Side of a color to pick.
const TINT_SIDE: f32 = 18.0;

/// How many lines of text the JSON editor shows at a time.
const JSON_ROWS: f32 = 16.0;

/// The most lines of what is wrong with the JSON text that are listed.
const JSON_PROBLEMS_SHOWN: usize = 4;

/// What the form is opened with.
pub(crate) struct Form {
    /// The connection being changed; `None` for a new one.
    pub connection: Option<Connection>,
    /// Every connection that is saved, whose names a new one must not take.
    pub saved: Vec<Connection>,
    /// The groups in use, offered under the group field.
    pub groups: Vec<String>,
    /// The user a new connection signs in as, which is the one signed in to this computer.
    pub user: String,
}

/// What was filled in.
pub(crate) struct Outcome {
    /// The connection the form describes.
    pub connection: Connection,
    /// The password typed, to be kept in the keychain.
    pub password: Option<Zeroizing<String>>,
    /// The key passphrase typed, to be kept in the keychain.
    pub passphrase: Option<Zeroizing<String>>,
}

/// Opens the form over the window.
pub(crate) fn ask(window: &mut Window, cx: &mut App, form: Form) -> Task<Option<Outcome>> {
    let (answer, receiver) = Answer::channel();
    let editing = form.connection.is_some();
    let body = cx.new(|cx| Body::new(form, answer.clone(), window, cx));
    let accept = {
        let body = body.clone();
        move |window: &mut Window, cx: &mut App| {
            body.update(cx, |body, cx| body.save(window, cx));
        }
    };
    let cancel = {
        let body = body.clone();
        move |window: &mut Window, cx: &mut App| {
            body.update(cx, |body, cx| body.dismiss(window, cx))
        }
    };
    card::open(window, cx, WIDTH, &body, accept, cancel);
    if !editing {
        let first = body.read(cx).name.focus_handle(cx);
        window.defer(cx, move |window, cx| window.focus(&first, cx));
    }
    cx.spawn(async move |_| receiver.await.unwrap_or(None))
}

/// A question a test asked, which the card puts to the person.
struct Asked {
    host: String,
    port: u16,
    algorithm: String,
    fingerprint: String,
    changed: bool,
    reply: oneshot::Sender<bool>,
}

/// Answers what a test asks from what is typed in the form, and passes the question of a host
/// key on to the card.
struct FormPrompts {
    asks: mpsc::UnboundedSender<Asked>,
    /// The machine being tried. What is typed is for it and for no jump host on the way.
    connection: Connection,
    password: Option<Zeroizing<String>>,
    passphrase: Option<Zeroizing<String>>,
}

impl Prompts for FormPrompts {
    fn confirm_host_key(
        &self,
        host: &str,
        port: u16,
        algorithm: &str,
        fingerprint_sha256: &str,
        changed: bool,
    ) -> BoxFuture<'static, bool> {
        let (reply, answer) = oneshot::channel();
        let _ = self.asks.unbounded_send(Asked {
            host: host.to_owned(),
            port,
            algorithm: algorithm.to_owned(),
            fingerprint: fingerprint_sha256.to_owned(),
            changed,
            reply,
        });
        async move { answer.await.unwrap_or(false) }.boxed()
    }

    fn passphrase(&self, _: &Path) -> BoxFuture<'static, Option<Zeroizing<String>>> {
        let answer = self.passphrase.clone();
        async move { answer }.boxed()
    }

    fn password(&self, user: &str, host: &str) -> BoxFuture<'static, Option<PasswordAnswer>> {
        let answer = self
            .password
            .clone()
            .filter(|_| self.connection.is_reached_as(user, host))
            .map(|password| PasswordAnswer {
                password,
                remember: false,
            });
        async move { answer }.boxed()
    }
}

/// How a try of the connection stands.
enum Test {
    Idle,
    Running,
    Done(Box<Result<Report, String>>),
}

/// How the connection is shown: as fields, or as JSON text.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Form,
    Json,
}

/// The card: the fields, what is wrong with them, and the test.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a separate thing the card remembers of the person"
)]
struct Body {
    original: Option<Connection>,
    saved: Vec<Connection>,
    groups: Vec<String>,
    answer: Rc<Answer<Outcome>>,
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    key_file: Entity<InputState>,
    passphrase: Entity<InputState>,
    password: Entity<InputState>,
    jump_hosts: Entity<InputState>,
    folder: Entity<InputState>,
    group: Entity<InputState>,
    notes: Entity<TextareaState>,
    /// The connection as JSON text in an editor that colors it, which holds what the fields held
    /// when it was opened and what has been typed since. Empty while the fields are shown. It is
    /// made again whenever its text is set, so that nothing is left in its undo history that the
    /// text no longer says, such as a secret that was taken out of it.
    json: Entity<EditorView>,
    /// Looks at the JSON text again as it changes.
    json_watch: Subscription,
    mode: Mode,
    kind: ConnectionKind,
    auth: AuthChoice,
    tint: Option<Tint>,
    favorite: bool,
    /// Whether the section of the less common fields is open.
    advanced: bool,
    /// Whether the secrets are shown in clear while they are typed.
    reveal: bool,
    /// Whether the keychain already holds a password, or a passphrase, of this connection.
    kept: (bool, bool),
    /// Everything that is wrong with the fields now, of which those that were looked at show.
    problems: Vec<Problem>,
    /// The fields the person has been through, which say what is wrong with them.
    touched: HashSet<Field>,
    /// Whether the person tried to save or to test, after which every field says.
    submitted: bool,
    /// What is wrong with the JSON text as text.
    json_problems: Vec<JsonProblem>,
    /// Whether the JSON text holds a secret that is to move to the keychain.
    json_secret: bool,
    test: Test,
    question: Option<Asked>,
    running: Option<Task<()>>,
    asking: Option<Task<()>>,
    scroll: ScrollHandle,
}

fn field(
    window: &mut Window,
    cx: &mut Context<Body>,
    placeholder: &'static str,
    value: &str,
    masked: bool,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut state = InputState::new(window, cx)
            .placeholder(placeholder)
            .masked(masked);
        state.set_value(value.to_owned(), window, cx);
        state
    })
}

/// Puts `text` in `input`.
fn put(input: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut App) {
    input.update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
}

/// What a field is called where its problem is told apart from the others.
fn field_name(field: Field) -> &'static str {
    match field {
        Field::Name => "Name",
        Field::Host => "Host",
        Field::Port => "Port",
        Field::User => "User",
        Field::KeyFile => "Key file",
        Field::JumpHosts => "Jump hosts",
        Field::Folder => "Folder",
        Field::Group => "Group",
    }
}

impl Body {
    fn new(
        form: Form,
        answer: Rc<Answer<Outcome>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = form
            .connection
            .as_ref()
            .map_or_else(|| Draft::new(&form.user), Draft::of);
        let id = form
            .connection
            .as_ref()
            .map(|connection| connection.id.clone())
            .filter(|id| !id.is_empty());
        let notes = cx.new(|cx| {
            let mut state =
                TextareaState::new(window, cx).placeholder("Anything worth remembering");
            state.set_value(draft.notes.clone(), window, cx);
            state
        });
        let (json, json_watch) = Self::json_editor("", window, cx);
        let advanced = !draft.jump_hosts.is_empty()
            || !draft.group.is_empty()
            || !draft.notes.is_empty()
            || draft.tint.is_some()
            || draft.favorite;
        let body = Self {
            name: field(
                window,
                cx,
                "A name to find it by, such as Build server",
                &draft.name,
                false,
            ),
            host: field(
                window,
                cx,
                "build.example.com or 10.0.0.5",
                &draft.host,
                false,
            ),
            port: field(window, cx, "22", &draft.port, false),
            user: field(window, cx, "Login name", &draft.user, false),
            key_file: field(
                window,
                cx,
                "Path to the private key",
                &draft.key_file,
                false,
            ),
            passphrase: secret_field::new("Passphrase, if the key has one", window, cx),
            password: secret_field::new("Password", window, cx),
            jump_hosts: field(
                window,
                cx,
                "bastion, or user@gate:2222, separated by commas",
                &draft.jump_hosts,
                false,
            ),
            folder: field(
                window,
                cx,
                "The home folder, or a path such as /srv/app",
                &draft.folder,
                false,
            ),
            group: field(window, cx, "No group", &draft.group, false),
            notes,
            json,
            json_watch,
            mode: Mode::Form,
            kind: draft.kind,
            auth: draft.auth,
            tint: draft.tint,
            favorite: draft.favorite,
            advanced,
            reveal: false,
            kept: (false, false),
            original: form.connection,
            saved: form.saved,
            groups: form.groups,
            answer,
            problems: Vec::new(),
            touched: HashSet::new(),
            submitted: false,
            json_problems: Vec::new(),
            json_secret: false,
            test: Test::Idle,
            question: None,
            running: None,
            asking: None,
            scroll: ScrollHandle::new(),
        };
        body.watch(window, cx);
        if let Some(id) = id {
            Self::look_in_keychain(id, cx);
        }
        body
    }

    /// Has the form look at its fields again as they change, and note which ones the person
    /// has been through, for as long as the card is there.
    fn watch(&self, window: &mut Window, cx: &mut Context<Self>) {
        let inputs = [
            (Field::Name, &self.name),
            (Field::Host, &self.host),
            (Field::Port, &self.port),
            (Field::User, &self.user),
            (Field::KeyFile, &self.key_file),
            (Field::JumpHosts, &self.jump_hosts),
            (Field::Folder, &self.folder),
            (Field::Group, &self.group),
        ];
        for (field, input) in inputs {
            cx.subscribe_in(
                input,
                window,
                move |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Blur => {
                        this.touched.insert(field);
                        this.recheck(cx);
                    }
                    InputEvent::Change => this.recheck(cx),
                    _ => {}
                },
            )
            .detach();
        }
    }

    /// An editor over `text` that colors it as JSON, and the subscription that has the card look
    /// at the text again as it changes.
    fn json_editor(
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<EditorView>, Subscription) {
        let editor = cx.new(|cx| {
            let mut view = EditorView::new(Editor::new(Buffer::new(text)), window, cx);
            view.set_appearance(
                Appearance {
                    line_numbers: LineNumbers::On,
                    folding: false,
                    minimap: false,
                    sticky_scroll: false,
                    run_buttons: false,
                    lightbulb: false,
                    completion_docs: false,
                    mouse_wheel_zoom: false,
                    ..Appearance::default()
                },
                window,
                cx,
            );
            if let Some(language) = vireo_editor_view::languages(cx).by_name("json") {
                view.set_language(Some(language), cx);
            }
            view
        });
        let watch = cx.subscribe_in(&editor, window, |this, _, event: &EditorEvent, _, cx| {
            if matches!(event, EditorEvent::Changed) {
                this.recheck_json(cx);
            }
        });
        (editor, watch)
    }

    /// The JSON text as it is now.
    fn json_text(&self, cx: &App) -> String {
        self.json.read(cx).editor().buffer().rope().to_string()
    }

    /// Replaces the JSON text with `text`, in an editor of its own that holds no history.
    fn set_json(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        (self.json, self.json_watch) = Self::json_editor(text, window, cx);
    }

    /// The id of the saved connection being changed; none for a new one, even when it starts
    /// from a host of the SSH config.
    fn saved_id(&self) -> Option<&str> {
        self.original
            .as_ref()
            .map(|original| original.id.as_str())
            .filter(|id| !id.is_empty())
    }

    /// Finds out which secrets the keychain holds, without holding up the card.
    fn look_in_keychain(id: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let kept = cx
                .background_spawn(async move {
                    let vault = connections::vault();
                    (
                        vault.has(&id, Secret::Password),
                        vault.has(&id, Secret::Passphrase),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.kept = kept;
                cx.notify();
            });
        })
        .detach();
    }

    fn text(input: &Entity<InputState>, cx: &App) -> String {
        input.read(cx).value().to_string()
    }

    /// What is in the fields, as a draft.
    fn draft(&self, cx: &App) -> Draft {
        Draft {
            original: self.original.clone(),
            name: Self::text(&self.name, cx),
            kind: self.kind,
            host: Self::text(&self.host, cx),
            port: Self::text(&self.port, cx),
            user: Self::text(&self.user, cx),
            auth: self.auth,
            key_file: Self::text(&self.key_file, cx),
            jump_hosts: Self::text(&self.jump_hosts, cx),
            folder: Self::text(&self.folder, cx),
            group: Self::text(&self.group, cx),
            tint: self.tint,
            favorite: self.favorite,
            notes: self.notes.read(cx).value().to_string(),
        }
    }

    /// Fills the fields from `draft`.
    fn fill(&mut self, draft: &Draft, window: &mut Window, cx: &mut Context<Self>) {
        put(&self.name, &draft.name, window, cx);
        put(&self.host, &draft.host, window, cx);
        put(&self.port, &draft.port, window, cx);
        put(&self.user, &draft.user, window, cx);
        put(&self.key_file, &draft.key_file, window, cx);
        put(&self.jump_hosts, &draft.jump_hosts, window, cx);
        put(&self.folder, &draft.folder, window, cx);
        put(&self.group, &draft.group, window, cx);
        self.notes.update(cx, |state, cx| {
            state.set_value(draft.notes.clone(), window, cx);
        });
        self.kind = draft.kind;
        self.auth = draft.auth;
        self.tint = draft.tint;
        self.favorite = draft.favorite;
        self.test = Test::Idle;
    }

    /// Looks at the fields again, so that what is wrong with them is up to date when it is shown.
    fn recheck(&mut self, cx: &mut Context<Self>) {
        if self.mode == Mode::Json {
            return;
        }
        self.problems = self.draft(cx).build(&self.saved).err().unwrap_or_default();
        cx.notify();
    }

    /// Looks at the JSON text again: whether it is a connection, and whether it carries a secret.
    fn recheck_json(&mut self, cx: &mut Context<Self>) {
        let text = self.json_text(cx);
        match self.draft(cx).from_json(&text) {
            Ok(read) => {
                self.json_problems.clear();
                self.json_secret = read.secrets.any();
                self.problems = read.draft.build(&self.saved).err().unwrap_or_default();
            }
            Err(problems) => {
                self.json_problems = problems;
                self.json_secret = false;
            }
        }
        cx.notify();
    }

    /// Whether what is wrong with `field` is to be said: it was gone through, or the person
    /// tried to go on.
    fn problem_of(&self, field: Field) -> Option<SharedString> {
        if !self.submitted && !self.touched.contains(&field) {
            return None;
        }
        self.problems
            .iter()
            .find(|problem| problem.field == field)
            .map(|problem| SharedString::from(problem.message.clone()))
    }

    // --- Switching between the fields and the text ---------------------------

    /// Shows the connection as fields or as JSON text.
    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if mode == self.mode {
            return;
        }
        match mode {
            Mode::Json => {
                let text = self.draft(cx).to_json();
                self.set_json(&text, window, cx);
                window.focus(&self.json.focus_handle(cx), cx);
                self.mode = Mode::Json;
                self.json_problems.clear();
                self.json_secret = false;
                self.reveal = false;
                self.masked(window, cx);
            }
            Mode::Form => {
                if !self.take_json(window, cx) {
                    return;
                }
            }
        }
        cx.notify();
    }

    /// Takes what the JSON text says into the fields and goes back to showing them. A secret in
    /// the text goes into its masked field and is no longer in the text, which is emptied. When
    /// the text is no connection, says why and stays.
    fn take_json(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let text = self.json_text(cx);
        let read = match self.draft(cx).from_json(&text) {
            Ok(read) => read,
            Err(problems) => {
                self.json_problems = problems;
                cx.notify();
                return false;
            }
        };
        self.fill(&read.draft, window, cx);
        self.put_secrets(&read.secrets, window, cx);
        self.set_json("", window, cx);
        self.json_problems.clear();
        self.json_secret = false;
        self.mode = Mode::Form;
        self.advanced |= !read.draft.jump_hosts.is_empty()
            || !read.draft.group.is_empty()
            || read.draft.tint.is_some()
            || read.draft.favorite
            || !read.draft.notes.is_empty();
        self.recheck(cx);
        true
    }

    /// Makes the fields what the JSON text says before something is done with the connection,
    /// when the text is what is shown. A secret that the text held is put in its masked field
    /// and taken out of the text, so that it is nowhere but where it is to be kept from.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.mode == Mode::Form {
            return true;
        }
        let text = self.json_text(cx);
        let read = match self.draft(cx).from_json(&text) {
            Ok(read) => read,
            Err(problems) => {
                self.json_problems = problems;
                cx.notify();
                return false;
            }
        };
        let had_secret = read.secrets.any();
        self.fill(&read.draft, window, cx);
        self.put_secrets(&read.secrets, window, cx);
        if had_secret {
            let text = read.draft.to_json();
            self.set_json(&text, window, cx);
            self.json_secret = false;
        }
        self.json_problems.clear();
        self.problems = read.draft.build(&self.saved).err().unwrap_or_default();
        true
    }

    /// Puts the secrets the JSON text held in their masked fields.
    fn put_secrets(&self, secrets: &JsonSecrets, window: &mut Window, cx: &mut App) {
        if let Some(password) = &secrets.password {
            put(&self.password, password, window, cx);
        }
        if let Some(passphrase) = &secrets.passphrase {
            put(&self.passphrase, passphrase, window, cx);
        }
    }

    /// Hides the secrets, or shows them, as `reveal` says.
    fn masked(&self, window: &mut Window, cx: &mut App) {
        for input in [&self.password, &self.passphrase] {
            input.update(cx, |state, cx| state.set_masked(!self.reveal, window, cx));
        }
    }

    /// The connection that is filled in, or the problems shown under the fields.
    fn validated(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Connection> {
        if !self.settle(window, cx) {
            return None;
        }
        self.submitted = true;
        match self.draft(cx).build(&self.saved) {
            Ok(connection) => {
                self.problems.clear();
                cx.notify();
                Some(connection)
            }
            Err(problems) => {
                // What is wrong in the folded section is not to be hidden.
                self.advanced |= problems
                    .iter()
                    .any(|problem| matches!(problem.field, Field::JumpHosts | Field::Group));
                self.problems = problems;
                cx.notify();
                None
            }
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.validated(window, cx) else {
            return;
        };
        let outcome = Outcome {
            password: (self.auth == AuthChoice::Password)
                .then(|| secret_field::typed_or_none(&self.password, cx))
                .flatten(),
            passphrase: (self.auth == AuthChoice::KeyFile)
                .then(|| secret_field::typed_or_none(&self.passphrase, cx))
                .flatten(),
            connection,
        };
        self.wipe(window, cx);
        if self.answer.send(Some(outcome)) {
            window.close_dialog(cx);
        }
    }

    /// Gives up: what was typed is forgotten, and the answer is nothing. Whether the card may
    /// close, which it may unless it answered already.
    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool {
        self.wipe(window, cx);
        self.answer.send(None)
    }

    fn cancel(&self, window: &mut Window, cx: &mut App) {
        if self.dismiss(window, cx) {
            window.close_dialog(cx);
        }
    }

    /// Forgets the password and the passphrase typed, and the JSON text, which may have held
    /// one.
    fn wipe(&self, window: &mut Window, cx: &mut App) {
        secret_field::wipe(&[&self.password, &self.passphrase], window, cx);
        self.json.update(cx, |view, cx| {
            let end = view.editor().buffer().len();
            view.select_range(0..end, window, cx);
            view.insert_text("", window, cx);
        });
    }

    fn pick_key_file(window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use This Key".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.key_file.update(cx, |input, cx| {
                    input.set_value(path.display().to_string(), window, cx);
                });
            });
        })
        .detach();
    }

    /// Signs in with what is filled in, and says what works.
    fn test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.validated(window, cx) else {
            return;
        };
        // Like saving, only what the chosen way of signing in uses is taken from the fields.
        let password = (self.auth == AuthChoice::Password)
            .then(|| secret_field::typed_or_none(&self.password, cx))
            .flatten();
        let passphrase = (self.auth == AuthChoice::KeyFile)
            .then(|| secret_field::typed_or_none(&self.passphrase, cx))
            .flatten();
        let (asks, mut asked) = mpsc::unbounded();
        let typed = password.is_some() || passphrase.is_some();
        let form = Arc::new(FormPrompts {
            asks,
            connection: connection.clone(),
            password,
            passphrase,
        });
        // What the keychain holds answers before the person is asked, unless something was typed.
        let prompts: Arc<dyn Prompts> = match (self.saved_id(), typed) {
            (Some(_), false) => {
                Arc::new(SavedAnswers::new(form, connections::vault(), &connection))
            }
            _ => form,
        };
        let check = vireo_remote::check(connection, prompts, ConnectOptions::default(), None);
        self.test = Test::Running;
        self.question = None;
        self.scroll.scroll_to_bottom();
        self.asking = Some(cx.spawn(async move |this, cx| {
            while let Some(question) = asked.next().await {
                if this
                    .update(cx, |this, cx| {
                        this.question = Some(question);
                        this.scroll.scroll_to_bottom();
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
        self.running = Some(cx.spawn(async move |this, cx| {
            let result = check.await.map_err(|error| vireo_remote::explain(&error));
            let _ = this.update(cx, |this, cx| {
                this.test = Test::Done(Box::new(result));
                this.question = None;
                this.asking = None;
                this.running = None;
                // What came of it is under the button, which may be out of view.
                this.scroll.scroll_to_bottom();
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Gives up a test that is on its way: the attempt is abandoned, a question about a host key
    /// is declined, and the card is as it was before.
    fn stop_test(&mut self, cx: &mut Context<Self>) {
        self.running = None;
        self.asking = None;
        if let Some(question) = self.question.take() {
            let _ = question.reply.send(false);
        }
        self.test = Test::Idle;
        cx.notify();
    }

    fn answer(&mut self, trust: bool, cx: &mut Context<Self>) {
        if let Some(question) = self.question.take() {
            let _ = question.reply.send(trust);
        }
        cx.notify();
    }

    // --- Rendering ---------------------------------------------------------

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let (title, hint) = if self.saved_id().is_some() {
            ("Edit Connection", "Secrets stay in your system keychain.")
        } else {
            (
                "New Connection",
                "Saved for one click later. Secrets stay in your system keychain.",
            )
        };
        let theme = cx.theme().clone();
        let mode = SegmentedControl::new(
            "connection-mode",
            [
                Segment::new("Form"),
                Segment::new("JSON").icon(IconName::Braces),
            ],
        )
        .selected(usize::from(self.mode == Mode::Json))
        .size(FieldSize::Small)
        .on_select(cx.listener(|this, index: &usize, window, cx| {
            this.set_mode(
                if *index == 0 { Mode::Form } else { Mode::Json },
                window,
                cx,
            );
        }));
        h_flex()
            .px(zoomed(INSET))
            .pt(zoomed(INSET))
            .pb_3()
            .gap_3()
            .items_start()
            .justify_between()
            .child(
                v_flex()
                    .gap_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(zoomed(15.0))
                            .line_height(zoomed(22.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(zoomed(12.5))
                            .line_height(zoomed(18.0))
                            .text_color(theme.muted_foreground)
                            .child(hint),
                    ),
            )
            .child(div().flex_none().child(mode))
            .into_any_element()
    }

    /// A field with its label in the column the labels share.
    fn row(label: &'static str, field: impl IntoElement, cx: &App) -> AnyElement {
        h_flex()
            .items_start()
            .gap_3()
            .child(
                div()
                    .w(zoomed(LABEL_WIDTH))
                    .h(zoomed(FieldSize::Medium.height()))
                    .flex_none()
                    .flex()
                    .items_center()
                    .text_size(zoomed(12.5))
                    .text_color(cx.theme().muted_foreground)
                    .child(label),
            )
            .child(div().flex_1().min_w_0().child(field))
            .into_any_element()
    }

    /// A line of help under a field, in the column of the fields.
    fn note(text: impl Into<SharedString>, cx: &App) -> AnyElement {
        div()
            .pl(zoomed(LABEL_WIDTH + 12.0))
            .text_size(zoomed(12.0))
            .line_height(zoomed(17.0))
            .text_color(cx.theme().muted_foreground.opacity(0.9))
            .child(text.into())
            .into_any_element()
    }

    /// A titled group of rows.
    fn section(title: &'static str, rows: Vec<AnyElement>, cx: &App) -> AnyElement {
        v_flex()
            .gap_2p5()
            .child(
                div()
                    .text_size(zoomed(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().foreground.opacity(0.75))
                    .child(title.to_uppercase()),
            )
            .children(rows)
            .into_any_element()
    }

    fn text_field(
        &self,
        id: &'static str,
        input: &Entity<InputState>,
        field: Option<Field>,
    ) -> TextField {
        TextField::new(id, input)
            .size(FieldSize::Medium)
            .error(field.and_then(|field| self.problem_of(field)))
    }

    fn kind_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let selected = ConnectionKind::ALL
            .iter()
            .position(|kind| *kind == self.kind)
            .unwrap_or(0);
        let control = SegmentedControl::new(
            "connection-kind",
            ConnectionKind::ALL.map(|kind| Segment::new(kind.label())),
        )
        .selected(selected)
        .size(FieldSize::Medium)
        .on_select(cx.listener(|this, index: &usize, _, cx| {
            this.kind = ConnectionKind::ALL[(*index).min(ConnectionKind::ALL.len() - 1)];
            this.test = Test::Idle;
            cx.notify();
        }));
        let help = (self.kind == ConnectionKind::Sftp).then(|| Self::note(self.kind.summary(), cx));
        v_flex()
            .gap_1()
            .child(Self::row("Type", div().child(control), cx))
            .children(help)
            .into_any_element()
    }

    /// Host and port on one row, and what is wrong with either under it.
    fn address(&self, cx: &mut Context<Self>) -> AnyElement {
        let host = TextField::new("connection-host", &self.host)
            .size(FieldSize::Medium)
            .invalid(self.problem_of(Field::Host).is_some());
        let port = TextField::new("connection-port", &self.port)
            .size(FieldSize::Medium)
            .invalid(self.problem_of(Field::Port).is_some())
            .align_end(true);
        let fields = h_flex()
            .gap_2()
            .items_center()
            .child(div().flex_1().min_w_0().child(host))
            .child(
                div()
                    .text_size(zoomed(12.5))
                    .text_color(cx.theme().muted_foreground)
                    .child("Port"),
            )
            .child(div().w(zoomed(PORT_WIDTH)).flex_none().child(port));
        let wrong = self
            .problem_of(Field::Host)
            .or_else(|| self.problem_of(Field::Port));
        v_flex()
            .gap_1()
            .child(Self::row("Host", fields, cx))
            .children(wrong.map(|message| Self::problem_line(message, cx)))
            .into_any_element()
    }

    /// A line that says what is wrong with a field, in the column of the fields.
    fn problem_line(message: SharedString, cx: &App) -> AnyElement {
        div()
            .pl(zoomed(LABEL_WIDTH + 12.0))
            .text_size(zoomed(12.0))
            .line_height(zoomed(17.0))
            .text_color(cx.theme().danger)
            .child(message)
            .into_any_element()
    }

    /// The button that shows or hides what is typed in the secret fields.
    fn reveal_button(&self, cx: &mut Context<Self>) -> IconButton {
        IconButton::new(
            "connection-reveal",
            if self.reveal {
                IconName::EyeOff
            } else {
                IconName::Eye
            },
        )
        .inside(FieldSize::Medium)
        .tooltip(if self.reveal {
            "Hide what is typed"
        } else {
            "Show what is typed"
        })
        .on_click(cx.listener(|this, _, window, cx| {
            this.reveal = !this.reveal;
            this.masked(window, cx);
            cx.notify();
        }))
    }

    /// How a secret that may be in the keychain is said to be.
    fn secret_note(kept: bool, empty_means: &str, cx: &App) -> AnyElement {
        Self::note(
            if kept {
                "In your keychain. Type to replace it, or leave this empty to keep it.".to_owned()
            } else {
                format!("Goes to your keychain. Left empty, {empty_means}.")
            },
            cx,
        )
    }

    fn sign_in(&self, cx: &mut Context<Self>) -> AnyElement {
        let selected = AuthChoice::ALL
            .iter()
            .position(|auth| *auth == self.auth)
            .unwrap_or(0);
        let control = SegmentedControl::new(
            "connection-auth",
            AuthChoice::ALL.map(|auth| Segment::new(auth.label())),
        )
        .selected(selected)
        .size(FieldSize::Medium)
        .on_select(cx.listener(|this, index: &usize, _, cx| {
            this.auth = AuthChoice::ALL[(*index).min(AuthChoice::ALL.len() - 1)];
            this.test = Test::Idle;
            cx.notify();
        }));
        let mut rows = vec![Self::row("Method", div().child(control), cx)];
        match self.auth {
            AuthChoice::Agent => rows.push(Self::note(
                "The running SSH agent, then the default keys in ~/.ssh.",
                cx,
            )),
            AuthChoice::KeyFile => {
                let browse = Button::new("connection-browse", "Browse…")
                    .size(FieldSize::Medium)
                    .icon(IconName::FolderOpen)
                    .on_click(cx.listener(|_, _, window, cx| Self::pick_key_file(window, cx)));
                rows.push(Self::row(
                    "Key file",
                    h_flex()
                        .gap_2()
                        .items_start()
                        .child(div().flex_1().min_w_0().child(self.text_field(
                            "connection-key",
                            &self.key_file,
                            Some(Field::KeyFile),
                        )))
                        .child(browse),
                    cx,
                ));
                rows.push(Self::row(
                    "Passphrase",
                    TextField::new("connection-passphrase", &self.passphrase)
                        .size(FieldSize::Medium)
                        .trailing(self.reveal_button(cx)),
                    cx,
                ));
                rows.push(Self::secret_note(self.kept.1, "the key has none", cx));
            }
            AuthChoice::Password => {
                rows.push(Self::row(
                    "Password",
                    TextField::new("connection-password", &self.password)
                        .size(FieldSize::Medium)
                        .trailing(self.reveal_button(cx)),
                    cx,
                ));
                rows.push(Self::secret_note(
                    self.kept.0,
                    "you are asked each time",
                    cx,
                ));
            }
        }
        Self::section("Sign in", rows, cx)
    }

    /// The colors a connection can be marked with, and none.
    fn tints(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let dot = |id: usize, tint: Option<Tint>, cx: &mut Context<Self>| {
            let on = self.tint == tint;
            let color = tint.map_or(theme.muted_foreground.opacity(0.35), |tint| {
                tint_color(tint, cx)
            });
            let label = tint.map_or("No color", Tint::label);
            let swatch = div()
                .id(("connection-tint", id))
                .size(zoomed(TINT_SIDE))
                .flex_none()
                .rounded_full()
                .border_2()
                .border_color(if on {
                    theme.foreground
                } else {
                    Hsla::transparent_black()
                })
                .p(px(2.0))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tint = tint;
                    cx.notify();
                }))
                .child(div().size_full().rounded_full().bg(color));
            Tipped::new(("connection-tint-tip", id), Tip::new(label), swatch).into_any_element()
        };
        let mut row = h_flex().gap_1p5().items_center();
        row = row.child(dot(0, None, cx));
        for (at, tint) in Tint::ALL.into_iter().enumerate() {
            row = row.child(dot(at + 1, Some(tint), cx));
        }
        row.into_any_element()
    }

    /// The groups already in use, to pick instead of typing.
    fn group_suggestions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.groups.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let chips = self.groups.iter().enumerate().map(|(at, group)| {
            let name = group.clone();
            div()
                .id(("connection-group", at))
                .px_2()
                .py(px(1.0))
                .rounded_full()
                .border_1()
                .border_color(theme.border)
                .text_size(zoomed(11.5))
                .text_color(theme.muted_foreground)
                .cursor_pointer()
                .hover(|style| style.bg(theme.list_hover).text_color(theme.foreground))
                .child(group.clone())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.group
                        .update(cx, |input, cx| input.set_value(name.clone(), window, cx));
                }))
        });
        Some(
            h_flex()
                .flex_wrap()
                .gap_1p5()
                .children(chips)
                .into_any_element(),
        )
    }

    /// The fields that most connections leave as they are, folded away until they are wanted.
    fn advanced(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let open = self.advanced;
        let toggle = h_flex()
            .id("connection-advanced")
            .gap_1p5()
            .items_center()
            .cursor_pointer()
            .text_size(zoomed(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.foreground.opacity(0.75))
            .hover(|style| style.text_color(theme.foreground))
            .child(
                Icon::new(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size(zoomed(13.0)),
            )
            .child("ADVANCED")
            .when(!open, |row| {
                row.child(
                    div()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(theme.muted_foreground)
                        .child("Jump hosts, group, color, notes"),
                )
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.advanced = !this.advanced;
                cx.notify();
            }));
        let mut section = v_flex().gap_2p5().child(toggle);
        if open {
            section = section
                .child(Self::row(
                    "Jump hosts",
                    self.text_field("connection-jumps", &self.jump_hosts, Some(Field::JumpHosts)),
                    cx,
                ))
                .child(Self::row(
                    "Group",
                    v_flex()
                        .gap_1p5()
                        .child(self.text_field(
                            "connection-group-field",
                            &self.group,
                            Some(Field::Group),
                        ))
                        .children(self.group_suggestions(cx)),
                    cx,
                ))
                .child(Self::row(
                    "Color",
                    h_flex()
                        .gap_6()
                        .items_center()
                        .h(zoomed(FieldSize::Medium.height()))
                        .child(self.tints(cx))
                        .child(
                            CheckField::new("connection-favorite", self.favorite)
                                .label("Favorite")
                                .on_change(cx.listener(|this, on: &bool, _, cx| {
                                    this.favorite = *on;
                                    cx.notify();
                                })),
                        ),
                    cx,
                ))
                .child(Self::row(
                    "Notes",
                    TextArea::new("connection-notes", &self.notes).size(FieldSize::Medium),
                    cx,
                ));
        }
        section.into_any_element()
    }

    /// The fields, in their sections.
    fn fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let machine = Self::section(
            "Connection",
            vec![
                Self::row(
                    "Name",
                    self.text_field("connection-name", &self.name, Some(Field::Name)),
                    cx,
                ),
                self.kind_control(cx),
                self.address(cx),
                Self::row(
                    "User",
                    self.text_field("connection-user", &self.user, Some(Field::User)),
                    cx,
                ),
            ],
            cx,
        );
        let folder = Self::section(
            "Folder to open",
            vec![Self::row(
                "Folder",
                self.text_field("connection-folder", &self.folder, Some(Field::Folder)),
                cx,
            )],
            cx,
        );
        v_flex()
            .gap_5()
            .child(machine)
            .child(self.sign_in(cx))
            .child(folder)
            .child(self.advanced(cx))
            .into_any_element()
    }

    /// The connection as JSON text, with what is wrong with it.
    fn json_view(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut lines: Vec<AnyElement> = self
            .json_problems
            .iter()
            .take(JSON_PROBLEMS_SHOWN)
            .map(|problem| finding(IconName::CircleX, theme.danger, problem.to_string(), cx))
            .collect();
        // What the fields would say is wrong, once the person tried to go on with them.
        if self.json_problems.is_empty() && self.submitted {
            lines.extend(
                self.problems
                    .iter()
                    .take(JSON_PROBLEMS_SHOWN)
                    .map(|problem| {
                        finding(
                            IconName::CircleX,
                            theme.danger,
                            format!("{}: {}", field_name(problem.field), problem.message),
                            cx,
                        )
                    }),
            );
        }
        if self.json_secret {
            lines.push(finding(
                IconName::ShieldCheck,
                theme.warning,
                "There is a secret in this text. It moves to your keychain when you save or \
                 test, and is taken out of the text.",
                cx,
            ));
        }
        let height = vireo_ui::editor_font(window, cx).row_height() * JSON_ROWS;
        let border = if self.json_problems.is_empty() {
            theme.border
        } else {
            theme.danger
        };
        v_flex()
            .gap_2p5()
            .child(
                div()
                    .id("connection-json")
                    .h(px(height))
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(border)
                    .overflow_hidden()
                    // Escape leaves the card, as it does from the fields, once it has nothing
                    // else to do in the text: collapsing several cursors.
                    .capture_action(cx.listener(|this, _: &CollapseSelections, window, cx| {
                        let alone = this.json.read(cx).editor().selections();
                        if alone.len() == 1 && alone.newest().is_empty() {
                            this.cancel(window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(self.json.clone()),
            )
            .children(lines)
            .child(
                div()
                    .text_size(zoomed(12.0))
                    .line_height(zoomed(17.0))
                    .text_color(theme.muted_foreground.opacity(0.9))
                    .child("Passwords and passphrases are never shown here."),
            )
            .into_any_element()
    }

    /// What a test found, as lines: the sign-in, a line of what works, and what does not.
    fn findings(&self, report: &Report, cx: &App) -> Vec<AnyElement> {
        let theme = cx.theme();
        let draft = self.draft(cx);
        let mut lines = vec![finding(
            IconName::CircleCheck,
            theme.success,
            format!(
                "Signed in as {} on {}.",
                draft.user.trim(),
                draft.host.trim()
            ),
            cx,
        )];
        let mut works = vec![format!("Files over SFTP, home folder {}", report.home)];
        let folder = draft.folder.trim();
        let mut warnings = Vec::new();
        match &report.programs {
            Programs::NotWanted => works.push("nothing is run on the host, as chosen".to_owned()),
            Programs::Allowed { system } => works.push(match system {
                Some(system) => format!("programs run on the host ({system})"),
                None => "programs run on the host".to_owned(),
            }),
            Programs::Refused(reason) => warnings.push(format!(
                "The host does not let programs run ({reason}). The terminal, git and search \
                 will not work; the SFTP type says so up front."
            )),
        }
        match report.folder {
            FolderCheck::NotSet => {}
            FolderCheck::Found => works.push(format!("{folder} is there")),
            FolderCheck::Missing => warnings.push(format!("There is no {folder} on the host.")),
            FolderCheck::NotAFolder => {
                warnings.push(format!("{folder} is a file, not a folder."));
            }
        }
        lines.push(
            div()
                .pl(zoomed(21.0))
                .text_size(zoomed(12.0))
                .line_height(zoomed(17.0))
                .text_color(theme.muted_foreground)
                .child(works.join("  ·  "))
                .into_any_element(),
        );
        lines.extend(
            warnings
                .into_iter()
                .map(|warning| finding(IconName::TriangleAlert, theme.warning, warning, cx)),
        );
        lines
    }

    /// The question about an unknown host's key, asked in place of the result.
    fn question_card(asked: &Asked, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let target = if asked.port == 22 {
            asked.host.clone()
        } else {
            format!("[{}]:{}", asked.host, asked.port)
        };
        let (title, detail, tone) = if asked.changed {
            (
                format!("The identity of {target} has changed."),
                format!(
                    "The {} key it presented, {}, is not the one in your known_hosts file. \
                     Someone could be intercepting the connection, or the host was reinstalled. \
                     Nothing was sent.",
                    asked.algorithm, asked.fingerprint
                ),
                theme.danger,
            )
        } else {
            (
                format!("Do you trust {target}?"),
                format!(
                    "This is the first connection to it. Its {} key has fingerprint {}. \
                     Continue only if it matches what the host's administrator gave you.",
                    asked.algorithm, asked.fingerprint
                ),
                theme.warning,
            )
        };
        let changed = asked.changed;
        v_flex()
            .gap_2()
            .child(finding(IconName::ShieldCheck, tone, title, cx))
            .child(
                div()
                    .pl(zoomed(21.0))
                    .text_size(zoomed(12.0))
                    .line_height(zoomed(17.0))
                    .text_color(theme.muted_foreground)
                    .child(detail),
            )
            .child(
                h_flex()
                    .pl(zoomed(21.0))
                    .gap_2()
                    .child(
                        Button::new(
                            "connection-trust-no",
                            if changed { "Understood" } else { "Don't Trust" },
                        )
                        .size(FieldSize::Small)
                        .on_click(cx.listener(|this, _, _, cx| this.answer(false, cx))),
                    )
                    .when(!changed, |row| {
                        row.child(
                            Button::new("connection-trust-yes", "Trust and Continue")
                                .kind(ButtonKind::Primary)
                                .size(FieldSize::Small)
                                .on_click(cx.listener(|this, _, _, cx| this.answer(true, cx))),
                        )
                    }),
            )
            .into_any_element()
    }

    /// The button that tries the connection, and what came of it, in the same strip.
    fn test_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let running = matches!(self.test, Test::Running);
        let result: Vec<AnyElement> = match (&self.question, &self.test) {
            (Some(asked), _) => vec![Self::question_card(asked, cx)],
            (None, Test::Running) => vec![
                h_flex()
                    .gap_2()
                    .text_size(zoomed(12.5))
                    .text_color(theme.muted_foreground)
                    .child(Spinner::new().size(13.0))
                    .child("Connecting…")
                    .into_any_element(),
            ],
            (None, Test::Done(result)) => match result.as_ref() {
                Ok(report) => self.findings(report, cx),
                Err(message) => vec![finding(
                    IconName::CircleX,
                    theme.danger,
                    message.clone(),
                    cx,
                )],
            },
            (None, Test::Idle) => Vec::new(),
        };
        let button = if running {
            Button::new("connection-test-stop", "Stop")
                .size(FieldSize::Medium)
                .icon(IconName::Square)
                .on_click(cx.listener(|this, _, _, cx| this.stop_test(cx)))
        } else {
            Button::new("connection-test", "Test Connection")
                .size(FieldSize::Medium)
                .icon(IconName::Plug)
                .on_click(cx.listener(|this, _, window, cx| this.test(window, cx)))
        };
        v_flex()
            .gap_2p5()
            .p_3()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.foreground.opacity(0.03))
            .child(h_flex().gap_3().items_center().child(button).when(
                result.is_empty() && !running,
                |row| {
                    row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(zoomed(12.0))
                            .text_color(theme.muted_foreground)
                            .child("Signs in for real with what is filled in."),
                    )
                },
            ))
            .children(result)
            .into_any_element()
    }

    fn body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let shown = match self.mode {
            Mode::Form => self.fields(cx),
            Mode::Json => self.json_view(window, cx),
        };
        let content = v_flex()
            .id("connection-body")
            .max_h(
                zoomed(BODY_MAX_HEIGHT).min(window.viewport_size().height - zoomed(CHROME_HEIGHT)),
            )
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .gap_5()
            .px(zoomed(INSET))
            .pb_4()
            .child(shown)
            .child(self.test_section(cx));
        div()
            .relative()
            .child(content)
            .child(popup_scrollbar("connection-body-bar", &self.scroll))
            .into_any_element()
    }

    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let note =
            if self.submitted && (!self.problems.is_empty() || !self.json_problems.is_empty()) {
                "Some fields need a look before this can be saved."
            } else {
                ""
            };
        let buttons = h_flex()
            .gap_2()
            .child(
                Button::new("connection-cancel", "Cancel")
                    .size(FieldSize::Large)
                    .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
            )
            .child(
                Button::new("connection-save", "Save")
                    .kind(ButtonKind::Primary)
                    .size(FieldSize::Large)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            );
        card::footer(note, buttons, cx)
    }
}

impl Render for Body {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .child(self.header(cx))
            .child(self.body(window, cx))
            .child(self.footer(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_key_question_is_answered_through_the_card_and_the_secrets_from_the_form() {
        let (asks, mut asked) = mpsc::unbounded();
        let prompts = FormPrompts {
            asks,
            connection: Connection {
                host: "box".into(),
                user: "ana".into(),
                ..Connection::default()
            },
            password: Some(Zeroizing::new("pw".to_owned())),
            passphrase: None,
        };
        let host_key = prompts.confirm_host_key("box", 22, "ssh-ed25519", "abc", false);
        let question = asked.try_recv().expect("asked");
        assert_eq!((question.host.as_str(), question.port), ("box", 22));
        question.reply.send(true).expect("answered");
        assert!(futures::executor::block_on(host_key));
        let password = futures::executor::block_on(prompts.password("ana", "box"));
        assert_eq!(
            password.map(|answer| answer.password.to_string()),
            Some("pw".to_owned())
        );
        assert_eq!(
            futures::executor::block_on(prompts.passphrase(Path::new("key"))),
            None
        );
    }

    #[test]
    fn the_typed_password_is_not_given_to_a_jump_host() {
        let (asks, _asked) = mpsc::unbounded();
        let prompts = FormPrompts {
            asks,
            connection: Connection {
                host: "box".into(),
                user: "ana".into(),
                ..Connection::default()
            },
            password: Some(Zeroizing::new("pw".to_owned())),
            passphrase: None,
        };
        assert!(futures::executor::block_on(prompts.password("ana", "gate")).is_none());
        assert!(futures::executor::block_on(prompts.password("root", "box")).is_none());
    }

    #[test]
    fn a_dropped_card_declines_the_host_key() {
        let (asks, asked) = mpsc::unbounded();
        let prompts = FormPrompts {
            asks,
            connection: Connection::default(),
            password: None,
            passphrase: None,
        };
        let host_key = prompts.confirm_host_key("box", 22, "ssh-ed25519", "abc", false);
        drop(asked);
        assert!(!futures::executor::block_on(host_key));
    }

    #[test]
    fn every_field_has_a_name_to_be_told_apart_by() {
        for field in [
            Field::Name,
            Field::Host,
            Field::Port,
            Field::User,
            Field::KeyFile,
            Field::JumpHosts,
            Field::Folder,
            Field::Group,
        ] {
            assert_ne!(field_name(field), "");
        }
    }
}
