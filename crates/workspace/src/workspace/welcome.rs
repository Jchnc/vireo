//! The welcome page, shown while nothing is open: the commands to start with,
//! the projects opened lately and, along the foot, a tip.
//!
//! It is Vireo's own: the name set large with the bird perched over it on
//! the flat color of the editor (see [`brand`]), and under it, in one column
//! centered in the window, a quiet list of commands and the recent projects
//! (see [`recent_projects`]). A narrow page keeps the column and only gives
//! up its margins and the second column of commands; a short one scrolls.
//!
//! Everything it draws is read from memory. The recent folders, with the
//! branch each is on, are read in the background (see [`super::recent`]),
//! and the time is the only clock it asks.

mod brand;
mod commands;
mod recent_projects;
mod text;
mod tips;

pub(super) use self::text::display_path;

use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, Window, div, px,
};
use vireo_ui::zoom::zoomed;

use self::commands::Style;
use self::recent_projects::RecentProjects;
use self::recent_projects::plan::{Move, Plan, Stop, step};
use super::recent::now;
use super::{Workspace, open_on_double_click};

/// Widest the column of the page grows.
const PAGE: f32 = 560.0;
/// From this width of the column the commands stand in two columns.
const TWO_COLUMNS: f32 = 500.0;
/// Below this width of the column the commands leave out their keys.
const KEYS: f32 = 330.0;
/// Below this width the page gives up some of its margins.
const COMPACT: f32 = 440.0;
/// The narrowest the column is kept: an editor area narrower than this and its margins scrolls
/// sideways rather than break the name and the commands up. The window keeps the editor area
/// wider than that, see `sidebar_width`.
const LEAST: f32 = 120.0;

/// What the page keeps between frames.
pub(super) struct Welcome {
    /// Held while the page has the keyboard, which moves through its folders.
    focus: FocusHandle,
    /// Where the keyboard is on the list of recent projects.
    selected: Option<Stop>,
    /// Whether the older recent projects are shown, kept between runs with the layout.
    more_open: bool,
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
            more_open: false,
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
        let margin = if compact { 20.0 } else { 40.0 };
        let column = (width - 2.0 * margin).min(PAGE);
        let tip_list = tips::all(cx);
        let style = Style {
            columns: column >= TWO_COLUMNS,
            keys: column >= KEYS,
        };
        let recent = RecentProjects::new(
            self.recent.folders(),
            column,
            now(),
            vireo_platform::home_dir(),
        )
        .selected(self.welcome.selected)
        .open(self.welcome.more_open)
        .render(cx);
        let page = v_flex()
            .w_full()
            .min_w(zoomed(LEAST))
            .max_w(zoomed(PAGE))
            .items_center()
            .gap(zoomed(36.0))
            .child(
                div()
                    .block_mouse_except_scroll()
                    .child(brand::render(compact, cx)),
            )
            .child(
                div()
                    .block_mouse_except_scroll()
                    .w_full()
                    .child(self.render_commands(style, cx)),
            )
            .child(div().block_mouse_except_scroll().w_full().child(recent))
            .when(!tip_list.is_empty(), |el| {
                el.child(self.render_tip(&tip_list, cx))
            })
            .when(self.welcome.visiting, |el| el.child(self.render_return(cx)));
        let scroller = div()
            .id("welcome")
            .size_full()
            .overflow_scroll()
            .track_focus(&self.welcome.focus)
            .key_context("Welcome")
            .on_key_down(cx.listener(Self::welcome_key_down))
            .child(
                v_flex()
                    .min_h_full()
                    .min_w(zoomed(LEAST) + px(2.0 * margin))
                    .items_center()
                    .justify_center()
                    .py(zoomed(40.0))
                    .px(px(margin))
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

    /// Opens or folds the older recent projects, and keeps it so for the next run.
    fn toggle_more_recent(&mut self, cx: &mut Context<Self>) {
        self.welcome.more_open = !self.welcome.more_open;
        cx.notify();
    }

    /// Whether the older recent projects are shown, for the layout to keep.
    pub(super) fn more_recent_open(&self) -> bool {
        self.welcome.more_open
    }

    /// Shows or folds the older recent projects as the layout of an earlier run had them.
    pub(super) fn restore_more_recent(&mut self, open: bool) {
        self.welcome.more_open = open;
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
            .w_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                h_flex()
                    .min_w_0()
                    .justify_center()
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
        // The words and the button stand in a line while they fit and one over the other when
        // they do not.
        h_flex()
            .block_mouse_except_scroll()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap_x_3()
            .gap_y_1()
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

    /// Walks the recent projects with the arrow keys; Enter opens one, `P` pins it and Delete
    /// takes it off the list. On the header of the older ones Enter, Space and the arrows
    /// open and fold them. Escape lets go of the project, then ends a visit over the open tabs.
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
        let stops = Plan::of(self.recent.folders()).stops(self.welcome.more_open);
        let current = self.welcome.selected.filter(|stop| stops.contains(stop));
        let key = keystroke.key.as_str();
        let to = match key {
            "down" => Some(Move::Next),
            "up" => Some(Move::Previous),
            "home" => Some(Move::First),
            "end" => Some(Move::Last),
            _ => None,
        };
        if let Some(to) = to {
            self.welcome.selected = step(&stops, current, to);
        } else if key == "escape" {
            self.welcome.selected = None;
        } else if !self.act_on_stop(key, current, window, cx) {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// What the key `key` does to the stop the keyboard is on; whether it was one that does
    /// something there.
    fn act_on_stop(
        &mut self,
        key: &str,
        current: Option<Stop>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match (key, current) {
            ("enter", Some(Stop::Project(at))) => {
                let folder = self.recent.folders()[at].path.clone();
                self.open_chosen_folder(&folder, window, cx);
            }
            ("enter" | "space", Some(Stop::More)) => {
                self.welcome.more_open = !self.welcome.more_open;
            }
            ("right", Some(Stop::More)) => self.welcome.more_open = true,
            ("left", Some(Stop::More)) => self.welcome.more_open = false,
            ("p", Some(Stop::Project(at))) => {
                let (path, pinned) = {
                    let folder = &self.recent.folders()[at];
                    (folder.path.clone(), folder.pinned)
                };
                self.pin_recent_folder(&path, !pinned, cx);
                // The project moves with its pin; the keyboard stays on it.
                self.welcome.selected = self
                    .recent
                    .folders()
                    .iter()
                    .position(|folder| folder.path == path)
                    .map(Stop::Project);
            }
            ("delete" | "backspace", Some(Stop::Project(at))) => {
                let path = self.recent.folders()[at].path.clone();
                let stops = Plan::of(self.recent.folders()).stops(self.welcome.more_open);
                let place = stops.iter().position(|stop| *stop == Stop::Project(at));
                self.forget_recent_folder(&path, cx);
                // The keyboard stays where the project was, now on its neighbor.
                let stops = Plan::of(self.recent.folders()).stops(self.welcome.more_open);
                self.welcome.selected = place
                    .and_then(|place| stops.get(place.min(stops.len().saturating_sub(1))))
                    .copied();
            }
            _ => return false,
        }
        true
    }
}

/// What a visit says of the `count` tabs it covers.
fn still_open(count: usize) -> String {
    match count {
        0 => "Nothing is open.".to_owned(),
        1 => "Your open tab is still here.".to_owned(),
        count => format!("Your {count} open tabs are still here."),
    }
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
}
