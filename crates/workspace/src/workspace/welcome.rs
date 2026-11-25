//! The welcome page, shown while nothing is open: the folders opened lately,
//! the commands to start with and, along the foot, a tip.
//!
//! It is Vireo's own: the name set large with the bird perched over it on
//! the flat color of the editor, and the recent folders as the main part of
//! the page, beside a quiet list of commands (see [`brand`]). A narrow page
//! stacks the same parts.
//!
//! Everything it draws is read from memory. The recent folders, with the
//! branch each is on, are read in the background (see [`super::recent`]),
//! and the time is the only clock it asks.

mod brand;
mod commands;
mod recent_row;
mod text;
mod tips;

pub(super) use self::text::display_path;

use std::path::PathBuf;

use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled,
    Window, div, px,
};
use vireo_ui::zoom::zoomed;

use self::commands::Style;
use super::recent::{Folder, now};
use super::{Workspace, open_on_double_click};

/// Widest the page grows with two columns, and with one.
const WIDE_PAGE: f32 = 920.0;
const STACKED_PAGE: f32 = 560.0;
/// From this width the commands sit beside the recent folders.
const TWO_COLUMNS: f32 = 720.0;
/// Below this width the page gives up some of its margins.
const COMPACT: f32 = 440.0;
/// Width of the column of the name and the commands.
const SIDE_COLUMN: f32 = 260.0;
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
    /// Whether the page is shown over the tabs that are open, which stay where they are:
    /// Back went to it. Anything else the user does to the editor area ends the visit.
    visiting: bool,
}

impl Welcome {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            focus: cx.focus_handle(),
            selected: None,
            tip: 0,
            visiting: false,
        }
    }

    pub(super) fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }
}

impl Workspace {
    /// Whether the welcome page is what the editor area shows: while nothing is open, or as a
    /// visit over what is, see [`Workspace::visit_welcome`].
    pub(super) fn shows_welcome(&self) -> bool {
        self.welcome.visiting
            || (self.group_count() == 1 && self.area.groups.focused_group().active_tab().is_none())
    }

    /// Whether the page covers tabs that are open.
    pub(super) fn is_visiting_welcome(&self) -> bool {
        self.welcome.visiting
    }

    /// Shows the welcome page over the editor area without closing anything: the tabs, with
    /// their unsaved changes, stay open and come back with the next thing the user does there.
    pub(super) fn visit_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.welcome.visiting = true;
        self.sync_window_title(window, cx);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Ends the visit without a word, for what is about to show something else.
    pub(super) fn end_welcome_visit(&mut self) {
        self.welcome.visiting = false;
    }

    /// Ends the visit, so that the editor area shows the tabs again.
    pub(super) fn leave_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.welcome.visiting) {
            return;
        }
        self.sync_window_title(window, cx);
        self.focus_active(window, cx);
        self.request_nav_sync(cx);
        cx.notify();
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
        let wide = width >= TWO_COLUMNS;
        let tip_list = tips::all(cx);
        let recent: Vec<Folder> = self
            .recent
            .folders()
            .iter()
            .take(RECENT_SHOWN)
            .cloned()
            .collect();
        let selected = self.welcome.selected.filter(|index| *index < recent.len());
        let brand = brand::render(!wide, cx);
        let recents = Self::render_recent(&recent, selected, width, wide, cx);
        let content = if wide {
            let side = v_flex()
                .block_mouse_except_scroll()
                .flex_none()
                .w(zoomed(SIDE_COLUMN))
                .gap_8()
                .child(brand)
                .child(self.render_commands(Style::List, cx));
            h_flex()
                .items_start()
                .gap(zoomed(72.0))
                .child(side)
                .child(
                    div()
                        .block_mouse_except_scroll()
                        .flex_1()
                        .min_w_0()
                        .pt(zoomed(6.0))
                        .child(recents),
                )
                .into_any_element()
        } else {
            v_flex()
                .block_mouse_except_scroll()
                .gap_8()
                .child(brand)
                .child(self.render_commands(Style::Row, cx))
                .child(recents)
                .into_any_element()
        };
        let page = v_flex()
            .w_full()
            .max_w(zoomed(if wide { WIDE_PAGE } else { STACKED_PAGE }))
            .gap_8()
            .child(content)
            .when(!tip_list.is_empty(), |el| {
                el.child(self.render_tip(&tip_list, cx))
            })
            .when(self.welcome.visiting, |el| el.child(self.render_return(cx)));
        let scroller = div()
            .id("welcome")
            .size_full()
            .overflow_y_scroll()
            .track_focus(&self.welcome.focus)
            .key_context("Welcome")
            .on_key_down(cx.listener(Self::welcome_key_down))
            .child(
                v_flex()
                    .min_h_full()
                    .items_center()
                    .justify_center()
                    .py(zoomed(32.0))
                    .px(px(if compact { 20.0 } else { 40.0 }))
                    .child(page),
            );
        // What the page draws takes its own clicks; double-clicking the
        // space around it opens a new Untitled file.
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(vireo_ui::color(cx.vireo_theme().colors.editor_background))
            .child(open_on_double_click(
                scroller,
                self.area.groups.focused(),
                cx,
            ))
    }

    /// The folders opened lately, as rows the keyboard can walk; `wide` sets
    /// the title in line with the name beside it.
    fn render_recent(
        recent: &[Folder],
        selected: Option<usize>,
        width: f32,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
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
                        path: display_path(&folder.path, home.as_deref(), path_budget(width, wide)),
                        when: folder.opened.map(|at| text::relative_time(now, at)),
                    },
                    cx,
                )
            })
            .collect();
        let body = if rows.is_empty() {
            div()
                .text_size(zoomed(13.0))
                .text_color(cx.theme().muted_foreground)
                .child("The folders you open will be listed here.")
                .into_any_element()
        } else {
            v_flex().mx(zoomed(-12.0)).children(rows).into_any_element()
        };
        v_flex().gap_3().child(heading("Recent", cx)).child(body)
    }

    /// The tip that shows now, as a quiet line with buttons to leaf through
    /// them that appear under the pointer.
    fn render_tip(&self, tips: &[tips::Tip], cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, foreground) = (theme.muted_foreground, theme.foreground);
        let at = self.welcome.tip % tips.len();
        let tip = &tips[at];
        let count = tips.len();
        let group = SharedString::from("welcome-tip");
        h_flex()
            .group(group.clone())
            .block_mouse_except_scroll()
            .self_start()
            .items_center()
            .gap_3()
            .child(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap_x_1p5()
                    .text_size(zoomed(12.5))
                    .text_color(muted)
                    .child(Icon::new(IconName::Lightbulb).with_size(zoomed(14.0)))
                    .child(tip.before)
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(foreground.opacity(0.85))
                            .child(tip.keys.clone()),
                    )
                    .child(tip.after),
            )
            .child(
                h_flex()
                    .flex_none()
                    .items_center()
                    .gap_0p5()
                    .invisible()
                    .group_hover(group, Styled::visible)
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

    /// The way back to the tabs a visit covers: a quiet line that says they are still there.
    fn render_return(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open: usize = self
            .area
            .groups
            .groups()
            .iter()
            .map(|group| group.tabs.len())
            .sum();
        let words = still_open(open);
        h_flex()
            .block_mouse_except_scroll()
            .self_start()
            .items_center()
            .gap_3()
            .child(
                div()
                    .text_size(zoomed(12.5))
                    .text_color(cx.theme().muted_foreground)
                    .child(words),
            )
            .child(
                Button::new("welcome-return", "Back to tabs")
                    .kind(ButtonKind::Ghost)
                    .size(FieldSize::Small)
                    .icon(IconName::ArrowLeft)
                    .tooltip("Esc")
                    .on_click(cx.listener(|this, _, window, cx| this.leave_welcome(window, cx))),
            )
    }

    /// Walks the recent folders with the arrow keys; Enter opens one, `P`
    /// pins it and Delete takes it off the list. Escape lets go of the folder, then ends a
    /// visit over the open tabs.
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
        if keystroke.key == "escape" && self.welcome.selected.is_none() && self.welcome.visiting {
            self.leave_welcome(window, cx);
            cx.stop_propagation();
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

/// How many characters of a path fit beside a row's other parts in a page
/// `width` wide, where `wide` means the folders have the right-hand column.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to a small positive range first"
)]
fn path_budget(width: f32, wide: bool) -> usize {
    let room = if wide {
        (width.min(WIDE_PAGE) - 80.0 - SIDE_COLUMN - 72.0 - 190.0).max(0.0)
    } else {
        width - 220.0
    };
    (room / 6.8).clamp(18.0, 64.0) as usize
}

/// What a visit says of the `count` tabs it covers.
fn still_open(count: usize) -> String {
    match count {
        0 => "Nothing is open.".to_owned(),
        1 => "Your open tab is still here.".to_owned(),
        count => format!("Your {count} open tabs are still here."),
    }
}

/// The title of a section of the page.
fn heading(text: &'static str, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    div()
        .text_size(zoomed(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_visit_tells_how_many_tabs_it_covers() {
        assert_eq!(still_open(1), "Your open tab is still here.");
        assert_eq!(still_open(5), "Your 5 open tabs are still here.");
        assert_eq!(still_open(0), "Nothing is open.");
    }

    #[test]
    fn the_path_of_a_folder_gets_what_the_row_leaves() {
        // Two columns leave the folders less than the page has.
        assert!(path_budget(900.0, true) < path_budget(900.0, false));
        assert_eq!(path_budget(100.0, false), 18);
        assert_eq!(path_budget(4000.0, false), 64);
    }
}
