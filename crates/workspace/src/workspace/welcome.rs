//! The welcome page, shown while nothing is open: what to start with, the
//! folders opened lately and a tip.
//!
//! Everything it draws is read from memory. The recent folders, with the
//! branch each is on, are read in the background (see [`super::recent`]),
//! and the time is the only clock it asks.

mod recent_row;
mod text;
mod tips;

pub(super) use self::text::display_path;

use std::path::PathBuf;

use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::Shortcut;
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, Context, Div, ElementId, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, linear_color_stop, linear_gradient,
    px, relative,
};
use vireo_ui::list::LinkRow;
use vireo_ui::loading::Spinner;

use super::Workspace;
use super::recent::{Folder, now};
use crate::actions::{
    CloneRepository, CommandPalette, ConnectToHost, GoToFile, NewFile, Open, OpenFolder,
};
use crate::keybindings::shortcut;
use vireo_ui::zoom::zoomed;

/// Widest the page grows, so a wide window keeps readable lines.
const PAGE_WIDTH: f32 = 700.0;
/// From this width the actions sit two to a row.
const TWO_COLUMNS: f32 = 600.0;
/// Below this width the page gives up some of its margins.
const COMPACT: f32 = 440.0;
/// Side of the tile that carries an icon.
const TILE: f32 = 36.0;
/// How many folders the page lists.
const RECENT_SHOWN: usize = 8;

/// What the page keeps between frames.
pub(super) struct Welcome {
    /// Held while the page has the keyboard, which moves through its folders.
    focus: FocusHandle,
    /// The folder the keyboard is on.
    selected: Option<usize>,
    /// Which tip shows.
    tip: usize,
}

impl Welcome {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            focus: cx.focus_handle(),
            selected: None,
            tip: 0,
        }
    }

    pub(super) fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }
}

/// An action offered as a card.
struct Card {
    id: &'static str,
    icon: IconName,
    title: &'static str,
    hint: &'static str,
    action: Box<dyn Action>,
}

fn cards() -> [Card; 4] {
    [
        Card {
            id: "open-folder",
            icon: IconName::FolderOpen,
            title: "Open Folder",
            hint: "Open a project from disk",
            action: Box::new(OpenFolder),
        },
        Card {
            id: "clone",
            icon: IconName::CloudDownload,
            title: "Clone Repository",
            hint: "Download from a Git address",
            action: Box::new(CloneRepository),
        },
        Card {
            id: "new-file",
            icon: IconName::FilePlus,
            title: "New File",
            hint: "Start in an empty tab",
            action: Box::new(NewFile),
        },
        Card {
            id: "connect",
            icon: IconName::Server,
            title: "Connect to Host",
            hint: "Open a folder over SSH",
            action: Box::new(ConnectToHost),
        },
    ]
}

/// What to show for the version: development builds carry no number.
fn version_label(version: &str) -> String {
    if version == "0.0.0" {
        "Development build".to_owned()
    } else {
        format!("v{version}")
    }
}

impl Workspace {
    /// Whether the welcome page is what the editor area shows.
    pub(super) fn shows_welcome(&self) -> bool {
        self.group_count() == 1 && self.area.groups.focused_group().active_tab().is_none()
    }

    /// Moves to the next tip now and then, while the page is showing.
    pub(super) fn start_tip_rotation(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(tips::ROTATE_EVERY).await;
                let alive = this.update(cx, |this, cx| {
                    if this.shows_welcome() {
                        this.welcome.tip = this.welcome.tip.wrapping_add(1);
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// The welcome page for an editor area `width` pixels wide.
    pub(super) fn render_empty(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        // The thresholds are for the page at its usual size: zoomed, it has less room.
        let width = width / vireo_ui::zoom::factor();
        let compact = width < COMPACT;
        let tip_list = tips::all(cx);
        let recent: Vec<Folder> = self
            .recent
            .folders()
            .iter()
            .take(RECENT_SHOWN)
            .cloned()
            .collect();
        let selected = self.welcome.selected.filter(|index| *index < recent.len());
        let content = v_flex()
            .w_full()
            .max_w(zoomed(PAGE_WIDTH))
            .gap_6()
            .child(Self::render_hero(cx))
            .child(self.render_cards(width, cx))
            .child(Self::render_quick_links(cx))
            .when(!recent.is_empty(), |el| {
                el.child(Self::render_recent(&recent, selected, width, cx))
            })
            .when(!tip_list.is_empty(), |el| {
                el.child(self.render_tip(&tip_list, cx))
            });
        div()
            .id("welcome")
            .size_full()
            .bg(vireo_ui::color(cx.vireo_theme().colors.editor_background))
            .overflow_y_scroll()
            .track_focus(&self.welcome.focus)
            .key_context("Welcome")
            .on_key_down(cx.listener(Self::welcome_key_down))
            .child(
                v_flex()
                    .min_h_full()
                    .items_center()
                    .justify_center()
                    .py_8()
                    .px(px(if compact { 16.0 } else { 32.0 }))
                    .child(content),
            )
    }

    /// The mark, the name, the version and what Vireo is.
    fn render_hero(cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (primary, on_primary) = (theme.primary, theme.primary_foreground);
        let mark = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(zoomed(56.0))
            .rounded(px(16.0))
            .border_1()
            .border_color(on_primary.opacity(0.18))
            .bg(linear_gradient(
                145.0,
                linear_color_stop(primary.opacity(1.0), 0.0),
                linear_color_stop(primary.opacity(0.72), 1.0),
            ))
            .text_color(on_primary)
            .child(Icon::new(IconName::Bird).with_size(zoomed(30.0)));
        let version = div()
            .px_2()
            .py(px(1.0))
            .rounded_full()
            .border_1()
            .border_color(theme.border)
            .text_size(zoomed(11.0))
            .text_color(theme.muted_foreground)
            .child(version_label(env!("CARGO_PKG_VERSION")));
        h_flex().items_center().gap_4().child(mark).child(
            v_flex()
                .gap(px(3.0))
                .child(
                    h_flex()
                        .items_center()
                        .gap_3()
                        .flex_wrap()
                        .child(
                            div()
                                .text_size(zoomed(30.0))
                                .line_height(zoomed(34.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Vireo"),
                        )
                        .child(version),
                )
                .child(
                    div()
                        .text_size(zoomed(13.5))
                        .text_color(theme.muted_foreground)
                        .child("A fast, native code editor."),
                ),
        )
    }

    /// The four ways to start, in rows of one or two.
    fn render_cards(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let columns = if width >= TWO_COLUMNS { 2 } else { 1 };
        let cards: Vec<AnyElement> = cards()
            .into_iter()
            .enumerate()
            .map(|(index, card)| {
                let cloning = card.id == "clone" && self.cloning();
                let keys = shortcut(&*card.action, cx).filter(|_| width >= COMPACT);
                if cloning {
                    self.render_clone_card(&card, cx)
                } else {
                    let (primary, id) = (index == 0, card.id);
                    let action = card.action;
                    action_card(id, card.icon, card.title, card.hint, keys, primary, cx)
                        .on_click(move |_, window, cx| {
                            window.dispatch_action(action.boxed_clone(), cx);
                        })
                        .into_any_element()
                }
            })
            .collect();
        let mut rows = Vec::new();
        let mut cards = cards.into_iter();
        while let Some(first) = cards.next() {
            let mut row = h_flex().gap_3().child(first);
            if columns == 2 {
                row = row.child(
                    cards
                        .next()
                        .unwrap_or_else(|| div().flex_1().into_any_element()),
                );
            }
            rows.push(row);
        }
        v_flex()
            .gap_3()
            .child(heading("Get started", cx))
            .children(rows)
    }

    /// The clone card while a clone runs: what git is doing and a way to stop it.
    fn render_clone_card(&self, card: &Card, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (primary, muted) = (theme.primary, theme.muted_foreground);
        let (name, status, percent) = self.clone_status().unwrap_or_default();
        let bar = div()
            .h(zoomed(3.0))
            .w_full()
            .rounded_full()
            .bg(theme.foreground.opacity(0.08))
            .child(
                div()
                    .h_full()
                    .rounded_full()
                    .bg(primary)
                    .w(relative(f32::from(percent.unwrap_or(4)) / 100.0)),
            );
        div()
            .id(card.id)
            .relative()
            .flex_1()
            .min_w_0()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(primary.opacity(0.5))
            .bg(primary.opacity(0.06))
            .p_3()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(tile_frame(true, cx).child(Spinner::new().size(18.0).color(cx.theme().primary_foreground)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(zoomed(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(format!("Cloning {name}")),
                            )
                            .child(
                                div()
                                    .text_size(zoomed(11.5))
                                    .text_color(muted)
                                    .truncate()
                                    .child(status),
                            ),
                    )
                    .child(
                        IconButton::new("clone-cancel", IconName::X)
                            .tooltip("Stop cloning")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel_clone(cx);
                            })),
                    ),
            )
            // Along the foot of the card, so it is as tall as the others.
            .child(div().absolute().left(px(12.0)).right(px(12.0)).bottom(px(6.0)).child(bar))
            .into_any_element()
    }

    /// Actions that need no card, with their keys.
    fn render_quick_links(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let links: [(&'static str, Box<dyn Action>); 3] = [
            ("Open File…", Box::new(Open)),
            ("Go to File…", Box::new(GoToFile)),
            ("Show All Commands", Box::new(CommandPalette)),
        ];
        let row = links
            .into_iter()
            .enumerate()
            .map(|(index, (label, action))| {
                let keys = shortcut(&*action, cx).unwrap_or_default();
                LinkRow::new(("quick-link", index), label)
                    .keys(keys)
                    .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
            });
        // Each link is as wide as its words and keys, so they sit side by side.
        h_flex()
            .flex_wrap()
            .gap_x_2()
            .mx(px(-FieldSize::Medium.inset()))
            .children(row)
    }

    /// The folders opened lately, as rows the keyboard can walk.
    fn render_recent(
        recent: &[Folder],
        selected: Option<usize>,
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let home = vireo_platform::home_dir();
        let now = now();
        let rows: Vec<AnyElement> = recent
            .iter()
            .enumerate()
            .map(|(index, folder)| {
                recent_row::render(
                    recent_row::Place {
                        index,
                        selected: selected == Some(index),
                        compact: width < COMPACT,
                    },
                    folder,
                    &recent_row::Words {
                        path: display_path(&folder.path, home.as_deref(), path_budget(width)),
                        when: folder.opened.map(|at| text::relative_time(now, at)),
                    },
                    cx,
                )
            })
            .collect();
        v_flex()
            .gap_1()
            .child(heading("Recent", cx))
            .child(v_flex().mx(px(-8.0)).children(rows))
    }

    /// The tip that shows now, with buttons to leaf through them.
    fn render_tip(&self, tips: &[tips::Tip], cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, primary) = (theme.muted_foreground, theme.primary);
        let at = self.welcome.tip % tips.len();
        let tip = &tips[at];
        let count = tips.len();
        h_flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_2p5()
            .rounded(theme.radius_lg)
            .bg(theme.foreground.opacity(0.035))
            .child(
                div()
                    .flex_none()
                    .text_color(primary)
                    .child(Icon::new(IconName::Lightbulb).with_size(zoomed(16.0))),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap_x_1p5()
                    .gap_y_1()
                    .text_size(zoomed(12.5))
                    .text_color(muted)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Tip"),
                    )
                    .child(tip.before)
                    .child(Shortcut::new(&tip.keys).small())
                    .child(tip.after),
            )
            .child(
                h_flex()
                    .flex_none()
                    .items_center()
                    .gap_0p5()
                    .child(
                        div()
                            .px_1()
                            .text_size(zoomed(11.0))
                            .text_color(muted)
                            .child(format!("{} / {count}", at + 1)),
                    )
                    .child(
                        IconButton::new("tip-previous", IconName::ChevronLeft)
                            .row()
                            .tooltip("Previous tip")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.welcome.tip = tips::step(at, count, false);
                                cx.notify();
                            })),
                    )
                    .child(
                        IconButton::new("tip-next", IconName::ChevronRight)
                            .row()
                            .tooltip("Next tip")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.welcome.tip = tips::step(at, count, true);
                                cx.notify();
                            })),
                    ),
            )
    }

    /// Walks the recent folders with the arrow keys; Enter opens one, `P`
    /// pins it and Delete takes it off the list.
    fn welcome_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.modified() {
            return;
        }
        let folders: Vec<PathBuf> = self
            .recent
            .folders()
            .iter()
            .take(RECENT_SHOWN)
            .map(|folder| folder.path.clone())
            .collect();
        if folders.is_empty() {
            return;
        }
        let last = folders.len() - 1;
        let current = self.welcome.selected.filter(|index| *index <= last);
        match keystroke.key.as_str() {
            "down" => self.welcome.selected = Some(current.map_or(0, |at| (at + 1).min(last))),
            "up" => self.welcome.selected = Some(current.map_or(last, |at| at.saturating_sub(1))),
            "home" => self.welcome.selected = Some(0),
            "end" => self.welcome.selected = Some(last),
            "enter" => {
                let Some(folder) = current.map(|at| folders[at].clone()) else {
                    return;
                };
                self.open_chosen_folder(&folder, window, cx);
                return;
            }
            "p" => {
                let Some(at) = current else {
                    return;
                };
                let pinned = self.recent.folders()[at].pinned;
                self.pin_recent_folder(&folders[at], !pinned, cx);
                // The folder moves with its pin; the keyboard stays on it.
                self.welcome.selected = self
                    .recent
                    .folders()
                    .iter()
                    .position(|folder| folder.path == folders[at]);
            }
            "delete" | "backspace" => {
                let Some(at) = current else {
                    return;
                };
                self.forget_recent_folder(&folders[at], cx);
                let left = self.recent.folders().len().min(RECENT_SHOWN);
                self.welcome.selected = (left > 0).then(|| at.min(left - 1));
            }
            "escape" => self.welcome.selected = None,
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

/// How many characters of a path fit beside a row's other parts in a page `width` wide.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to a small positive range first"
)]
fn path_budget(width: f32) -> usize {
    ((width - 220.0) / 6.8).clamp(18.0, 64.0) as usize
}

/// The title of a section of the page.
fn heading(text: &'static str, cx: &Context<Workspace>) -> Div {
    div()
        .text_size(zoomed(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(text.to_uppercase())
}

/// A rounded square that carries an icon, tinted with the accent; `strong`
/// fills it.
pub(super) fn tile(icon: Icon, strong: bool, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    tile_frame(strong, cx).child(icon.with_size(zoomed(18.0)))
}

/// The rounded square of a [`tile`], for what is not an icon.
fn tile_frame(strong: bool, cx: &Context<Workspace>) -> Div {
    let theme = cx.theme();
    let (fill, ink): (Hsla, Hsla) = if strong {
        (theme.primary, theme.primary_foreground)
    } else {
        (theme.primary.opacity(0.13), theme.primary)
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(zoomed(TILE))
        .rounded(theme.radius_lg)
        .bg(fill)
        .text_color(ink)
}

/// A card with an icon, a title, a line about it and the keys that do the same.
fn action_card(
    id: &'static str,
    icon: IconName,
    title: &'static str,
    hint: &'static str,
    keys: Option<String>,
    strong: bool,
    cx: &Context<Workspace>,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (primary, muted) = (theme.primary, theme.muted_foreground);
    let (rest, over) = (
        theme.foreground.opacity(0.035),
        theme.foreground.opacity(0.07),
    );
    div()
        .id(ElementId::from(id))
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap_3()
        .p_3()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.border)
        .bg(rest)
        .cursor_pointer()
        .tab_index(0)
        .hover(move |style| style.bg(over).border_color(primary.opacity(0.55)))
        .focus_visible(move |style| style.border_color(primary))
        .child(tile(Icon::new(icon), strong, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(zoomed(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .text_size(zoomed(11.5))
                        .text_color(muted)
                        .truncate()
                        .child(hint),
                ),
        )
        .children(keys.map(|keys| div().flex_none().child(Shortcut::new(&keys).small())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_development_build_has_no_version_number() {
        assert_eq!(version_label("0.0.0"), "Development build");
        assert_eq!(version_label("0.28.0"), "v0.28.0");
    }

    #[test]
    fn every_card_has_its_own_id() {
        let mut ids: Vec<&str> = cards().iter().map(|card| card.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), cards().len());
    }
}
