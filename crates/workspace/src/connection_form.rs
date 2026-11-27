//! The form that adds a connection or changes one, as a card over the window.
//!
//! It is the confirmation card of the interface with fields in it, so it looks and answers as
//! that one does: [`ask`] opens it and resolves with what was filled in, or with nothing when it
//! was cancelled. Every field is checked as a whole by [`vireo_remote::Draft`] when the form is
//! saved or tried, and what is wrong is said under the field. Trying a connection runs a real
//! sign-in with what is typed, and says what works.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use futures::channel::{mpsc, oneshot};
use futures::future::BoxFuture;
use futures::{FutureExt as _, StreamExt as _};
use vireo_remote::{
    AuthChoice, ConnectOptions, Connection, ConnectionKind, Draft, Field, FolderCheck,
    PasswordAnswer, Problem, Programs, Prompts, Report, SavedAnswers, Secret, Tint,
};
use vireo_ui::form::{
    Button, ButtonKind, CheckField, FieldSize, Segment, SegmentedControl, TextArea, TextField,
};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::dialog::DialogEntrance;
use vireo_ui::gpui::component::input::{InputState, TextareaState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, WindowExt as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, div,
    px,
};
use vireo_ui::loading::Spinner;
use vireo_ui::popup_scrollbar;
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;

use crate::connections;
use crate::remote_panel::tint_color;

/// Width of the card.
const WIDTH: f32 = 600.0;

/// Room around the content of the card.
const INSET: f32 = 22.0;

/// Height from which the body of the card scrolls.
const BODY_MAX_HEIGHT: f32 = 520.0;

/// What the card takes besides its body: the heading, the buttons and the room above and below.
const CHROME_HEIGHT: f32 = 190.0;

/// Side of a color to pick.
const TINT_SIDE: f32 = 18.0;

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
    pub password: Option<String>,
    /// The key passphrase typed, to be kept in the keychain.
    pub passphrase: Option<String>,
}

/// Opens the form over the window.
pub(crate) fn ask(window: &mut Window, cx: &mut App, form: Form) -> Task<Option<Outcome>> {
    let (sender, receiver) = oneshot::channel();
    let pending = Rc::new(Pending(RefCell::new(Some(sender))));
    let editing = form.connection.is_some();
    let body = cx.new(|cx| Body::new(form, pending.clone(), window, cx));
    let on_ok = {
        let body = body.clone();
        move |_: &_, window: &mut Window, cx: &mut App| {
            body.update(cx, |body, cx| body.save(window, cx));
            // The card closes itself once there is an answer.
            false
        }
    };
    let on_cancel = {
        let pending = pending.clone();
        move |_: &_, _: &mut Window, _: &mut App| pending.send(None)
    };
    let first = body.read(cx).name.focus_handle(cx);
    window.open_dialog(cx, move |dialog, _, cx| {
        let theme = cx.theme();
        let (surface, radius) = (theme.popover, theme.radius_lg);
        let body = body.clone();
        dialog
            .w(zoomed(WIDTH))
            .p_0()
            .bg(surface)
            .rounded(radius)
            .centered()
            .close_button(false)
            .overlay_closable(false)
            .entrance(DialogEntrance::FadeSlide)
            .on_ok(on_ok.clone())
            .on_cancel(on_cancel.clone())
            .content(move |content, _, _| content.child(body.clone()))
    });
    if !editing {
        window.defer(cx, move |window, cx| window.focus(&first, cx));
    }
    cx.spawn(async move |_| receiver.await.unwrap_or(None))
}

/// Where the answer goes, until it was given.
struct Pending(RefCell<Option<oneshot::Sender<Option<Outcome>>>>);

impl Pending {
    /// Delivers `answer`; whether it was the first, so that a button and a key pressed together
    /// answer once.
    fn send(&self, answer: Option<Outcome>) -> bool {
        let Some(sender) = self.0.borrow_mut().take() else {
            return false;
        };
        let _ = sender.send(answer);
        true
    }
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
    password: Option<String>,
    passphrase: Option<String>,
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

    fn passphrase(&self, _: &Path) -> BoxFuture<'static, Option<String>> {
        let answer = self.passphrase.clone();
        async move { answer }.boxed()
    }

    fn password(&self, _: &str, _: &str) -> BoxFuture<'static, Option<PasswordAnswer>> {
        let answer = self.password.clone().map(|password| PasswordAnswer {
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

/// The card: the fields, what is wrong with them, and the test.
struct Body {
    original: Option<Connection>,
    saved: Vec<Connection>,
    groups: Vec<String>,
    pending: Rc<Pending>,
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
    kind: ConnectionKind,
    auth: AuthChoice,
    tint: Option<Tint>,
    favorite: bool,
    /// Whether the keychain already holds a password, or a passphrase, of this connection.
    kept: (bool, bool),
    problems: Vec<Problem>,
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

impl Body {
    fn new(form: Form, pending: Rc<Pending>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
            passphrase: field(window, cx, "Passphrase of the key, if it has one", "", true),
            password: field(window, cx, "Password", "", true),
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
            kind: draft.kind,
            auth: draft.auth,
            tint: draft.tint,
            favorite: draft.favorite,
            kept: (false, false),
            original: form.connection,
            saved: form.saved,
            groups: form.groups,
            pending,
            problems: Vec::new(),
            test: Test::Idle,
            question: None,
            running: None,
            asking: None,
            scroll: ScrollHandle::new(),
        };
        if let Some(id) = id {
            Self::look_in_keychain(id, cx);
        }
        body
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

    fn secret(input: &Entity<InputState>, cx: &App) -> Option<String> {
        let value = Self::text(input, cx);
        (!value.is_empty()).then_some(value)
    }

    /// What is typed, as a draft.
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

    /// The connection that is typed, or the problems shown under the fields.
    fn validated(&mut self, cx: &mut Context<Self>) -> Option<Connection> {
        match self.draft(cx).build(&self.saved) {
            Ok(connection) => {
                self.problems.clear();
                cx.notify();
                Some(connection)
            }
            Err(problems) => {
                self.problems = problems;
                cx.notify();
                None
            }
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.validated(cx) else {
            return;
        };
        let outcome = Outcome {
            password: (self.auth == AuthChoice::Password)
                .then(|| Self::secret(&self.password, cx))
                .flatten(),
            passphrase: (self.auth == AuthChoice::KeyFile)
                .then(|| Self::secret(&self.passphrase, cx))
                .flatten(),
            connection,
        };
        if self.pending.send(Some(outcome)) {
            window.close_dialog(cx);
        }
    }

    fn cancel(&self, window: &mut Window, cx: &mut App) {
        if self.pending.send(None) {
            window.close_dialog(cx);
        }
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

    /// Signs in with what is typed, and says what works.
    fn test(&mut self, cx: &mut Context<Self>) {
        let Some(connection) = self.validated(cx) else {
            return;
        };
        let (password, passphrase) = (
            Self::secret(&self.password, cx),
            Self::secret(&self.passphrase, cx),
        );
        let (asks, mut asked) = mpsc::unbounded();
        let typed = password.is_some() || passphrase.is_some();
        let form = Arc::new(FormPrompts {
            asks,
            password,
            passphrase,
        });
        // What the keychain holds answers before the person is asked, unless something was typed.
        let prompts: Arc<dyn Prompts> = match (self.saved_id(), typed) {
            (Some(id), false) => Arc::new(SavedAnswers::new(form, connections::vault(), id)),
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
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn answer(&mut self, trust: bool, cx: &mut Context<Self>) {
        if let Some(question) = self.question.take() {
            let _ = question.reply.send(trust);
        }
        cx.notify();
    }

    fn problem_of(&self, field: Field) -> Option<SharedString> {
        self.problems
            .iter()
            .find(|problem| problem.field == field)
            .map(|problem| SharedString::from(problem.message.clone()))
    }

    // --- Rendering ---------------------------------------------------------

    fn header(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (title, hint) = if self.saved_id().is_some() {
            (
                "Edit Connection",
                "Changes apply the next time you connect.",
            )
        } else {
            (
                "New Connection",
                "Save a machine to come back to in one click. Passwords and passphrases are kept in your system keychain, never in a file.",
            )
        };
        v_flex()
            .gap_1()
            .px(zoomed(INSET))
            .pt(zoomed(INSET))
            .pb_3()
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
                    .text_size(zoomed(13.0))
                    .line_height(zoomed(19.0))
                    .text_color(theme.muted_foreground)
                    .child(hint),
            )
            .into_any_element()
    }

    /// A field with its label above it and, when there is one, a line of help under it.
    fn labeled(
        label: &'static str,
        help: Option<SharedString>,
        field: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .gap_1()
            .child(
                div()
                    .text_size(zoomed(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
            .child(field)
            .children(help.map(|help| {
                div()
                    .text_size(zoomed(12.0))
                    .line_height(zoomed(17.0))
                    .text_color(theme.muted_foreground.opacity(0.9))
                    .child(help)
            }))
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
        Self::labeled(
            "Kind",
            Some(self.kind.summary().into()),
            div().child(control),
            cx,
        )
    }

    fn auth_section(&self, cx: &mut Context<Self>) -> AnyElement {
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
        let mut section = v_flex().gap_3().child(Self::labeled(
            "Sign in with",
            matches!(self.auth, AuthChoice::Agent)
                .then(|| "The running SSH agent, then the default keys in ~/.ssh.".into()),
            div().child(control),
            cx,
        ));
        match self.auth {
            AuthChoice::Agent => {}
            AuthChoice::KeyFile => {
                let browse = Button::new("connection-browse", "Browse…")
                    .size(FieldSize::Medium)
                    .icon(IconName::FolderOpen)
                    .on_click(cx.listener(|_, _, window, cx| Self::pick_key_file(window, cx)));
                section = section
                    .child(Self::labeled(
                        "Key file",
                        None,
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
                    ))
                    .child(Self::labeled(
                        "Passphrase",
                        Some(secret_help(self.kept.1, "the key has none").into()),
                        self.text_field("connection-passphrase", &self.passphrase, None),
                        cx,
                    ));
            }
            AuthChoice::Password => {
                section = section.child(Self::labeled(
                    "Password",
                    Some(secret_help(self.kept.0, "you are asked each time").into()),
                    self.text_field("connection-password", &self.password, None),
                    cx,
                ));
            }
        }
        section.into_any_element()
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
        Self::labeled("Color", None, row, cx)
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

    fn fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let address = h_flex()
            .gap_3()
            .items_start()
            .child(div().flex_1().min_w_0().child(Self::labeled(
                "Host",
                None,
                self.text_field("connection-host", &self.host, Some(Field::Host)),
                cx,
            )))
            .child(div().w(zoomed(96.0)).flex_none().child(Self::labeled(
                "Port",
                None,
                self.text_field("connection-port", &self.port, Some(Field::Port)),
                cx,
            )));
        let group = v_flex()
            .gap_1p5()
            .child(Self::labeled(
                "Group",
                None,
                self.text_field("connection-group-field", &self.group, Some(Field::Group)),
                cx,
            ))
            .children(self.group_suggestions(cx));
        v_flex()
            .gap_3()
            .child(Self::labeled(
                "Name",
                None,
                self.text_field("connection-name", &self.name, Some(Field::Name)),
                cx,
            ))
            .child(self.kind_control(cx))
            .child(address)
            .child(Self::labeled(
                "User",
                None,
                self.text_field("connection-user", &self.user, Some(Field::User)),
                cx,
            ))
            .child(self.auth_section(cx))
            .child(Self::labeled(
                "Jump hosts",
                Some("Hosts to hop through on the way, outermost first. Optional.".into()),
                self.text_field("connection-jumps", &self.jump_hosts, Some(Field::JumpHosts)),
                cx,
            ))
            .child(Self::labeled(
                "Folder to open",
                None,
                self.text_field("connection-folder", &self.folder, Some(Field::Folder)),
                cx,
            ))
            .child(group)
            .child(
                h_flex().gap_6().items_end().child(self.tints(cx)).child(
                    CheckField::new("connection-favorite", self.favorite)
                        .label("Favorite")
                        .on_change(cx.listener(|this, on: &bool, _, cx| {
                            this.favorite = *on;
                            cx.notify();
                        })),
                ),
            )
            .child(Self::labeled(
                "Notes",
                None,
                TextArea::new("connection-notes", &self.notes).size(FieldSize::Medium),
                cx,
            ))
            .into_any_element()
    }

    /// A line of the result of a test: a mark, and what it says.
    fn finding(icon: IconName, tone: Hsla, text: impl Into<SharedString>, cx: &App) -> AnyElement {
        h_flex()
            .items_start()
            .gap_2()
            .text_size(zoomed(12.5))
            .line_height(zoomed(18.0))
            .text_color(cx.theme().foreground.opacity(0.92))
            .child(
                div()
                    .flex_none()
                    .pt(px(2.0))
                    .child(Icon::new(icon).size(zoomed(13.0)).text_color(tone)),
            )
            .child(div().flex_1().min_w_0().child(text.into()))
            .into_any_element()
    }

    /// What a test found, as lines.
    fn findings(&self, report: &Report, cx: &App) -> Vec<AnyElement> {
        let theme = cx.theme();
        let draft = self.draft(cx);
        let mut lines = vec![
            Self::finding(
                IconName::CircleCheck,
                theme.success,
                format!(
                    "Signed in as {} on {}.",
                    draft.user.trim(),
                    draft.host.trim()
                ),
                cx,
            ),
            Self::finding(
                IconName::CircleCheck,
                theme.success,
                format!("Files work over SFTP. The home folder is {}.", report.home),
                cx,
            ),
        ];
        lines.push(match &report.programs {
            Programs::NotWanted => Self::finding(
                IconName::Info,
                theme.muted_foreground,
                "Nothing is run on the host: no terminal, git or search there, as chosen.",
                cx,
            ),
            Programs::Allowed { system } => Self::finding(
                IconName::CircleCheck,
                theme.success,
                match system {
                    Some(system) => format!("Programs run on the host ({system})."),
                    None => "Programs run on the host.".to_owned(),
                },
                cx,
            ),
            Programs::Refused(reason) => Self::finding(
                IconName::TriangleAlert,
                theme.warning,
                format!(
                    "The host does not let programs run ({reason}). The terminal, git and search \
                     will not work; the SFTP kind says so up front."
                ),
                cx,
            ),
        });
        let folder = draft.folder.trim();
        match report.folder {
            FolderCheck::NotSet => {}
            FolderCheck::Found => lines.push(Self::finding(
                IconName::CircleCheck,
                theme.success,
                format!("{folder} is there."),
                cx,
            )),
            FolderCheck::Missing => lines.push(Self::finding(
                IconName::TriangleAlert,
                theme.warning,
                format!("There is no {folder} on the host."),
                cx,
            )),
            FolderCheck::NotAFolder => lines.push(Self::finding(
                IconName::TriangleAlert,
                theme.warning,
                format!("{folder} is a file, not a folder."),
                cx,
            )),
        }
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
            .child(Self::finding(IconName::ShieldCheck, tone, title, cx))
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

    /// The button that tries the connection, and what came of it.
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
                Err(message) => vec![Self::finding(
                    IconName::CircleX,
                    theme.danger,
                    message.clone(),
                    cx,
                )],
            },
            (None, Test::Idle) => Vec::new(),
        };
        v_flex()
            .gap_2p5()
            .p_3()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.foreground.opacity(0.03))
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        Button::new("connection-test", "Test Connection")
                            .size(FieldSize::Medium)
                            .icon(IconName::Plug)
                            .busy(running)
                            .disabled(running)
                            .on_click(cx.listener(|this, _, _, cx| this.test(cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(zoomed(12.0))
                            .text_color(theme.muted_foreground)
                            .child(
                                "Signs in for real with what is typed above, then closes again.",
                            ),
                    ),
            )
            .children(result)
            .into_any_element()
    }

    fn body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let content = v_flex()
            .id("connection-body")
            .max_h(
                zoomed(BODY_MAX_HEIGHT).min(window.viewport_size().height - zoomed(CHROME_HEIGHT)),
            )
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .gap_4()
            .px(zoomed(INSET))
            .pb_4()
            .child(self.fields(cx))
            .child(self.test_section(cx));
        div()
            .relative()
            .child(content)
            .child(popup_scrollbar("connection-body-bar", &self.scroll))
            .into_any_element()
    }

    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let radius = theme.radius_lg;
        h_flex()
            .px(zoomed(INSET))
            .py_3p5()
            .gap_3()
            .justify_between()
            .items_center()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.foreground.opacity(0.035))
            .rounded_b(radius)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(if self.problems.is_empty() {
                        String::new()
                    } else {
                        "Some fields need a look before this can be saved.".to_owned()
                    }),
            )
            .child(
                h_flex()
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
                    ),
            )
            .into_any_element()
    }
}

/// What the line under a secret's field says: whether the keychain holds one, and what leaving
/// the field empty means.
fn secret_help(kept: bool, empty_means: &str) -> String {
    if kept {
        "Kept in your system keychain. Type to replace it, or leave this empty to keep it."
            .to_owned()
    } else {
        format!("Kept in your system keychain. Leave empty and {empty_means}.")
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
    fn the_line_under_a_secret_says_what_leaving_it_empty_does() {
        assert!(secret_help(false, "you are asked each time").contains("you are asked each time"));
        assert!(secret_help(true, "x").contains("keep it"));
    }

    #[test]
    fn a_host_key_question_is_answered_through_the_card_and_the_secrets_from_the_form() {
        let (asks, mut asked) = mpsc::unbounded();
        let prompts = FormPrompts {
            asks,
            password: Some("pw".into()),
            passphrase: None,
        };
        let host_key = prompts.confirm_host_key("box", 22, "ssh-ed25519", "abc", false);
        let question = asked.try_recv().expect("asked");
        assert_eq!((question.host.as_str(), question.port), ("box", 22));
        question.reply.send(true).expect("answered");
        assert!(futures::executor::block_on(host_key));
        let password = futures::executor::block_on(prompts.password("ana", "box"));
        assert_eq!(
            password.map(|answer| answer.password),
            Some("pw".to_owned())
        );
        assert_eq!(
            futures::executor::block_on(prompts.passphrase(Path::new("key"))),
            None
        );
    }

    #[test]
    fn a_dropped_card_declines_the_host_key() {
        let (asks, asked) = mpsc::unbounded();
        let prompts = FormPrompts {
            asks,
            password: None,
            passphrase: None,
        };
        let host_key = prompts.confirm_host_key("box", 22, "ssh-ed25519", "abc", false);
        drop(asked);
        assert!(!futures::executor::block_on(host_key));
    }
}
