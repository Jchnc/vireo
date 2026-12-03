//! The header of the bottom panel: tabs switching between the problems, the terminal, the debug
//! console and the views extensions put here, and the buttons that maximize and close it. In a
//! panel too narrow for the tabs at their width they give up some of it, each cutting its label
//! off with an ellipsis, down to a least width; in one too narrow even for that, the ones that do
//! not fit go behind a chevron, which lists them as a menu.

// The derive of `IntoElement` expands to `gpui::...` paths.
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, App, Entity, EntityId, FontWeight, IntoElement, ParentElement as _,
    RenderOnce, StatefulInteractiveElement as _, Styled as _, Window, canvas,
};
use vireo_ui::list::{PILL_MIN_WIDTH, TabItem, TabShape};
use vireo_ui::menu::{Menu, MenuItem};
use vireo_ui::top_bar::{self, PILL_INSET};
use vireo_ui::zoom::{hairline, unscale, zoomed};

use crate::actions::{
    CloseBottomPanel, ToggleDebugConsole, ToggleMaximizedPanel, ToggleProblems, ToggleTerminal,
};
use crate::extension_views::ViewId;
use crate::extensions::{self, ShowPanelView};
use crate::keybindings::with_shortcut;

/// The size of the text of a pill, and what a pill adds around it: the padding on both sides and
/// the border, at a zoom of one.
const PILL_TEXT: f32 = 12.0;
const PILL_CHROME: f32 = 16.0;

/// The space between two tabs, which is the room around a pill everywhere in a bar, and the
/// side of the button that holds the ones left out.
const GAP: f32 = PILL_INSET;
const BUTTON: f32 = FieldSize::Small.height();

/// What the row has besides the tabs and what the panel adds to it: the padding at its ends, the
/// two buttons on the right and the gaps between its three parts.
pub(crate) const AROUND: f32 = 2.0 * PILL_INSET + 2.0 * BUTTON + 2.0 + 2.0 * GAP;

/// Which view of the bottom panel is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Problems,
    Terminal,
    DebugConsole,
    /// A view an extension puts in the panel.
    Extension(ViewId),
}

impl Tab {
    /// The tabs, in the order they are shown: Vireo's own, then the views of extensions, in the
    /// order of their manifests.
    fn all(cx: &App) -> Vec<Self> {
        let mut tabs = vec![Self::Problems, Self::Terminal, Self::DebugConsole];
        tabs.extend(extensions::panel_views(cx).into_iter().map(Self::Extension));
        tabs
    }

    fn id(self) -> &'static str {
        match self {
            Self::Problems => "bottom-problems",
            Self::Terminal => "bottom-terminal",
            Self::DebugConsole => "bottom-debug-console",
            Self::Extension(view) => view.as_str(),
        }
    }

    /// The label of the tab; the Problems tab counts what it lists, and a view its badge.
    fn label(self, problems: usize, cx: &App) -> String {
        match self {
            Self::Problems if problems > 0 => format!("Problems {problems}"),
            Self::Problems => "Problems".to_owned(),
            Self::Terminal => "Terminal".to_owned(),
            Self::DebugConsole => "Debug Console".to_owned(),
            Self::Extension(view) => {
                let title = extensions::view_title(view, cx);
                match extensions::view_badge(view, cx) {
                    Some(count) if count > 0 => format!("{title} {count}"),
                    _ => title.to_string(),
                }
            }
        }
    }

    /// The label of the tab when the room is too short for its own: the Debug Console is the
    /// Console, which the other tabs are not long enough to need.
    fn short_label(self, problems: usize, cx: &App) -> String {
        match self {
            Self::DebugConsole => "Console".to_owned(),
            other => other.label(problems, cx),
        }
    }

    /// The command that shows the tab.
    fn show(self) -> Box<dyn Action> {
        match self {
            Self::Problems => Box::new(ToggleProblems),
            Self::Terminal => Box::new(ToggleTerminal),
            Self::DebugConsole => Box::new(ToggleDebugConsole),
            Self::Extension(view) => Box::new(ShowPanelView {
                id: view.as_str().to_owned(),
            }),
        }
    }
}

/// How wide a pill with `label` is, at a zoom of one.
fn pill_width(label: &str, window: &Window, cx: &App) -> f32 {
    let text =
        vireo_ui::measure::text_width(label, zoomed(PILL_TEXT), FontWeight::NORMAL, window, cx);
    unscale(text) + PILL_CHROME
}

/// How wide all the tabs are drawn side by side, at a zoom of one: what the row needs before
/// anything it carries besides the tabs, such as the chips of the terminal, may take room.
pub(crate) fn tabs_width(problems: usize, window: &Window, cx: &App) -> f32 {
    let all = Tab::all(cx);
    all.iter()
        .map(|tab| pill_width(&tab.label(problems, cx), window, cx) + GAP)
        .sum::<f32>()
        - GAP
}

/// The least a pill is drawn at, at a zoom of one, when its whole width is `width`: a pill that
/// is narrower than the least keeps its width.
fn floor(width: f32) -> f32 {
    width.min(PILL_MIN_WIDTH)
}

/// Whether tabs `widths` wide, at a zoom of one, fit in `room` side by side once each has given
/// up as much of its width as it can.
fn fit_shrunk(widths: &[f32], room: f32) -> bool {
    widths.iter().map(|width| floor(*width) + GAP).sum::<f32>() - GAP <= room
}

/// Which of the tabs, as wide as `widths` says, are drawn in `room` pixels, all in the same
/// unit. They all are while they fit once each is cut down to its least width, which is how the
/// row draws them when they do not fit whole. Otherwise the one that is showing stays, as do as
/// many of the others as the room holds besides the button for the rest, the first ones first.
fn drawn(widths: &[f32], showing: usize, room: f32) -> Vec<bool> {
    if fit_shrunk(widths, room) {
        return vec![true; widths.len()];
    }
    let mut left =
        room - BUTTON - GAP - widths.get(showing).copied().map(floor).unwrap_or_default();
    widths
        .iter()
        .enumerate()
        .map(|(at, width)| {
            if at == showing {
                return true;
            }
            let fits = floor(*width) + GAP <= left;
            if fits {
                left -= floor(*width) + GAP;
            }
            fits
        })
        .collect()
}

/// Whether the tab that is showing has to be drawn with its short label: some tabs go behind
/// the button, and it does not fit whole in `room` beside the button either.
fn squeezed(widths: &[f32], showing: usize, room: f32) -> bool {
    !fit_shrunk(widths, room)
        && widths
            .get(showing)
            .is_some_and(|own| own + GAP + BUTTON > room)
}

/// Tabs on the left, `extra` buttons, a maximize or restore button and a
/// close button on the right. `maximized` is whether the panel fills the
/// window's body.
pub(crate) fn header(active: Tab, problems: usize) -> Header {
    Header {
        active,
        problems,
        extra: None,
        reserve: 0.0,
        maximized: false,
    }
}

/// The header of the bottom panel, as made by [`header`].
#[derive(IntoElement)]
pub(crate) struct Header {
    active: Tab,
    problems: usize,
    extra: Option<AnyElement>,
    reserve: f32,
    maximized: bool,
}

impl Header {
    /// Puts `extra` between the tabs and the buttons, which keeps at least `reserve` pixels, at a
    /// zoom of one, before the tabs take the room.
    pub(crate) fn extra(mut self, extra: AnyElement, reserve: f32) -> Self {
        self.extra = Some(extra);
        self.reserve = reserve;
        self
    }

    /// Whether the panel fills the window's body.
    pub(crate) fn maximized(mut self, maximized: bool) -> Self {
        self.maximized = maximized;
        self
    }
}

impl RenderOnce for Header {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (active, problems, maximized) = (self.active, self.problems, self.maximized);
        // How wide the row is drawn is known after it is, so the tabs are laid out for it on the
        // frame after the one that learned it.
        let width = window.use_keyed_state((active.id(), 0_usize), cx, |_, _| f32::INFINITY);
        let view = window.current_view();
        let known = *width.read(cx);
        let width_of = |label: &str| pill_width(label, window, cx);
        let all = Tab::all(cx);
        let mut widths: Vec<f32> = all
            .iter()
            .map(|tab| width_of(&tab.label(problems, cx)))
            .collect();
        let showing = all.iter().position(|tab| *tab == active).unwrap_or(0);
        let room = known - AROUND - self.reserve;
        let short = squeezed(&widths, showing, room);
        if short {
            widths[showing] = width_of(&active.short_label(problems, cx));
        }
        let shown = drawn(&widths, showing, room);
        let theme = cx.theme();
        let tab = |tab: Tab| {
            let selected = tab == active;
            TabItem::new(tab.id())
                .shape(TabShape::Pill)
                .label(if selected && short {
                    tab.short_label(problems, cx)
                } else {
                    tab.label(problems, cx)
                })
                .tip(with_shortcut(&tab.label(problems, cx), &*tab.show(), cx))
                .selected(selected)
                .on_click(move |_, window, cx| {
                    if !selected {
                        window.dispatch_action(tab.show(), cx);
                    }
                })
        };
        let left_out: Vec<Tab> = all
            .iter()
            .zip(&shown)
            .filter(|(_, shown)| !**shown)
            .map(|(tab, _)| *tab)
            .collect();
        // A bar like the one of the tabs of the editor, with its line above instead of below: the
        // pills have the same room above, below and beside them.
        top_bar::row()
            .relative()
            .px(zoomed(PILL_INSET))
            .gap(zoomed(GAP))
            .items_center()
            .border_t(hairline())
            .border_color(theme.border)
            .child(measure(width, view))
            // In a panel too narrow for everything the tabs that do not fit are in the menu, not
            // cut off. The button of the menu is outside the row that clips, so that no width,
            // however narrow, takes it away with the tab it follows.
            .child(
                h_flex()
                    .min_w_0()
                    .overflow_hidden()
                    .gap_1()
                    .items_center()
                    .children(
                        all.iter()
                            .zip(&shown)
                            .filter(|(_, shown)| **shown)
                            .map(|(each, _)| tab(*each)),
                    ),
            )
            .when(!left_out.is_empty(), |row| {
                row.child(more_tabs(&left_out, cx))
            })
            // What the panel adds shares the rest of the row and gives way before the buttons,
            // keeping the room the panel said it cannot do without.
            .child(
                h_flex()
                    .flex_1()
                    .min_w(zoomed(self.reserve))
                    .overflow_hidden()
                    .justify_end()
                    .children(self.extra),
            )
            .child(panel_buttons(maximized, cx))
    }
}

/// Learns how wide the row is, as it is drawn, into `width`, and has the view `view` drawn again
/// when that changes, as the tabs it shows depend on it.
fn measure(width: Entity<f32>, view: EntityId) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), _, cx| {
            let now = unscale(bounds.size.width.as_f32());
            if (*width.read(cx) - now).abs() > 0.5 {
                width.update(cx, |known, _| *known = now);
                cx.defer(move |cx| cx.notify(view));
            }
        },
    )
    .absolute()
    .size_full()
}

/// The buttons at the end of the row: maximize or restore, and close.
fn panel_buttons(maximized: bool, cx: &App) -> impl IntoElement {
    h_flex()
        .flex_none()
        .gap_0p5()
        .child(
            IconButton::new("bottom-maximize", maximize_icon(maximized))
                .size(FieldSize::Small)
                .tooltip(with_shortcut(
                    maximize_tip(maximized),
                    &ToggleMaximizedPanel,
                    cx,
                ))
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(ToggleMaximizedPanel), cx);
                }),
        )
        .child(
            IconButton::new("bottom-close", IconName::X)
                .size(FieldSize::Small)
                .tooltip("Close Panel")
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(CloseBottomPanel), cx);
                }),
        )
}

/// The chevron that lists the tabs that did not fit, and shows the one that is chosen.
fn more_tabs(left_out: &[Tab], cx: &App) -> impl IntoElement + use<> {
    let items: Vec<(String, Tab)> = left_out
        .iter()
        .map(|tab| (tab.label(0, cx), *tab))
        .collect();
    IconButton::new("bottom-more-tabs", IconName::ChevronDown)
        .size(FieldSize::Small)
        .tooltip("More Tabs")
        .dropdown("bottom-more-tabs-menu", move |_, _| {
            items.iter().fold(Menu::new(), |menu, (label, tab)| {
                menu.item(MenuItem::dispatch(label.clone(), tab.show()))
            })
        })
}

fn maximize_icon(maximized: bool) -> IconName {
    if maximized {
        IconName::Minimize2
    } else {
        IconName::Maximize2
    }
}

fn maximize_tip(maximized: bool) -> &'static str {
    if maximized {
        "Restore Panel Size"
    } else {
        "Maximize Panel"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Problems, Terminal and Debug Console, roughly as wide as they are drawn.
    const WIDTHS: [f32; 3] = [78.0, 70.0, 100.0];
    /// All three and the gaps between them.
    const ALL: f32 = 78.0 + 70.0 + 100.0 + 2.0 * GAP;
    /// All three, each as narrow as a pill gets, and the gaps between them.
    const SHRUNK: f32 = 3.0 * PILL_MIN_WIDTH + 2.0 * GAP;

    #[test]
    fn tabs_that_fit_are_all_drawn() {
        assert_eq!(drawn(&WIDTHS, 0, ALL), [true, true, true]);
        assert_eq!(drawn(&WIDTHS, 2, 900.0), [true, true, true]);
        assert_eq!(drawn(&WIDTHS, 1, f32::INFINITY), [true, true, true]);
    }

    #[test]
    fn tabs_give_up_width_before_any_of_them_goes() {
        // Too narrow for the tabs whole, wide enough for each at its least.
        assert_eq!(drawn(&WIDTHS, 0, ALL - 1.0), [true, true, true]);
        assert_eq!(drawn(&WIDTHS, 2, SHRUNK), [true, true, true]);
        assert!(fit_shrunk(&WIDTHS, SHRUNK));
        assert!(!fit_shrunk(&WIDTHS, SHRUNK - 0.5));
    }

    #[test]
    fn a_tab_shorter_than_the_least_keeps_its_width() {
        assert!((floor(30.0) - 30.0).abs() < f32::EPSILON);
        assert!((floor(WIDTHS[2]) - PILL_MIN_WIDTH).abs() < f32::EPSILON);
        let small = [30.0, 30.0, 30.0];
        assert!(fit_shrunk(&small, 3.0 * 30.0 + 2.0 * GAP));
        assert!(!fit_shrunk(&small, 3.0 * 30.0 + 2.0 * GAP - 0.5));
    }

    #[test]
    fn past_their_least_the_last_tabs_go_first_and_leave_room_for_the_button() {
        // One short of the tabs at their least, the third tab goes; the button for it needs
        // room of its own, so with the second one's room short as well it goes too.
        assert_eq!(drawn(&WIDTHS, 0, SHRUNK - 0.5), [true, true, false]);
        let two = PILL_MIN_WIDTH + GAP + BUTTON + GAP + PILL_MIN_WIDTH;
        assert_eq!(drawn(&WIDTHS, 0, two), [true, true, false]);
        assert_eq!(drawn(&WIDTHS, 0, two - 0.5), [true, false, false]);
    }

    #[test]
    fn the_tab_showing_always_stays() {
        assert_eq!(drawn(&WIDTHS, 2, 100.0), [false, false, true]);
        assert_eq!(drawn(&WIDTHS, 1, 0.0), [false, true, false]);
        // Taking the room of the one showing first, the others fill what is left in order.
        assert_eq!(
            drawn(&WIDTHS, 2, 2.0 * PILL_MIN_WIDTH + BUTTON + 2.0 * GAP),
            [true, false, true]
        );
    }

    #[test]
    fn the_tab_showing_gives_up_its_long_label_only_when_it_cannot_stand_beside_the_button() {
        let own = WIDTHS[2] + GAP + BUTTON;
        // Tabs that shrink to fit are not squeezed, however little room the long label has.
        assert!(!squeezed(&WIDTHS, 2, ALL));
        assert!(!squeezed(&WIDTHS, 2, SHRUNK));
        assert!(!squeezed(&WIDTHS, 2, own));
        assert!(squeezed(&WIDTHS, 2, own - 1.0));
        // When everything fits, nothing is squeezed, however the tabs compare to the button.
        assert!(!squeezed(&WIDTHS, 0, 900.0));
    }

    #[test]
    fn a_tab_that_does_not_fit_does_not_hide_a_later_one_that_does() {
        let widths = [200.0, 30.0, 30.0];
        assert_eq!(
            drawn(&widths, 2, 30.0 + GAP + BUTTON + GAP + 30.0 + GAP),
            [false, true, true]
        );
    }
}
