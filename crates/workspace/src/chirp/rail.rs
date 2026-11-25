//! The list beside the request: what was sent, and what is saved.

use vireo_chirp::view::{self, Outcome};
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use vireo_ui::list::{TabItem, TabShape};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;
use vireo_ui::{ActiveVireoTheme as _, color, scrolled};

use super::request_pane::{method_color, note_line};
use super::view::{ChirpEvent, ChirpView, Origin, Rail};

/// How wide the list is.
pub(super) const WIDTH: f32 = 236.0;
/// How high a row is.
const ROW_HEIGHT: f32 = 28.0;
/// How wide the column of methods is.
const METHOD_WIDTH: f32 = 44.0;

/// The address without its scheme, which says nothing in a list.
fn short(url: &str) -> &str {
    url.split_once("://").map_or(url, |(_, rest)| rest)
}

/// A method in the short form a list can hold.
fn abbreviated(method: &str) -> &str {
    match method {
        "DELETE" => "DEL",
        "OPTIONS" => "OPT",
        "PATCH" => "PATCH",
        other => other,
    }
}

impl ChirpView {
    pub(super) fn render_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let selected = self.rail;
        let tab = |cx: &mut Context<Self>, rail: Rail, label: &'static str, id: &'static str| {
            TabItem::new(id)
                .shape(TabShape::Pill)
                .label(label)
                .selected(selected == rail)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.rail = rail;
                    cx.notify();
                }))
        };
        let (history_tab, saved_tab) = (
            tab(cx, Rail::History, "History", "chirp-rail-history"),
            tab(cx, Rail::Saved, "Saved", "chirp-rail-saved"),
        );
        let action: AnyElement = match self.rail {
            Rail::History => IconButton::new("chirp-clear-history", IconName::Trash)
                .size(FieldSize::Small)
                .tooltip("Clear the History")
                .disabled(self.hub.read(cx).history.items().is_empty())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.hub.update(cx, super::hub::Hub::clear_history);
                }))
                .into_any_element(),
            Rail::Saved => IconButton::new("chirp-reload-saved", IconName::RefreshCw)
                .size(FieldSize::Small)
                .tooltip("Read the Folder Again")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.hub.update(cx, super::hub::Hub::reload);
                }))
                .into_any_element(),
        };
        let list = match self.rail {
            Rail::History => self.render_history(cx),
            Rail::Saved => self.render_saved(cx),
        };
        v_flex()
            .w(zoomed(WIDTH))
            .flex_none()
            .h_full()
            .border_r_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .flex_none()
                    .h(zoomed(36.0))
                    .px_2()
                    .gap_1()
                    .items_center()
                    .child(history_tab)
                    .child(saved_tab)
                    .child(div().flex_1())
                    .child(action),
            )
            .child(
                div().flex_1().min_h_0().child(scrolled(
                    div()
                        .id("chirp-rail-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.rail_scroll)
                        .child(list),
                    &self.rail_scroll,
                )),
            )
            .into_any_element()
    }

    fn render_history(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let hub = self.hub.read(cx);
        if hub.history.items().is_empty() {
            return div()
                .p_3()
                .child(note_line("Requests you send are listed here."))
                .into_any_element();
        }
        let rows = hub.history.items().iter().enumerate().map(|(index, item)| {
            let request = item.request.clone();
            let tint = method_color(&request.method, cx);
            let status = item.status.map(|status| {
                let colors = &cx.vireo_theme().colors;
                (
                    status,
                    color(match Outcome::of(status) {
                        Outcome::Success => colors.success,
                        Outcome::Redirect | Outcome::Informational => colors.accent,
                        Outcome::ClientError => colors.warning,
                        Outcome::ServerError => colors.error,
                    }),
                )
            });
            let tip = format!(
                "{} {}{}",
                request.method,
                request.url,
                item.status.map_or_else(
                    || item
                        .error
                        .clone()
                        .map(|error| format!("\n{error}"))
                        .unwrap_or_default(),
                    |status| format!(
                        "\n{status} in {} ms, {}",
                        item.elapsed_ms,
                        view::size(item.size)
                    ),
                )
            );
            let row = h_flex()
                .id(("chirp-history", index))
                .group("chirp-history-row")
                .h(zoomed(ROW_HEIGHT))
                .px_2()
                .gap_2()
                .items_center()
                .cursor_pointer()
                .hover(|style| style.bg(theme.list_hover))
                .child(
                    div()
                        .w(zoomed(METHOD_WIDTH))
                        .flex_none()
                        .text_size(zoomed(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tint)
                        .child(abbreviated(&request.method).to_owned()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(zoomed(12.0))
                        .child(short(&request.url).to_owned()),
                )
                .child(match status {
                    Some((status, tint)) => div()
                        .flex_none()
                        .text_size(zoomed(11.0))
                        .text_color(tint)
                        .child(status.to_string()),
                    None => div().flex_none().child(
                        Icon::new(IconName::CircleX)
                            .small()
                            .text_color(theme.muted_foreground),
                    ),
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.load(&request, None, None, window, cx);
                }));
            Tipped::new(("chirp-history-tip", index), Tip::new(tip), row)
        });
        v_flex().w_full().py_1().children(rows).into_any_element()
    }

    /// The row that names a collection, with the button that opens its file.
    fn render_collection(
        at: usize,
        collection: &vireo_chirp::collection::Collection,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let path = collection.path.clone();
        h_flex()
            .id(("chirp-collection", at))
            .h(zoomed(ROW_HEIGHT))
            .px_2()
            .gap_1p5()
            .items_center()
            .text_size(zoomed(12.0))
            .font_weight(FontWeight::MEDIUM)
            .child(
                Icon::new(IconName::FolderOpen)
                    .small()
                    .text_color(theme.muted_foreground),
            )
            .child(div().flex_1().min_w_0().child(collection.name.clone()))
            .child(
                IconButton::new(("chirp-open-collection", at), IconName::FileCode)
                    .size(FieldSize::Small)
                    .tooltip("Open as a .http File")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ChirpEvent::Open {
                            path: path.clone(),
                            line: 0,
                        });
                    })),
            )
            .into_any_element()
    }

    fn render_saved(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (root, collections) = {
            let hub = self.hub.read(cx);
            (hub.root.clone(), hub.collections.clone())
        };
        if root.is_none() {
            return div()
                .p_3()
                .child(note_line("Open a folder to keep requests in it."))
                .into_any_element();
        }
        if collections.is_empty() {
            return div()
                .p_3()
                .child(note_line(
                    "Requests you save are kept in .vireo/requests, as .http files you can edit and commit.",
                ))
                .into_any_element();
        }
        let mut column = v_flex().w_full().py_1();
        for (at, collection) in collections.iter().enumerate() {
            let name = collection.name.clone();
            column = column.child(Self::render_collection(at, collection, cx));
            for (index, saved) in collection.requests.iter().enumerate() {
                let saved = saved.clone();
                let file = collection.path.clone();
                let from = (name.clone(), saved.title.clone().unwrap_or_default());
                let tint = method_color(&saved.request.method, cx);
                column = column.child(
                    h_flex()
                        .id(("chirp-saved", at * 1000 + index))
                        .h(zoomed(ROW_HEIGHT))
                        .pl_5()
                        .pr_2()
                        .gap_2()
                        .items_center()
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.list_hover))
                        .child(
                            div()
                                .w(zoomed(METHOD_WIDTH - 8.0))
                                .flex_none()
                                .text_size(zoomed(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tint)
                                .child(abbreviated(&saved.request.method).to_owned()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_size(zoomed(12.0))
                                .child(saved.label.clone()),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let origin = Origin {
                                file: file.clone(),
                                key: saved.key.clone(),
                                name: saved.name.clone(),
                                variables: saved.variables.clone(),
                            };
                            this.load(
                                &saved.request,
                                Some(origin),
                                saved.title.clone(),
                                window,
                                cx,
                            );
                            if from.1.is_empty() {
                                this.saved_as = None;
                            } else {
                                this.saved_as = Some(from.clone());
                            }
                        })),
                );
            }
        }
        column.child(div().h(px(8.0))).into_any_element()
    }
}
