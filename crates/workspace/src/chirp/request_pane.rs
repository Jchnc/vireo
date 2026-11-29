//! The upper half of the tab: the sections of the request, one at a time.

use vireo_chirp::draft::BodyKind;
use vireo_chirp::env::{Origin, looks_secret};
use vireo_chirp::secrets::{is_plain_secret, kept_in_body};
use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div,
};
use vireo_ui::list::{TabItem, TabShape};
use vireo_ui::zoom::{crisp, zoomed};
use vireo_ui::{ScrollGutter as _, scrolled};

use super::bulk::Separator;
use super::table::Spec;
use super::view::{AuthKind, ChirpView, Section};

/// Height of the row of sections.
const SECTION_HEIGHT: f32 = 32.0;

/// The least height of the editor of a body, which the lines of a short window may take from.
const EDITOR_HEIGHT: f32 = 70.0;

/// The least height of a typed body with the kinds above it and the line under it: with less
/// room than this the request scrolls.
const BODY_HEIGHT: f32 = 170.0;

/// The headers that are added most.
const COMMON_HEADERS: &[(&str, &str)] = &[
    ("Content-Type", "application/json"),
    ("Accept", "application/json"),
    ("Authorization", "Bearer "),
    ("User-Agent", ""),
];

/// The parameters of the query.
pub(super) const PARAMS: Spec = Spec {
    noun: "parameter",
    about: "They are written into the address after the question mark.",
    key_hint: "name",
    value_hint: "value",
    separator: Separator::Equals,
    suggestions: &[],
    keepable: false,
};

/// The headers.
pub(super) const HEADERS: Spec = Spec {
    noun: "header",
    about: "Headers go with the request, to say what it is and what is wanted back.",
    key_hint: "Header",
    value_hint: "value",
    separator: Separator::Colon,
    suggestions: COMMON_HEADERS,
    keepable: true,
};

/// The fields of a form body.
pub(super) const FORM: Spec = Spec {
    noun: "field",
    about: "They are sent as application/x-www-form-urlencoded.",
    key_hint: "field",
    value_hint: "value",
    separator: Separator::Equals,
    suggestions: &[],
    keepable: true,
};

/// The parts of a multipart body.
pub(super) const PARTS: Spec = Spec {
    noun: "part",
    about: "They are sent as multipart/form-data. A value that starts with @ is the path of a file.",
    key_hint: "field",
    value_hint: "value, or @path of a file",
    separator: Separator::Equals,
    suggestions: &[],
    keepable: true,
};

/// The variables of the request itself.
pub(super) const VARIABLES: Spec = Spec {
    noun: "variable",
    about: "{{name}} in the address, the headers or the body is filled in from them.",
    key_hint: "name",
    value_hint: "value",
    separator: Separator::Equals,
    suggestions: &[],
    keepable: false,
};

impl ChirpView {
    /// The row of sections and the one that shows.
    pub(super) fn render_request(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let count = |section: Section| match section {
            Section::Params => self.params.read(cx).pairs(cx).len(),
            Section::Headers => self.headers.read(cx).pairs(cx).len(),
            Section::Body => usize::from(self.draft.body_kind != BodyKind::None),
            Section::Auth => usize::from(self.auth_kind != AuthKind::None),
            Section::Variables => self.variables.read(cx).pairs(cx).len(),
        };
        let tab = |section: Section, label: &'static str, id: &'static str| {
            let shown = count(section);
            let label = match section {
                Section::Body | Section::Auth if shown > 0 => format!("{label} •"),
                _ if shown > 0 => format!("{label} {shown}"),
                _ => label.to_owned(),
            };
            TabItem::new(id)
                .shape(TabShape::Pill)
                .label(label)
                .selected(self.section == section)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.section = section;
                    cx.notify();
                }))
        };
        let tabs = h_flex()
            .flex_none()
            .min_h(crisp(SECTION_HEIGHT))
            .px_2()
            .py_1()
            .gap_1()
            .flex_wrap()
            .items_center()
            .child(tab(Section::Params, "Params", "chirp-section-params"))
            .child(tab(Section::Headers, "Headers", "chirp-section-headers"))
            .child(tab(Section::Body, "Body", "chirp-section-body"))
            .child(tab(Section::Auth, "Auth", "chirp-section-auth"))
            .child(tab(
                Section::Variables,
                "Variables",
                "chirp-section-variables",
            ));
        let content = match self.section {
            Section::Params => self.params.clone().into_any_element(),
            Section::Headers => self.headers.clone().into_any_element(),
            Section::Body => self.render_request_body(cx),
            Section::Auth => self.render_auth(cx),
            Section::Variables => self.render_variables(cx),
        };
        v_flex()
            .size_full()
            .child(tabs)
            .child(div().h(vireo_ui::gpui::px(1.0)).w_full().bg(theme.border))
            // A body that is typed fills the room there is, and scrolls with the rest once the
            // room is less than it needs: a short window, or a large zoom.
            .child(
                div().flex_1().min_h_0().child(scrolled(
                    div()
                        .id("chirp-request-scroll")
                        .size_full()
                        .scroll_gutter()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .child(content),
                    &self.scroll,
                )),
            )
            .into_any_element()
    }

    fn render_request_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let kinds = BodyKind::ALL.map(|kind| {
            TabItem::new(("chirp-body-kind", kind as usize))
                .shape(TabShape::Pill)
                .label(kind.label())
                .selected(self.draft.body_kind == kind)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_body_kind(kind, cx);
                }))
        });
        let content: AnyElement = match self.draft.body_kind {
            BodyKind::None => note(
                IconName::FileX,
                "This request has no body.",
                "Pick a kind above to send one: JSON for most APIs, a form for web forms.",
                &theme,
            ),
            BodyKind::Json | BodyKind::Text | BodyKind::Xml => div()
                .flex_1()
                .min_h(zoomed(EDITOR_HEIGHT))
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .overflow_hidden()
                .child(self.body.clone())
                .into_any_element(),
            BodyKind::Form => self.form.clone().into_any_element(),
            BodyKind::Multipart => self.parts.clone().into_any_element(),
            BodyKind::File => v_flex()
                .gap_2()
                .p_1()
                .child(TextField::new("chirp-body-file", &self.file).size(FieldSize::Small))
                .child(hint(
                    "The bytes of this file are the body. A relative path starts from the folder of the .http file, or of the project.",
                    &theme,
                ))
                .into_any_element(),
        };
        let fills = self.draft.body_kind.is_text();
        let kept = self.secrets_line(cx);
        v_flex()
            .when(fills, |body| body.h_full().min_h(zoomed(BODY_HEIGHT)))
            .px_2()
            .py_2()
            .gap_2()
            .child(h_flex().gap_1().flex_wrap().children(kinds))
            .child(content)
            .children(kept)
            .into_any_element()
    }

    /// The line under a body that says its secrets are kept in the keychain: the values named
    /// like a secret (`password`, `token`, `client_secret`), which no file of Vireo holds, and
    /// the ones that were picked. It teaches the rule while there is nothing yet to show for it,
    /// and under a text body offers to keep the selected value.
    fn secrets_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if matches!(
            self.draft.body_kind,
            BodyKind::None | BodyKind::Text | BodyKind::File
        ) {
            return None;
        }
        let theme = cx.theme().clone();
        let count = kept_in_body(&self.collected(cx).to_request());
        let (icon, text) = match count {
            0 => (
                IconName::LockOpen,
                if self.draft.body_kind.is_text() {
                    "Values named password, token, secret or key are kept in your keychain"
                } else {
                    "Values named password, token, secret or key are kept in your keychain. The lock on a row keeps any other value."
                }
                .to_owned(),
            ),
            1 => (
                IconName::Lock,
                "1 value is kept in your keychain, not in Vireo's files".to_owned(),
            ),
            count => (
                IconName::Lock,
                format!("{count} values are kept in your keychain, not in Vireo's files"),
            ),
        };
        let color = if count == 0 {
            theme.muted_foreground
        } else {
            theme.foreground
        };
        let picks = self.draft.body_kind.is_text();
        let (hint, selected) = if picks {
            (
                "Keep the selected value in your keychain, not in Vireo's files",
                self.body
                    .read(cx)
                    .editor()
                    .selections()
                    .iter()
                    .any(|selection| !selection.is_empty()),
            )
        } else {
            ("", false)
        };
        Some(
            h_flex()
                .gap_x_3()
                .gap_y_1()
                .flex_wrap()
                .items_center()
                .text_size(zoomed(11.5))
                .text_color(color)
                .child(
                    // The words wrap inside the room there is, beside their lock.
                    h_flex()
                        .max_w_full()
                        .gap_1p5()
                        .items_start()
                        .child(
                            Icon::new(icon)
                                .small()
                                .flex_none()
                                .text_color(theme.muted_foreground),
                        )
                        .child(div().min_w_0().child(text)),
                )
                .when(picks, |line| {
                    line.child(
                        Button::new("chirp-keep-selection", "Keep Selection")
                            .kind(ButtonKind::Ghost)
                            .size(FieldSize::Small)
                            .icon(IconName::Lock)
                            .disabled(!selected)
                            .tooltip(if selected {
                                hint
                            } else {
                                "Select a value in the body first"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.keep_selection(window, cx);
                            })),
                    )
                })
                .into_any_element(),
        )
    }

    fn render_auth(&self, cx: &mut Context<Self>) -> AnyElement {
        let kinds = [
            (AuthKind::None, "None"),
            (AuthKind::Bearer, "Bearer token"),
            (AuthKind::Basic, "Basic"),
            (AuthKind::ApiKey, "API key"),
        ]
        .map(|(kind, label)| {
            TabItem::new(("chirp-auth-kind", kind as usize))
                .shape(TabShape::Pill)
                .label(label)
                .selected(self.auth_kind == kind)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_auth_kind(kind, window, cx);
                }))
        });
        let fields = self.auth_fields(cx);
        v_flex()
            .px_2()
            .py_2()
            .gap_3()
            .child(h_flex().gap_1().flex_wrap().children(kinds))
            .child(fields)
            .into_any_element()
    }

    /// The fields of the way the request signs in, which hide what is secret until asked.
    fn auth_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let secret = self.reveal;
        let eye = |cx: &mut Context<Self>| {
            IconButton::new(
                "chirp-reveal",
                if secret {
                    IconName::EyeOff
                } else {
                    IconName::Eye
                },
            )
            .inside(FieldSize::Medium)
            .tooltip(if secret { "Hide It" } else { "Show It" })
            .on_click(cx.listener(|this, _, window, cx| this.toggle_reveal(window, cx)))
        };
        let plain = |label: &'static str, id: &'static str, input: &Entity<_>| {
            field(
                label,
                TextField::new(id, input).size(FieldSize::Medium),
                &theme,
            )
        };
        let secret_field =
            |label: &'static str, id: &'static str, input: &Entity<_>, cx: &mut Context<Self>| {
                field(
                    label,
                    TextField::new(id, input)
                        .size(FieldSize::Medium)
                        .trailing(eye(cx)),
                    &theme,
                )
            };
        match self.auth_kind {
            AuthKind::None => note(
                IconName::ShieldCheck,
                "This request sends no credentials.",
                "Pick how it signs in: a bearer token, a user and password, or an API key.",
                &theme,
            ),
            AuthKind::Bearer => v_flex()
                .gap_2()
                .child(secret_field("Token", "chirp-auth-token", &self.auth_a, cx))
                .child(hint("Sent as Authorization: Bearer <token>.", &theme))
                .into_any_element(),
            AuthKind::Basic => v_flex()
                .gap_2()
                .child(plain("User", "chirp-auth-user", &self.auth_a))
                .child(secret_field(
                    "Password",
                    "chirp-auth-password",
                    &self.auth_b,
                    cx,
                ))
                .child(hint(
                    "Sent as Authorization: Basic, with the user and the password encoded.",
                    &theme,
                ))
                .into_any_element(),
            AuthKind::ApiKey => v_flex()
                .gap_2()
                .child(plain("Name", "chirp-auth-name", &self.auth_a))
                .child(secret_field("Value", "chirp-auth-value", &self.auth_b, cx))
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            TabItem::new("chirp-key-header")
                                .shape(TabShape::Pill)
                                .label("In a header")
                                .selected(!self.in_query)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.in_query = false;
                                    this.edited(cx);
                                })),
                        )
                        .child(
                            TabItem::new("chirp-key-query")
                                .shape(TabShape::Pill)
                                .label("In the query")
                                .selected(self.in_query)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.in_query = true;
                                    this.edited(cx);
                                })),
                        ),
                )
                .into_any_element(),
        }
    }

    /// The variables of the request, and what the chosen environment adds to them.
    fn render_variables(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let hub = self.hub.read(cx);
        let environment = hub.environment.clone();
        let inherited: Vec<Inherited> = hub
            .environments
            .variables(environment.as_deref())
            .into_iter()
            .map(|(name, value)| Inherited {
                secret: hub.environments.is_secret(environment.as_deref(), &name),
                pinned: looks_secret(&name),
                shared: hub
                    .environments
                    .definition(environment.as_deref(), &name)
                    .is_some_and(|defined| defined.origin == Origin::Public),
                name,
                value,
            })
            .collect();
        let rows = inherited.iter().enumerate().map(|(at, variable)| {
            let Inherited {
                name,
                value,
                secret,
                ..
            } = variable;
            let group = SharedString::from(format!("chirp-inherited-{at}"));
            h_flex()
                .id(("chirp-inherited", at))
                .group(group.clone())
                .px_2()
                .h(zoomed(24.0))
                .gap_2()
                .items_center()
                .text_size(zoomed(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(theme.muted_foreground)
                        .child(name.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        // What is kept in the keychain is not shown on the screen.
                        .child(if *secret {
                            SECRET_MASK.to_owned()
                        } else {
                            value.clone()
                        }),
                )
                .child(Self::render_lock(at, name, variable, &group, cx))
        });
        v_flex()
            .w_full()
            .child(self.variables.clone())
            .when_some(
                environment.filter(|_| !inherited.is_empty()),
                |column, name| {
                    column
                        .child(
                            div()
                                .px_3()
                                .pt_3()
                                .pb_1()
                                .text_size(zoomed(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.muted_foreground)
                                .child(format!("FROM THE ENVIRONMENT {}", name.to_uppercase())),
                        )
                        .children(rows)
                        .child(div().h(zoomed(8.0)))
                },
            )
            .into_any_element()
    }

    /// The lock at the end of a variable of the environment: closed when its value is kept in the
    /// keychain, open and shown while the row is pointed at when it could be.
    fn render_lock(
        at: usize,
        name: &str,
        variable: &Inherited,
        group: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Inherited {
            secret,
            pinned,
            shared,
            ..
        } = *variable;
        if !secret && !is_plain_secret(&variable.value) {
            // A reference to another variable, or an empty value: nothing to keep.
            return div().size(zoomed(20.0)).flex_none().into_any_element();
        }
        let tip = match (secret, pinned) {
            _ if shared => {
                "In the shared file, which Vireo does not change. Move it to the private file to keep it in your keychain"
            }
            (true, true) => "Named like a secret, so its value is always kept in your keychain",
            (true, false) => "Kept in your keychain. Click to keep it in the file again",
            (false, _) => "Keep this value in your keychain, and out of the file",
        };
        let name = name.to_owned();
        let button = IconButton::new(
            ("chirp-inherited-lock", at),
            if secret {
                IconName::Lock
            } else {
                IconName::LockOpen
            },
        )
        .size(FieldSize::Small)
        .tooltip(tip)
        .disabled(shared || (secret && pinned))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.set_environment_secret(name.clone(), !secret, cx);
        }));
        div()
            .flex_none()
            .when(!secret, |lock| {
                lock.invisible()
                    .group_hover(group.clone(), vireo_ui::gpui::Styled::visible)
            })
            .child(button)
            .into_any_element()
    }

    /// Keeps the value of the variable `name` of the chosen environment in the keychain, or in
    /// its file again.
    fn set_environment_secret(&mut self, name: String, secret: bool, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| {
            let environment = hub.environment.clone();
            hub.set_secret(environment.as_deref(), name, secret, cx);
        });
    }

    /// Chooses the kind of the body, and the language its text is colored in.
    fn set_body_kind(&mut self, kind: BodyKind, cx: &mut Context<Self>) {
        self.draft.body_kind = kind;
        let language = match kind {
            BodyKind::Json => Some("JSON"),
            BodyKind::Xml => Some("HTML"),
            _ => None,
        };
        let language = language.and_then(|name| vireo_editor_view::languages(cx).by_name(name));
        self.body
            .update(cx, |view, cx| view.set_language(language, cx));
        self.edited(cx);
    }
}

/// What shows where the value of a secret would be.
const SECRET_MASK: &str = "••••••••";

/// A variable the chosen environment gives the request.
struct Inherited {
    name: String,
    value: String,
    /// Its value is kept in the keychain.
    secret: bool,
    /// Its name says it is a secret, so it is kept there whatever is chosen.
    pinned: bool,
    /// It is in the file the project shares, which Vireo does not write.
    shared: bool,
}

/// A field with its label over it.
fn field(
    label: &'static str,
    input: TextField,
    theme: &vireo_ui::gpui::component::Theme,
) -> AnyElement {
    v_flex()
        .max_w(zoomed(560.0))
        .gap_1()
        .child(
            div()
                .text_size(zoomed(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .child(label),
        )
        .child(input)
        .into_any_element()
}

/// A line of small muted text under a control.
pub(super) fn hint(text: &'static str, theme: &vireo_ui::gpui::component::Theme) -> AnyElement {
    div()
        .text_size(zoomed(11.5))
        .text_color(theme.muted_foreground)
        .child(text)
        .into_any_element()
}

/// What a section says when it has nothing in it: an icon, what that means, and what to do.
pub(super) fn note(
    icon: IconName,
    title: &'static str,
    about: &'static str,
    theme: &vireo_ui::gpui::component::Theme,
) -> AnyElement {
    v_flex()
        .w_full()
        .py_4()
        .gap_1p5()
        .items_start()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .text_color(theme.foreground)
                .child(Icon::new(icon).small().text_color(theme.muted_foreground))
                .child(
                    div()
                        .text_size(zoomed(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .child(title),
                ),
        )
        .child(
            div()
                .text_size(zoomed(11.5))
                .text_color(theme.muted_foreground)
                .child(about),
        )
        .into_any_element()
}
