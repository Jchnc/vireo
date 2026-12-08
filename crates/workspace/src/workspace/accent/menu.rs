//! The dot in the title bar and the menu it opens, in which the window's accent is chosen.
//!
//! The dot is the window's accent where it is seen first. Pressing it opens the palette with the
//! other ways to choose: a hex code that is typed, the color of the repository, and none. A window
//! without an accent has no dot, but a small pill to add a color with shows beside its folder's
//! name while the pointer is on the name or on the pill, so that the title stays clean.
//!
//! The pill sits outside the bounds of the name, and a pointer that crosses to it leaves the name
//! for a moment: the pill is shown by what either of the two reports, and goes only a short while
//! after both have, so that reaching for it does not make it vanish.

use std::time::Duration;

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, WeakEntity, Window, div, hsla,
};
use vireo_ui::menu::{DropdownMenuExt as _, Menu, MenuItem, Section, Swatch};
use vireo_ui::swatch;
use vireo_ui::tip::{self, Tip};
use vireo_ui::title_bar::title_part;
use vireo_ui::zoom::zoomed;

use super::hex_field::HexField;
use crate::accent::{self, Accent, PALETTE, Setting, is_dark};
use crate::workspace::Workspace;

/// The width of the dot beside the folder's name in the title bar, at a zoom of one.
const DOT: f32 = 7.0;
/// The side of the square that takes the pointer for the dot, which is larger than the dot.
const SLOT: f32 = 18.0;
/// The width of the menu, at a zoom of one, which holds the ten colors of the palette in a row.
const MENU_WIDTH: f32 = 268.0;
/// How long the pill stays after the pointer left both the name and the pill, long enough to
/// cross the gap between them and to be reached for without aiming.
const HIDE_DELAY: Duration = Duration::from_millis(300);

/// Which of the two the pointer is on.
#[derive(Clone, Copy)]
enum Over {
    Name,
    Pill,
}

/// The pill that offers to add a color to a window without one, and whether it is there.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "where the pointer is, and what is shown, are separate facts"
)]
pub(super) struct Pill {
    on_title: bool,
    on_plus: bool,
    /// The menu of the pill is open, and the pointer is in it.
    menu_open: bool,
    shown: bool,
    /// The wait before it goes, which ends when this is dropped.
    leaving: Option<Task<()>>,
}

impl std::fmt::Debug for Pill {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Pill")
            .field("shown", &self.shown)
            .finish_non_exhaustive()
    }
}

impl Pill {
    /// Whether the pointer is on the name or on the pill, or the menu from it is open.
    fn wanted(&self) -> bool {
        self.on_title || self.on_plus || self.menu_open
    }
}

/// What the menu says is in use.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct State {
    /// The accent the window has, if any.
    current: Option<Accent>,
    /// Whether it is the one that follows the repository or the folder's name.
    following: bool,
    /// The color that following comes to, when there is a folder to follow.
    auto: Option<Accent>,
    /// Whether the folder's settings, or the user's, name an accent at all.
    set: bool,
}

impl State {
    /// Whether `color` is the one in use, as a choice of the palette.
    fn has(&self, color: Accent) -> bool {
        !self.following && self.current == Some(color)
    }
}

impl Workspace {
    /// What the accent menu shows as in use. It reads the repository's remote, so it is asked
    /// for when the menu opens and not for every frame.
    fn accent_state(&self) -> State {
        let setting = Setting::parse(&self.accent_text());
        let seed = self.accent_seed();
        State {
            current: self.accent.settled,
            following: setting == Setting::Auto,
            auto: seed.as_deref().map(Accent::derived),
            set: setting != Setting::Off,
        }
    }

    /// The folder's name for the title bar, with the dot of its accent before it, or the pill
    /// that adds one.
    pub(in crate::workspace) fn title_folder(
        &self,
        folder: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dot = self.accent_dot(window, cx);
        let on_name = cx.listener(|this, over: &bool, _, cx| {
            this.pill_hover(Over::Name, *over, cx);
        });
        h_flex()
            .id("title-folder")
            .relative()
            .h_full()
            .min_w_0()
            .flex_shrink_1()
            .items_center()
            // The pill is only offered while there is none to show.
            .when(self.accent_color(cx).is_none(), |row| row.on_hover(on_name))
            .children(dot)
            .child(title_part(folder).text_color(cx.theme().foreground))
            .into_any_element()
    }

    /// The pointer came onto or left the name or the pill. The pill is shown at once and goes
    /// after a short while, once the pointer is on neither.
    fn pill_hover(&mut self, part: Over, over: bool, cx: &mut Context<Self>) {
        let pill = &mut self.accent.pill;
        match part {
            Over::Name => pill.on_title = over,
            Over::Pill => pill.on_plus = over,
        }
        self.settle_pill(cx);
    }

    /// Shows the pill or starts to take it away, as the pointer and the menu say.
    fn settle_pill(&mut self, cx: &mut Context<Self>) {
        let pill = &mut self.accent.pill;
        if pill.wanted() {
            pill.leaving = None;
            if !pill.shown {
                pill.shown = true;
                cx.notify();
            }
        } else if pill.shown && pill.leaving.is_none() {
            pill.leaving = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HIDE_DELAY).await;
                let _ = this.update(cx, |this, cx| {
                    let pill = &mut this.accent.pill;
                    pill.leaving = None;
                    if !pill.wanted() {
                        pill.shown = false;
                        cx.notify();
                    }
                });
            }));
        }
    }

    /// The menu of the pill closed.
    pub(super) fn pill_menu_closed(&mut self, cx: &mut Context<Self>) {
        self.accent.pill.menu_open = false;
        self.settle_pill(cx);
    }

    /// The dot before the folder's name: the accent in a small circle, and the menu to change it
    /// from. Without an accent it is a pill that shows while the pointer is on the folder's name
    /// or on it, and takes no room.
    fn accent_dot(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let accent = self.accent_color(cx);
        if accent.is_none() && self.projects.is_empty() {
            return None;
        }
        // Not drawn while it is not wanted, which also leaves the title bar to be grabbed there.
        if accent.is_none() && !self.accent.pill.shown {
            return None;
        }
        let theme = cx.theme();
        let (muted, foreground) = (theme.muted_foreground, theme.foreground);
        let view = cx.entity().downgrade();
        let slot = div()
            .id("accent-dot")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(zoomed(SLOT))
            .rounded_full()
            .cursor_pointer()
            // The title bar is a place to grab the window by; this is not.
            .occlude();
        let (slot, tip) = match accent {
            Some(color) => (
                slot.hover(move |style| style.bg(color.opacity(0.2)))
                    .child(swatch::dot(DOT, color)),
                Tip::new("Window accent").detail("Click to choose another color"),
            ),
            None => (
                // Out of the flow, just before the name.
                slot.absolute()
                    .top_0()
                    .bottom_0()
                    .left(-zoomed(SLOT + 2.0))
                    .hover(move |style| style.bg(foreground.opacity(0.1)))
                    .text_color(muted)
                    .on_hover(cx.listener(|this, over: &bool, _, cx| {
                        this.pill_hover(Over::Pill, *over, cx);
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        // The pointer is in the menu next, which must not take the pill away.
                        this.accent.pill.menu_open = true;
                        this.settle_pill(cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(zoomed(14.0))
                            .rounded_full()
                            .border_1()
                            .border_color(muted.opacity(0.7))
                            .child(Icon::new(IconName::Plus).size(zoomed(9.0))),
                    ),
                Tip::new("Add a color to this window")
                    .detail("Marks its border and the dot beside its name"),
            ),
        };
        // What the menu shows is read as it opens.
        let menu = move |window: &mut Window, cx: &mut App| {
            let state = view
                .read_with(cx, |this, _| this.accent_state())
                .unwrap_or_default();
            accent_menu(&view, state, window, cx)
        };
        let slot = tip::attach(slot, &ElementId::from("accent-dot"), tip, window, cx);
        Some(slot.dropdown_menu(menu).into_any_element())
    }
}

/// The menu: the palette, a field for a hex code, and the other ways to choose.
fn accent_menu(
    window: &WeakEntity<Workspace>,
    state: State,
    view: &mut Window,
    cx: &mut App,
) -> Menu {
    let dark = is_dark(cx);
    // The tick of a swatch has to show on the color it is on.
    let mark = if dark {
        hsla(0.0, 0.0, 0.08, 1.0)
    } else {
        Hsla::white()
    };
    let colors = PALETTE.iter().map(|swatch| {
        let color = swatch.accent();
        Swatch::new(color.color(dark))
            .mark(mark)
            .tooltip(swatch.name)
            .checked(state.has(color))
            .on_view(window, move |this, window, cx| {
                this.save_accent(&color.hex(), window, cx);
            })
    });
    let menu = Menu::new().width(MENU_WIDTH);
    let field = cx.new(|cx| HexField::new(window.clone(), menu.closer(), state.current, view, cx));
    let focus = field.read(cx).focus_handle(cx);
    let preview = window.clone();
    // Whatever way the menu closes, the window goes back to the color it has.
    let section = Section::new(field, focus).on_close(move |_, cx| {
        let _ = preview.update(cx, |this, cx| {
            this.end_accent_preview(cx);
            this.pill_menu_closed(cx);
        });
    });
    let auto = MenuItem::new("Match repository").on_view(window, |this, window, cx| {
        this.save_accent(accent::AUTO, window, cx);
    });
    let auto = match state.auto {
        Some(color) => auto.swatch(color.color(dark)).checked(state.following),
        None => auto.icon(IconName::GitBranch),
    };
    menu.header("Window accent")
        .swatches(colors)
        .section(section)
        .separator()
        .item(auto)
        .item(
            MenuItem::new("No accent")
                .icon(IconName::CircleSlash)
                .disabled(!state.set)
                .on_view(window, |this, window, cx| {
                    this.save_accent("", window, cx);
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swatch_is_ticked_only_for_the_color_in_use_and_not_while_following() {
        let (blue, green) = (PALETTE[6].accent(), PALETTE[3].accent());
        let state = |following| State {
            current: Some(blue),
            following,
            auto: Some(blue),
            set: true,
        };
        assert!(state(false).has(blue));
        assert!(!state(false).has(green));
        // Following the repository is what is in use, and not the color it came to.
        assert!(!state(true).has(blue));
        assert!(!State::default().has(blue));
    }
}
