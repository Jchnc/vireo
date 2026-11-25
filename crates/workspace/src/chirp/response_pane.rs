//! The lower half of the tab: what the server said.

use vireo_chirp::SendError;
use vireo_chirp::view::{self, Kind, Outcome, PRETTY_LIMIT, SHOWN_LIMIT};
use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img,
    px,
};
use vireo_ui::list::{TabItem, TabShape};
use vireo_ui::loading::Loading;
use vireo_ui::zoom::zoomed;
use vireo_ui::{ActiveVireoTheme as _, color, scrolled};

use super::request_pane::note_line;
use super::view::{Answer, ChirpView, Mode, Phase, Reply};

/// Height of the line of status, time and size.
const STATUS_HEIGHT: f32 = 34.0;
/// Height of the row of sections.
const SECTION_HEIGHT: f32 = 30.0;
/// Width of the column of header names.
const NAME_WIDTH: f32 = 180.0;

/// The color a status is written in.
fn status_color(status: u16, cx: &vireo_ui::gpui::App) -> Hsla {
    let colors = &cx.vireo_theme().colors;
    Hsla::from(color(match Outcome::of(status) {
        Outcome::Success => colors.success,
        Outcome::Redirect | Outcome::Informational => colors.accent,
        Outcome::ClientError => colors.warning,
        Outcome::ServerError => colors.error,
    }))
}

impl ChirpView {
    pub(super) fn render_response(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let body = match &self.phase {
            Phase::Idle => centered(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child("Send a request to see what comes back."),
                    )
                    .child(
                        div()
                            .text_size(zoomed(11.5))
                            .text_color(theme.muted_foreground.opacity(0.7))
                            .child(
                                "Ctrl+Enter sends it, from here or from a line of a .http file.",
                            ),
                    ),
            ),
            Phase::Sending => centered(Loading::new("Waiting for the server")),
            Phase::Failed(message) => self.render_failure(message, cx),
            Phase::Streaming { head, open } => self.render_stream(head, *open, cx),
            Phase::Done(answer) => self.render_answer(answer, cx),
        };
        div().size_full().child(body).into_any_element()
    }

    fn render_failure(&self, message: &str, cx: &mut Context<Self>) -> AnyElement {
        let cancelled = message == SendError::Cancelled.to_string();
        let title = if cancelled { "Cancelled" } else { "No answer" };
        let colors = cx.vireo_theme().colors.clone();
        let theme = cx.theme().clone();
        centered(
            v_flex()
                .max_w(zoomed(520.0))
                .items_center()
                .gap_2()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_color(Hsla::from(color(colors.error)))
                        .child(vireo_ui::gpui::component::Icon::new(IconName::CircleX))
                        .child(div().font_weight(FontWeight::MEDIUM).child(title)),
                )
                .when(!cancelled, |column| {
                    column.child(
                        div()
                            .text_center()
                            .text_color(theme.foreground)
                            .child(message.to_owned()),
                    )
                })
                .when(!self.unresolved.is_empty(), |column| {
                    column.child(self.render_unresolved(cx))
                }),
        )
    }

    /// The names of the variables that were not filled in.
    fn render_unresolved(&self, cx: &mut Context<Self>) -> AnyElement {
        let warning = Hsla::from(color(cx.vireo_theme().colors.warning));
        h_flex()
            .px_3()
            .h(zoomed(26.0))
            .gap_2()
            .items_center()
            .text_size(zoomed(12.0))
            .text_color(warning)
            .child(vireo_ui::gpui::component::Icon::new(
                IconName::TriangleAlert,
            ))
            .child(format!(
                "Not filled in: {}",
                self.unresolved
                    .iter()
                    .map(|name| format!("{{{{{name}}}}}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
            .into_any_element()
    }

    fn render_stream(
        &self,
        head: &vireo_chirp::Head,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let rows: Vec<AnyElement> = self
            .stream
            .iter()
            .enumerate()
            .map(|(index, event)| {
                h_flex()
                    .id(("chirp-event", index))
                    .px_3()
                    .py_1()
                    .gap_3()
                    .items_start()
                    .border_b_1()
                    .border_color(theme.border.opacity(0.4))
                    .child(
                        div()
                            .w(zoomed(90.0))
                            .flex_none()
                            .text_size(zoomed(11.5))
                            .text_color(theme.muted_foreground)
                            .child(event.name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(mono.clone())
                            .text_size(zoomed(12.5))
                            .child(event.data.clone()),
                    )
                    .into_any_element()
            })
            .collect();
        let waiting = rows.is_empty();
        v_flex()
            .size_full()
            .child(Self::render_status(head.status, &head.reason, None, cx))
            .child(
                h_flex()
                    .h(zoomed(SECTION_HEIGHT))
                    .px_3()
                    .gap_2()
                    .items_center()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(if open {
                        Loading::new(format!("Receiving events, {} so far", self.stream.len()))
                            .into_any_element()
                    } else {
                        div()
                            .child(format!("Stopped after {} events", self.stream.len()))
                            .into_any_element()
                    }),
            )
            .child(div().flex_1().min_h_0().child(if waiting {
                centered(note_line("Nothing has arrived yet."))
            } else {
                scrolled(
                    div()
                        .id("chirp-events")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.reply_scroll)
                        .children(rows),
                    &self.reply_scroll,
                )
                .into_any_element()
            }))
            .into_any_element()
    }

    /// The line with the status, the time and the size of an answer.
    fn render_status(
        status: u16,
        reason: &str,
        answer: Option<&Answer>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let tint = status_color(status, cx);
        let detail = |text: String| {
            div()
                .text_size(zoomed(12.0))
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let mut row = h_flex()
            .flex_none()
            .h(zoomed(STATUS_HEIGHT))
            .px_3()
            .gap_3()
            .items_center()
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(div().size(px(7.0)).rounded_full().bg(tint))
                    .child(
                        div()
                            .text_size(zoomed(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tint)
                            .child(format!("{status} {reason}").trim_end().to_owned()),
                    ),
            );
        if let Some(answer) = answer {
            let response = &answer.response;
            let size = view::size(response.body.len() as u64);
            row = row
                .child(detail(view::duration(response.elapsed)))
                .child(detail(if response.truncated {
                    format!("{size}, cut")
                } else {
                    size
                }))
                .when_some(response.head.media_type(), |row, kind| {
                    row.child(detail(kind))
                })
                .when(!response.head.hops.is_empty(), |row| {
                    row.child(detail(format!("{} redirects", response.head.hops.len())))
                })
                .when_some(response.interrupted.clone(), |row, why| {
                    row.child(
                        div()
                            .text_size(zoomed(12.0))
                            .text_color(Hsla::from(color(cx.vireo_theme().colors.warning)))
                            .child(why),
                    )
                });
        }
        row.child(div().flex_1())
            .when(answer.is_some(), |row| {
                row.child(
                    IconButton::new("chirp-copy-body", IconName::Copy)
                        .size(FieldSize::Small)
                        .tooltip("Copy the Body")
                        .on_click(cx.listener(|this, _, window, cx| this.copy_body(window, cx))),
                )
                .child(
                    IconButton::new("chirp-save-body", IconName::Download)
                        .size(FieldSize::Small)
                        .tooltip("Save the Body to a File")
                        .on_click(cx.listener(|this, _, window, cx| this.save_body(window, cx))),
                )
            })
            .into_any_element()
    }

    fn render_answer(&self, answer: &Answer, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let head = &answer.response.head;
        let cookies = self.hub.read(cx).session.cookies().len();
        let content = match self.reply {
            Reply::Body => self.render_reply_body(answer, cx),
            Reply::Headers => self.render_headers(answer, cx),
            Reply::Cookies => self.render_cookies(cx),
        };
        let status_row = Self::render_status(head.status, &head.reason, Some(answer), cx);
        let unresolved_row = (!self.unresolved.is_empty()).then(|| self.render_unresolved(cx));
        let tab = |reply: Reply, label: String, id: &'static str| {
            TabItem::new(id)
                .shape(TabShape::Pill)
                .label(label)
                .selected(self.reply == reply)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.reply = reply;
                    cx.notify();
                }))
        };
        let mode = |mode: Mode, label: &'static str, id: &'static str| {
            TabItem::new(id)
                .shape(TabShape::Pill)
                .label(label)
                .selected(self.mode == mode)
                .on_click(cx.listener(move |this, _, window, cx| this.set_mode(mode, window, cx)))
        };
        // A picture is previewed; text is laid out or as it came.
        let modes: Vec<TabItem> = if self.reply != Reply::Body {
            Vec::new()
        } else if answer.image.is_some() {
            vec![mode(Mode::Preview, "Preview", "chirp-mode-preview")]
        } else if answer.text.is_some() || answer.pretty.is_some() {
            let layout = matches!(answer.kind, Kind::Json | Kind::Xml | Kind::Html);
            let mut modes = Vec::new();
            if layout && !answer.unformatted() {
                modes.push(mode(Mode::Pretty, "Pretty", "chirp-mode-pretty"));
            }
            modes.push(mode(Mode::Raw, "Raw", "chirp-mode-raw"));
            modes
        } else {
            Vec::new()
        };
        v_flex()
            .size_full()
            .child(status_row)
            .children(unresolved_row)
            .child(
                h_flex()
                    .flex_none()
                    .h(zoomed(SECTION_HEIGHT))
                    .px_2()
                    .gap_1()
                    .items_center()
                    .child(tab(Reply::Body, "Body".to_owned(), "chirp-reply-body"))
                    .child(tab(
                        Reply::Headers,
                        format!("Headers {}", head.headers.len()),
                        "chirp-reply-headers",
                    ))
                    .child(tab(
                        Reply::Cookies,
                        if cookies > 0 {
                            format!("Cookies {cookies}")
                        } else {
                            "Cookies".to_owned()
                        },
                        "chirp-reply-cookies",
                    ))
                    .child(div().flex_1())
                    .children(modes),
            )
            .child(div().h(px(1.0)).w_full().bg(theme.border))
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element()
    }

    fn render_reply_body(&self, answer: &Answer, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let size = view::size(answer.response.body.len() as u64);
        if answer.response.body.is_empty() {
            return centered(note_line("The answer has no body."));
        }
        if answer.too_large() {
            return Self::render_too_large(&size, cx);
        }
        if self.mode == Mode::Preview
            && let Some(image) = &answer.image
        {
            return div()
                .size_full()
                .p_4()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    img(image.clone())
                        .max_w_full()
                        .max_h_full()
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element();
        }
        let viewer = match self.mode {
            Mode::Pretty => answer.pretty_view.clone(),
            Mode::Raw | Mode::Preview => answer.raw_view.clone(),
        };
        match viewer {
            Some(viewer) => v_flex()
                .size_full()
                .when(
                    answer.unformatted() && answer.kind != Kind::Text,
                    |column| {
                        column.child(
                            div()
                                .px_3()
                                .h(zoomed(24.0))
                                .flex()
                                .items_center()
                                .text_size(zoomed(11.5))
                                .text_color(theme.muted_foreground)
                                .child(format!(
                                    "Shown as it came: over {} is not laid out.",
                                    view::size(PRETTY_LIMIT as u64)
                                )),
                        )
                    },
                )
                .when(answer.forced, |column| {
                    column.child(
                        div()
                            .px_3()
                            .h(zoomed(24.0))
                            .flex()
                            .items_center()
                            .text_size(zoomed(11.5))
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "The first {} of {size}.",
                                view::size(SHOWN_LIMIT as u64)
                            )),
                    )
                })
                .child(div().flex_1().min_h_0().child(viewer))
                .into_any_element(),
            None if answer.formatting => centered(Loading::new("Laying the body out")),
            None => Self::render_binary(&size, cx),
        }
    }

    /// What stands in place of a body that is over the limit.
    fn render_too_large(size: &str, cx: &mut Context<Self>) -> AnyElement {
        centered(
            v_flex()
                .items_center()
                .gap_3()
                .child(div().child(format!(
                    "This body is {size}. That is too much to show here."
                )))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("chirp-large-save", "Save to a file")
                                .kind(ButtonKind::Primary)
                                .size(FieldSize::Small)
                                .icon(IconName::Download)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_body(window, cx);
                                })),
                        )
                        .child(
                            Button::new("chirp-large-show", "Show the first 8 MB")
                                .kind(ButtonKind::Secondary)
                                .size(FieldSize::Small)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.show_anyway(window, cx);
                                })),
                        ),
                ),
        )
    }

    /// What stands in place of a body that is not text.
    fn render_binary(size: &str, cx: &mut Context<Self>) -> AnyElement {
        centered(
            v_flex()
                .items_center()
                .gap_3()
                .child(div().child(format!("The body is {size} of binary data.")))
                .child(
                    Button::new("chirp-binary-save", "Save to a file")
                        .kind(ButtonKind::Primary)
                        .size(FieldSize::Small)
                        .icon(IconName::Download)
                        .on_click(cx.listener(|this, _, window, cx| this.save_body(window, cx))),
                ),
        )
    }

    fn render_headers(&self, answer: &Answer, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let head = &answer.response.head;
        let rows = head.headers.iter().enumerate().map(|(index, header)| {
            h_flex()
                .id(("chirp-header", index))
                .px_3()
                .py_1()
                .gap_3()
                .items_start()
                .border_b_1()
                .border_color(theme.border.opacity(0.4))
                .child(
                    div()
                        .w(zoomed(NAME_WIDTH))
                        .flex_none()
                        .text_size(zoomed(12.5))
                        .text_color(theme.muted_foreground)
                        .child(header.name.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(zoomed(12.5))
                        .child(header.value.clone()),
                )
        });
        let hops = head.hops.iter().enumerate().map(|(index, hop)| {
            h_flex()
                .id(("chirp-hop", index))
                .px_3()
                .py_1()
                .gap_3()
                .text_size(zoomed(12.5))
                .child(
                    div()
                        .w(zoomed(NAME_WIDTH))
                        .flex_none()
                        .text_color(status_color(hop.status, cx))
                        .child(format!("{} redirect", hop.status)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(format!("{} → {}", hop.url, hop.location)),
                )
        });
        scrolled(
            div()
                .id("chirp-headers-scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.reply_scroll)
                .child(
                    v_flex()
                        .w_full()
                        .pb_4()
                        .child(
                            h_flex()
                                .px_3()
                                .h(zoomed(28.0))
                                .items_center()
                                .justify_between()
                                .text_size(zoomed(11.5))
                                .text_color(theme.muted_foreground)
                                .child(format!("{} · {}", head.version, head.url))
                                .child(
                                    IconButton::new("chirp-copy-headers", IconName::Copy)
                                        .size(FieldSize::Small)
                                        .tooltip("Copy the Headers")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.copy_headers(window, cx);
                                        })),
                                ),
                        )
                        .children(hops)
                        .children(rows),
                ),
            &self.reply_scroll,
        )
        .into_any_element()
    }

    fn render_cookies(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let cookies = self.hub.read(cx).session.cookies();
        if cookies.is_empty() {
            return centered(note_line("The session holds no cookies."));
        }
        let rows = cookies.iter().enumerate().map(|(index, cookie)| {
            let flags = [
                (!cookie.host_only).then_some("domain"),
                cookie.secure.then_some("secure"),
                cookie.expires.is_none().then_some("session"),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            h_flex()
                .id(("chirp-cookie", index))
                .px_3()
                .py_1()
                .gap_3()
                .items_start()
                .border_b_1()
                .border_color(theme.border.opacity(0.4))
                .text_size(zoomed(12.5))
                .child(
                    div()
                        .w(zoomed(NAME_WIDTH))
                        .flex_none()
                        .text_color(theme.muted_foreground)
                        .child(cookie.name.clone()),
                )
                .child(div().flex_1().min_w_0().child(cookie.value.clone()))
                .child(
                    div()
                        .flex_none()
                        .text_size(zoomed(11.5))
                        .text_color(theme.muted_foreground)
                        .child(format!("{}{} {flags}", cookie.domain, cookie.path)),
                )
        });
        scrolled(
            div()
                .id("chirp-cookies-scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.reply_scroll)
                .child(
                    v_flex()
                        .w_full()
                        .pb_4()
                        .child(
                            h_flex()
                                .px_3()
                                .h(zoomed(28.0))
                                .items_center()
                                .justify_end()
                                .child(
                                    Button::new("chirp-clear-cookies", "Clear")
                                        .kind(ButtonKind::Ghost)
                                        .size(FieldSize::Small)
                                        .icon(IconName::Trash)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.hub.read(cx).session.clear_cookies();
                                            cx.notify();
                                        })),
                                ),
                        )
                        .children(rows),
                ),
            &self.reply_scroll,
        )
        .into_any_element()
    }
}

/// `content` in the middle of what is left of the pane.
fn centered(content: impl IntoElement) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .child(content)
        .into_any_element()
}
