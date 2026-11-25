//! The upper half of the tab: the bar with the method, the address and the send button, and the
//! sections of the request below it.

use vireo_chirp::draft::{BodyKind, METHODS};
use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
};
use vireo_ui::list::{TabItem, TabShape};
use vireo_ui::menu::{DropdownMenuExt as _, Menu, MenuItem};
use vireo_ui::zoom::zoomed;
use vireo_ui::{ActiveVireoTheme as _, color, scrolled};

use super::view::{AuthKind, ChirpView, Section};

/// Height of the bar.
const BAR_HEIGHT: f32 = 38.0;
/// Height of the row of sections.
const SECTION_HEIGHT: f32 = 30.0;
/// Width of the labels beside the fields of the sign-in.
const LABEL_WIDTH: f32 = 84.0;

/// The color a method is written in.
pub(super) fn method_color(method: &str, cx: &vireo_ui::gpui::App) -> Hsla {
    let colors = &cx.vireo_theme().colors;
    Hsla::from(color(match method {
        "GET" | "HEAD" | "OPTIONS" => colors.success,
        "DELETE" => colors.error,
        "POST" | "PUT" | "PATCH" => colors.warning,
        _ => colors.accent,
    }))
}

impl ChirpView {
    pub(super) fn render_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let sending = self.sending.is_some();
        let this = cx.entity().downgrade();
        let current = self.draft.method.clone();
        let tint = method_color(&current, cx);
        let method = div()
            .id("chirp-method")
            .h(zoomed(26.0))
            .px_2()
            .gap_1()
            .flex()
            .items_center()
            .flex_none()
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(|style| style.bg(theme.list_hover))
            .child(
                div()
                    .min_w(zoomed(46.0))
                    .text_size(zoomed(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tint)
                    .child(current.clone()),
            )
            .child(
                Icon::new(IconName::ChevronDown)
                    .small()
                    .text_color(theme.muted_foreground),
            )
            .dropdown_menu(move |_, _| {
                let mut menu = Menu::new();
                for method in METHODS {
                    let chosen = current == method;
                    menu = menu.item(MenuItem::new(method).checked(chosen).on_view(
                        &this,
                        move |this, _, cx| {
                            method.clone_into(&mut this.draft.method);
                            cx.notify();
                        },
                    ));
                }
                menu
            });
        let address = TextField::new("chirp-address", &self.url)
            .size(FieldSize::Small)
            .flex_1()
            .min_w(zoomed(90.0));
        let send = if sending {
            Button::new("chirp-send", "Cancel")
                .kind(ButtonKind::Secondary)
                .size(FieldSize::Small)
                .icon(IconName::X)
                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
        } else {
            Button::new("chirp-send", "Send")
                .kind(ButtonKind::Primary)
                .size(FieldSize::Small)
                .icon(IconName::SendHorizontal)
                .tooltip("Send the Request")
                .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
        };
        h_flex()
            .flex_none()
            .h(zoomed(BAR_HEIGHT))
            .px(zoomed(10.0))
            .gap(zoomed(6.0))
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .bg(Hsla::from(color(
                cx.vireo_theme().colors.tab_inactive_background,
            )))
            .child(
                IconButton::new("chirp-rail", IconName::PanelLeft)
                    .size(FieldSize::Small)
                    .tooltip("History and Saved Requests")
                    .toggled(self.rail_open)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.rail_open = !this.rail_open;
                        cx.notify();
                    })),
            )
            .child(method)
            .child(address)
            .child(self.render_environment_picker(cx))
            .child(send)
            .child(self.render_more(cx))
            .into_any_element()
    }

    /// The button that names the environment and lets another be chosen; nothing when the
    /// folder has none.
    fn render_environment_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let hub = self.hub.read(cx);
        let names: Vec<String> = hub.environments.names().map(str::to_owned).collect();
        if names.is_empty() {
            return div().into_any_element();
        }
        let current = hub.environment.clone();
        let hub = self.hub.clone();
        let theme = cx.theme().clone();
        let label = current
            .clone()
            .unwrap_or_else(|| "No environment".to_owned());
        div()
            .id("chirp-environment")
            .h(zoomed(26.0))
            .px_2()
            .gap_1()
            .flex()
            .items_center()
            .flex_none()
            .rounded(theme.radius)
            .cursor_pointer()
            .text_size(zoomed(12.0))
            .text_color(if current.is_some() {
                theme.foreground
            } else {
                theme.muted_foreground
            })
            .hover(|style| style.bg(theme.list_hover))
            .child(Icon::new(IconName::Variable).small())
            .child(
                div()
                    .max_w(zoomed(90.0))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(label),
            )
            .dropdown_menu(move |_, _| {
                let mut menu = Menu::new().item(
                    MenuItem::new("No environment")
                        .checked(current.is_none())
                        .on_click({
                            let hub = hub.clone();
                            move |_, cx| hub.update(cx, |hub, cx| hub.choose(None, cx))
                        }),
                );
                for name in &names {
                    let chosen = current.as_deref() == Some(name.as_str());
                    let (hub, name) = (hub.clone(), name.clone());
                    menu = menu.item(MenuItem::new(name.clone()).checked(chosen).on_click(
                        move |_, cx| hub.update(cx, |hub, cx| hub.choose(Some(name.clone()), cx)),
                    ));
                }
                menu
            })
            .into_any_element()
    }

    /// The menu at the end of the bar: what the request can be turned into and how the engine
    /// goes about it.
    fn render_more(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let hub = self.hub.clone();
        let options = self.hub.read(cx).options.clone();
        div()
            .id("chirp-more")
            .child(
                IconButton::new("chirp-more-button", IconName::Ellipsis)
                    .size(FieldSize::Small)
                    .tooltip("More"),
            )
            .dropdown_menu(move |_, _| {
                let toggle =
                    |label: &'static str, on: bool, change: fn(&mut vireo_chirp::Options)| {
                        let hub = hub.clone();
                        MenuItem::new(label).checked(on).on_click(move |_, cx| {
                            hub.update(cx, |hub, cx| {
                                change(&mut hub.options);
                                cx.notify();
                            });
                        })
                    };
                Menu::new()
                    .item(
                        MenuItem::new("Save to Collection…")
                            .icon(IconName::Save)
                            .on_view(&this, |this, _, cx| this.save(cx)),
                    )
                    .item(
                        MenuItem::new("Copy as cURL")
                            .icon(IconName::Copy)
                            .on_view(&this, ChirpView::copy_curl),
                    )
                    .item(
                        MenuItem::new("Import cURL from Clipboard")
                            .icon(IconName::ClipboardPaste)
                            .on_view(&this, ChirpView::paste_curl),
                    )
                    .separator()
                    .item(toggle(
                        "Follow Redirects",
                        options.follow_redirects,
                        |options| {
                            options.follow_redirects = !options.follow_redirects;
                        },
                    ))
                    .item(toggle(
                        "Verify Certificates",
                        options.verify_tls,
                        |options| {
                            options.verify_tls = !options.verify_tls;
                        },
                    ))
                    .item(toggle("Keep Cookies", options.cookies, |options| {
                        options.cookies = !options.cookies;
                    }))
                    .item(
                        MenuItem::new("Clear Cookies")
                            .icon(IconName::Cookie)
                            .on_view(&this, |this, _, cx| {
                                this.hub.read(cx).session.clear_cookies();
                                cx.notify();
                            }),
                    )
            })
            .into_any_element()
    }

    /// The row of sections and the one that shows.
    pub(super) fn render_request(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let content = match self.section {
            Section::Params => Self::render_table(
                &self.params.clone(),
                "Parameters of the query. They are written into the address.",
            ),
            Section::Headers => {
                Self::render_table(&self.headers.clone(), "Headers sent with the request.")
            }
            Section::Body => self.render_request_body(cx),
            Section::Auth => self.render_auth(cx),
            Section::Environment => self.render_environment(cx),
        };
        let count = |section: Section| match section {
            Section::Params => self.params.read(cx).pairs(cx).len(),
            Section::Headers => self.headers.read(cx).pairs(cx).len(),
            Section::Body => usize::from(self.draft.body_kind != BodyKind::None),
            Section::Auth => usize::from(self.auth_kind != AuthKind::None),
            Section::Environment => self.variables.read(cx).pairs(cx).len(),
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
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .flex_none()
                    .h(zoomed(SECTION_HEIGHT))
                    .px_2()
                    .gap_1()
                    .items_center()
                    .child(tab(Section::Params, "Params", "chirp-section-params"))
                    .child(tab(Section::Headers, "Headers", "chirp-section-headers"))
                    .child(tab(Section::Body, "Body", "chirp-section-body"))
                    .child(tab(Section::Auth, "Auth", "chirp-section-auth"))
                    .child(tab(
                        Section::Environment,
                        "Environment",
                        "chirp-section-env",
                    )),
            )
            .child(div().h(vireo_ui::gpui::px(1.0)).w_full().bg(theme.border))
            .child(
                div().flex_1().min_h_0().child(scrolled(
                    div()
                        .id("chirp-request-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .child(content),
                    &self.scroll,
                )),
            )
            .into_any_element()
    }

    /// A table of rows under a line that says what it is for.
    fn render_table(
        table: &vireo_ui::gpui::Entity<super::table::PairTable>,
        note: &'static str,
    ) -> AnyElement {
        v_flex()
            .w_full()
            .px_2()
            .py_2()
            .gap_2()
            .child(table.clone())
            .child(note_line(note))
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
            BodyKind::None => note_line("This request has no body.").into_any_element(),
            BodyKind::Json | BodyKind::Text | BodyKind::Xml => div()
                .h(zoomed(220.0))
                .w_full()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .overflow_hidden()
                .child(self.body.clone())
                .into_any_element(),
            BodyKind::Form => v_flex()
                .gap_2()
                .child(self.form.clone())
                .child(note_line("Sent as application/x-www-form-urlencoded."))
                .into_any_element(),
            BodyKind::Multipart => v_flex()
                .gap_2()
                .child(self.parts.clone())
                .child(note_line("Sent as multipart/form-data. A value that starts with @ is the path of a file."))
                .into_any_element(),
            BodyKind::File => v_flex()
                .gap_2()
                .child(TextField::new("chirp-body-file", &self.file).size(FieldSize::Small))
                .child(note_line("The bytes of this file are the body. A relative path starts from the folder of the .http file, or of the project."))
                .into_any_element(),
        };
        v_flex()
            .w_full()
            .px_2()
            .py_2()
            .gap_2()
            .child(h_flex().gap_1().children(kinds))
            .child(content)
            .into_any_element()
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
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.auth_kind = kind;
                    cx.notify();
                }))
        });
        let field = |label: &'static str, id: &'static str, input: &vireo_ui::gpui::Entity<_>| {
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .w(zoomed(LABEL_WIDTH))
                        .flex_none()
                        .text_size(zoomed(12.0))
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                )
                .child(TextField::new(id, input).size(FieldSize::Small).flex_1())
        };
        let fields: AnyElement = match self.auth_kind {
            AuthKind::None => note_line("This request sends no credentials.").into_any_element(),
            AuthKind::Bearer => v_flex()
                .gap_2()
                .child(field("Token", "chirp-auth-token", &self.auth_a))
                .child(note_line("Sent as Authorization: Bearer <token>."))
                .into_any_element(),
            AuthKind::Basic => v_flex()
                .gap_2()
                .child(field("User", "chirp-auth-user", &self.auth_a))
                .child(field("Password", "chirp-auth-password", &self.auth_b))
                .child(note_line(
                    "Sent as Authorization: Basic, with the user and the password encoded.",
                ))
                .into_any_element(),
            AuthKind::ApiKey => v_flex()
                .gap_2()
                .child(field("Name", "chirp-auth-name", &self.auth_a))
                .child(field("Value", "chirp-auth-value", &self.auth_b))
                .child(
                    h_flex()
                        .gap_1()
                        .child(div().w(zoomed(LABEL_WIDTH)).flex_none())
                        .child(
                            TabItem::new("chirp-key-header")
                                .shape(TabShape::Pill)
                                .label("In a header")
                                .selected(!self.in_query)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.in_query = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            TabItem::new("chirp-key-query")
                                .shape(TabShape::Pill)
                                .label("In the query")
                                .selected(self.in_query)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.in_query = true;
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        };
        v_flex()
            .w_full()
            .px_2()
            .py_2()
            .gap_3()
            .child(h_flex().gap_1().children(kinds))
            .child(fields)
            .into_any_element()
    }

    fn render_environment(&self, cx: &mut Context<Self>) -> AnyElement {
        let hub = self.hub.read(cx);
        let names: Vec<String> = hub.environments.names().map(str::to_owned).collect();
        let current = hub.environment.clone();
        let has_folder = hub.root.is_some();
        let theme = cx.theme().clone();
        let choices = std::iter::once(None)
            .chain(names.iter().cloned().map(Some))
            .enumerate()
            .map(|(index, name): (usize, Option<String>)| {
                let selected = name == current;
                let label = name.clone().unwrap_or_else(|| "None".to_owned());
                let hub = self.hub.clone();
                TabItem::new(("chirp-environment-choice", index))
                    .shape(TabShape::Pill)
                    .label(label)
                    .selected(selected)
                    .on_click(move |_, _, cx| {
                        hub.update(cx, |hub, cx| hub.choose(name.clone(), cx));
                    })
            });
        let note = if names.is_empty() {
            if has_folder {
                "No environments yet. Put them in http-client.env.json (and private ones in http-client.private.env.json) in .vireo/requests or in the folder."
            } else {
                "Open a folder to use environments: http-client.env.json names them."
            }
        } else {
            "The variables of the environment are the ones {{name}} in the request is filled from."
        };
        v_flex()
            .w_full()
            .px_2()
            .py_2()
            .gap_3()
            .when(!names.is_empty(), |column| {
                column.child(h_flex().gap_1().flex_wrap().children(choices))
            })
            .child(note_line(note))
            .child(
                div()
                    .text_size(zoomed(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child("Variables of this request"),
            )
            .child(self.variables.clone())
            .child(note_line(
                "They win over the environment's, and lose to the ones the .http file declares.",
            ))
            .into_any_element()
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
        cx.notify();
    }
}

/// A line of small muted text under a control.
pub(super) fn note_line(text: &'static str) -> impl IntoElement {
    div()
        .px_1()
        .text_size(zoomed(11.5))
        .child(text)
        .opacity(0.65)
}
