//! The bar over the request: the method, the address, the environment it is sent in, and the
//! buttons that save and send it.

use vireo_chirp::draft::METHODS;
use vireo_chirp::{Dynamic, Piece, Variables, expand, pieces};
use vireo_ui::form::{Button, ButtonKind, FieldFrame, FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, Window, div,
};
use vireo_ui::menu::{DropdownMenuExt as _, Menu, MenuItem};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::{crisp, zoomed};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::view::{ChirpEvent, ChirpView};

/// The width under which the bar takes two rows.
const NARROW: f32 = 520.0;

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

/// What a variable of the address is worth, for the tip of its chip.
struct Worth {
    /// What the tip says.
    label: String,
    /// More, under it.
    detail: String,
    /// Whether the name is known, which decides the color of the chip.
    known: bool,
}

/// What `{{name}}` comes to with `variables`.
fn worth(name: &str, variables: &Variables) -> Worth {
    if name.starts_with('$') {
        let made = expand(&format!("{{{{{name}}}}}"), variables, &mut Dynamic::new());
        return Worth {
            label: made.text,
            detail: "Made up again each time the request is sent".to_owned(),
            known: made.unresolved.is_empty(),
        };
    }
    let value = expand(&format!("{{{{{name}}}}}"), variables, &mut Dynamic::new());
    if value.unresolved.is_empty() {
        Worth {
            label: value.text,
            detail: format!("The value of {name}"),
            known: true,
        }
    } else {
        Worth {
            label: "Not defined".to_owned(),
            detail: format!(
                "Give {name} a value in the environment, or under Variables in this request"
            ),
            known: false,
        }
    }
}

impl ChirpView {
    pub(super) fn render_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let width = f32::from(self.area.get().width);
        let narrow = width > 0.0 && width < NARROW * vireo_ui::zoom::factor();
        let method = self.render_method(cx);
        let address = self.render_address(window, cx);
        let actions = h_flex()
            .flex_none()
            .gap_1()
            .items_center()
            .child(self.render_environment_picker(cx))
            .child(self.render_save(cx))
            .child(self.render_send(cx))
            .child(self.render_more(cx));
        let bar = v_flex()
            .flex_none()
            .px(zoomed(10.0))
            .py(zoomed(8.0))
            .gap(zoomed(6.0))
            .border_b_1()
            .border_color(theme.border);
        if narrow {
            bar.child(
                h_flex()
                    .gap(zoomed(6.0))
                    .items_center()
                    .child(method)
                    .child(address),
            )
            .child(h_flex().justify_end().child(actions))
            .into_any_element()
        } else {
            bar.child(
                h_flex()
                    .gap(zoomed(6.0))
                    .items_center()
                    .child(method)
                    .child(address)
                    .child(actions),
            )
            .into_any_element()
        }
    }

    /// The method, as a chip tinted in its color, which opens the list of them.
    fn render_method(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let current = self.draft.method.clone();
        let tint = method_color(&current, cx);
        div()
            .id("chirp-method")
            .h(crisp(FieldSize::Medium.height()))
            .px_2()
            .gap_1()
            .flex()
            .items_center()
            .flex_none()
            .rounded(theme.radius)
            .bg(tint.opacity(0.13))
            .cursor_pointer()
            .hover(|style| style.bg(tint.opacity(0.2)))
            .child(
                div()
                    .min_w(zoomed(42.0))
                    .text_size(zoomed(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tint)
                    .child(current.clone()),
            )
            .child(Icon::new(IconName::ChevronDown).small().text_color(tint))
            .dropdown_menu(move |_, cx| {
                let mut menu = Menu::new();
                for method in METHODS {
                    let chosen = current == method;
                    let swatch = method_color(method, cx);
                    menu = menu.item(
                        MenuItem::new(method)
                            .checked(chosen)
                            .swatch(swatch)
                            .on_view(&this, move |this, _, cx| {
                                method.clone_into(&mut this.draft.method);
                                this.edited(cx);
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }

    /// The address: a field to type in, or, when it names variables and is not being typed in,
    /// the same text with each variable marked and a tip that says what it comes to.
    fn render_address(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let field = TextField::new("chirp-address", &self.url)
            .size(FieldSize::Medium)
            .flex_1()
            .min_w(zoomed(120.0));
        let text = self.url.read(cx).value().to_string();
        let parts = pieces(&text);
        let names_variables = parts
            .iter()
            .any(|part| matches!(part, Piece::Variable { .. }));
        let handle = self.url.focus_handle(cx);
        if handle.is_focused(window) || !names_variables {
            return field.into_any_element();
        }
        let variables = self.variables_now(cx);
        let colors = cx.vireo_theme().colors.clone();
        let theme = cx.theme().clone();
        let chips = parts.iter().enumerate().map(|(at, part)| match part {
            Piece::Text(text) => div().child((*text).to_owned()).into_any_element(),
            Piece::Variable { written, name } => {
                let worth = worth(name, &variables);
                let tint = Hsla::from(color(if worth.known {
                    colors.accent
                } else {
                    colors.warning
                }));
                let chip = div()
                    .id(("chirp-variable", at))
                    .px_1()
                    .rounded(theme.radius)
                    .bg(tint.opacity(0.16))
                    .text_color(tint)
                    .child((*written).to_owned());
                Tipped::new(
                    ("chirp-variable-tip", at),
                    Tip::new(worth.label).monospace().detail(worth.detail),
                    chip,
                )
                .into_any_element()
            }
        });
        FieldFrame::new("chirp-address-shown")
            .size(FieldSize::Medium)
            .focus_on_press(handle)
            .flex_1()
            .min_w(zoomed(120.0))
            .child(
                h_flex()
                    .size_full()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(zoomed(FieldSize::Medium.text()))
                    .children(chips),
            )
            .into_any_element()
    }

    fn render_save(&self, cx: &mut Context<Self>) -> AnyElement {
        let dirty = self.is_dirty(cx);
        IconButton::new("chirp-save", IconName::Save)
            .size(FieldSize::Medium)
            .toggled(dirty)
            .tooltip(format!(
                "{} ({})",
                if dirty {
                    "Save the Changes"
                } else {
                    "Save the Request"
                },
                vireo_ui::primary("Ctrl+S")
            ))
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
            .into_any_element()
    }

    /// The button that sends the request, which turns into one that stops it.
    fn render_send(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.sending.is_some() {
            Button::new("chirp-send", "Cancel")
                .kind(ButtonKind::Secondary)
                .size(FieldSize::Medium)
                .icon(IconName::X)
                .tooltip("Stop the Request (Esc)")
                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
                .into_any_element()
        } else {
            Button::new("chirp-send", "Send")
                .kind(ButtonKind::Primary)
                .size(FieldSize::Medium)
                .icon(IconName::SendHorizontal)
                .tooltip(format!(
                    "Send the Request ({})",
                    vireo_ui::primary("Ctrl+Enter")
                ))
                .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
                .into_any_element()
        }
    }

    /// The chip that names the environment and lets another be chosen.
    fn render_environment_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let hub = self.hub.read(cx);
        let names: Vec<String> = hub.environments.names().map(str::to_owned).collect();
        let current = hub.environment.clone();
        let has_folder = hub.root.is_some();
        let hub = self.hub.clone();
        let this = cx.entity().downgrade();
        let theme = cx.theme().clone();
        let compact = self.compact();
        let chosen = current.is_some();
        let label = current
            .clone()
            .unwrap_or_else(|| "No environment".to_owned());
        div()
            .id("chirp-environment")
            .h(crisp(FieldSize::Medium.height()))
            .px_2()
            .gap_1p5()
            .flex()
            .items_center()
            .flex_none()
            .rounded(theme.radius)
            .cursor_pointer()
            .text_size(zoomed(12.0))
            .text_color(if chosen {
                theme.foreground
            } else {
                theme.muted_foreground
            })
            .hover(|style| style.bg(theme.list_hover))
            .child(Icon::new(IconName::Layers).small().text_color(if chosen {
                Hsla::from(color(cx.vireo_theme().colors.success))
            } else {
                theme.muted_foreground
            }))
            .when(!compact, |chip| {
                chip.child(
                    div()
                        .max_w(zoomed(110.0))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(label),
                )
                .child(
                    Icon::new(IconName::ChevronDown)
                        .small()
                        .text_color(theme.muted_foreground),
                )
            })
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
                if has_folder {
                    menu = menu.separator().item(
                        MenuItem::new(if names.is_empty() {
                            "Set Up Environments…"
                        } else {
                            "Edit Environments…"
                        })
                        .icon(IconName::FileCode)
                        .on_view(&this, ChirpView::open_environment_file),
                    );
                }
                menu
            })
            .into_any_element()
    }

    /// Opens the file of the environments, which is made first when there is none.
    fn open_environment_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let making = self
            .hub
            .update(cx, super::hub::Hub::create_environment_file);
        cx.spawn_in(window, async move |this, cx| match making.await {
            Ok(path) => {
                let _ = this.update(cx, |_, cx| cx.emit(ChirpEvent::Open { path, line: 0 }));
            }
            Err(error) => {
                let _ = this.update_in(cx, |_, window, cx| {
                    use vireo_ui::gpui::component::WindowExt as _;
                    window.push_notification(
                        vireo_ui::toast::Toast::error(error.to_string())
                            .title("The environments were not opened"),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// The menu at the end of the bar: what the request can be turned into, how the engine goes
    /// about it, and how the tab is laid out.
    fn render_more(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let hub = self.hub.clone();
        let (options, side_by_side) = {
            let hub = self.hub.read(cx);
            (hub.options.clone(), hub.split.side_by_side)
        };
        IconButton::new("chirp-more-button", IconName::Ellipsis)
            .size(FieldSize::Medium)
            .tooltip("More")
            .dropdown("chirp-more", move |_, _| {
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
                        MenuItem::new("Save as…")
                            .icon(IconName::Save)
                            .on_view(&this, |this, _, cx| this.save_as(cx)),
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
                    .item(
                        MenuItem::new("Answer Beside the Request")
                            .icon(IconName::Columns2)
                            .checked(side_by_side)
                            .on_view(&this, |this, _, cx| this.toggle_layout(cx)),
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
}
