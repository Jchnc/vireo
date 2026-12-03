//! What the terminal's header keeps of its shells and buttons as the panel narrows.
//!
//! Wide, the header shows a chip for each shell, which scroll when there are more than fit, and
//! the buttons that start, restart and kill one. Narrower, the strip of chips gives way to one
//! button that lists the shells, and in a panel too narrow even for that, the shells and the
//! buttons are all behind one menu. The tabs of the panel keep their whole width until then;
//! once the shells are all in one button, the tabs give up width with an ellipsis, and the ones
//! that still do not fit go behind a chevron, as [`crate::bottom_tabs`] says, the one showing
//! last.

use std::cell::Cell;
use std::rc::Rc;

use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::{
    AnyElement, Context, EntityId, IntoElement, SharedString, Styled as _, canvas,
};
use vireo_ui::menu::{Menu, MenuItem};
use vireo_ui::zoom::unscale;

use super::TerminalPanel;
use crate::bottom_tabs;

/// The width of a button of the header, at a zoom of one.
const BUTTON: f32 = FieldSize::Small.height();
/// The space between two buttons.
const GAP: f32 = 4.0;
/// The space between the chips and the buttons.
pub(super) const SPACER: f32 = 6.0;
/// What the three buttons take, with the space before them and the gaps it comes with.
const BUTTONS: f32 = 3.0 * BUTTON + 2.0 * GAP + SPACER + 2.0 * GAP;
/// The least the strip of chips is worth showing at: a chip with its icon and the start of its
/// name.
const STRIP_MIN: f32 = 80.0;

/// How much of the shells and the buttons the header shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Level {
    /// A chip for each shell, and the three buttons.
    Strip,
    /// One button that lists the shells, and the three buttons.
    Sessions,
    /// One button that holds the shells and the three buttons.
    Overflow,
}

impl Level {
    /// The level for a header `width` wide, at a zoom of one, whose tabs are `tabs` wide all
    /// together: the first of the levels whose room is left once every tab has its own. The
    /// tabs are what the panel is for, so the shells give way before any tab does.
    pub(super) fn of(width: f32, tabs: f32) -> Self {
        let room = width - bottom_tabs::AROUND - tabs;
        if room >= Self::Strip.reserve() {
            Self::Strip
        } else if room >= Self::Sessions.reserve() {
            Self::Sessions
        } else {
            Self::Overflow
        }
    }

    /// What the header keeps of its width for the shells and the buttons, at a zoom of one,
    /// before the tabs take the rest.
    pub(super) fn reserve(self) -> f32 {
        match self {
            Self::Strip => BUTTONS + STRIP_MIN,
            Self::Sessions => BUTTONS + BUTTON,
            Self::Overflow => BUTTON,
        }
    }
}

/// Learns how wide the panel is, as it is drawn, into `width`, at a zoom of one, and has the view
/// `view` drawn again when that changes, as the header it shows depends on it.
pub(super) fn measure(width: Rc<Cell<f32>>, view: EntityId) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), _, cx| {
            let now = unscale(bounds.size.width.as_f32());
            if (width.get() - now).abs() > 0.5 {
                width.set(now);
                cx.defer(move |cx| cx.notify(view));
            }
        },
    )
    .absolute()
    .size_full()
}

impl TerminalPanel {
    /// The button that lists the shells, the one showing ticked.
    pub(super) fn sessions_button(
        &self,
        labels: &[SharedString],
        cx: &Context<Self>,
    ) -> AnyElement {
        let menu = self.sessions_menu_for(labels, cx);
        IconButton::new("terminal-sessions", Lucide::SquareTerminal)
            .size(FieldSize::Small)
            .tooltip("Terminals")
            .dropdown("terminal-sessions-menu", move |_, _| menu())
            .into_any_element()
    }

    /// The button that holds everything the header has: the shells and the three buttons.
    pub(super) fn overflow_button(
        &self,
        labels: &[SharedString],
        cx: &Context<Self>,
    ) -> AnyElement {
        let sessions = self.sessions_menu_for(labels, cx);
        let panel = cx.entity().downgrade();
        IconButton::new("terminal-more", Lucide::Ellipsis)
            .size(FieldSize::Small)
            .tooltip("Terminal")
            .dropdown("terminal-more-menu", move |_, _| {
                sessions()
                    .separator()
                    .item(MenuItem::new("New Terminal").icon(Lucide::Plus).on_view(
                        &panel,
                        |this, window, cx| {
                            this.add_session(cx);
                            window.focus(&this.focus_handle, cx);
                        },
                    ))
                    .item(
                        MenuItem::new("Restart")
                            .icon(Lucide::RotateCcw)
                            .on_view(&panel, |this, _, cx| this.restart(cx)),
                    )
                    .item(
                        MenuItem::new("Kill Terminal")
                            .icon(Lucide::Trash)
                            .on_view(&panel, |this, _, cx| this.close_session(this.active, cx)),
                    )
            })
            .into_any_element()
    }

    /// A menu of the shells, which each choose themselves when it is picked, as a closure that
    /// makes it when the button opens.
    fn sessions_menu_for(
        &self,
        labels: &[SharedString],
        cx: &Context<Self>,
    ) -> impl Fn() -> Menu + 'static {
        let labels = labels.to_vec();
        let active = self.active;
        let panel = cx.entity().downgrade();
        move || {
            labels
                .iter()
                .enumerate()
                .fold(Menu::new(), |menu, (index, label)| {
                    menu.item(
                        MenuItem::new(label.clone())
                            .icon(Lucide::SquareTerminal)
                            .marked(index == active)
                            .on_view(&panel, move |this, window, cx| {
                                this.select_session(index, window, cx);
                            }),
                    )
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Problems, Terminal and Debug Console side by side, roughly as wide as they are drawn.
    const TABS: f32 = 256.0;

    #[test]
    fn a_wide_header_shows_the_strip_and_a_narrower_one_gives_it_up_in_steps() {
        assert_eq!(Level::of(900.0, TABS), Level::Strip);
        assert_eq!(Level::of(480.0, TABS), Level::Sessions);
        assert_eq!(Level::of(400.0, TABS), Level::Overflow);
    }

    #[test]
    fn the_shells_give_way_before_any_tab_does() {
        // Wide enough for the tabs and the three buttons, but not for a chip beside them.
        let tight = bottom_tabs::AROUND + TABS + Level::Strip.reserve() - 1.0;
        assert_ne!(Level::of(tight, TABS), Level::Strip);
        // More tabs, as extensions add, leave less for the shells.
        assert_eq!(Level::of(470.0, TABS), Level::Sessions);
        assert_eq!(Level::of(470.0, TABS + 200.0), Level::Overflow);
    }

    #[test]
    fn the_shells_leave_the_tabs_their_whole_width_until_they_are_one_button() {
        // At every width the header takes the first level that leaves the tabs their whole
        // width; only once the shells are down to their last button do the tabs get less.
        let mut width = 300.0;
        while width < 900.0 {
            let level = Level::of(width, TABS);
            let left = width - bottom_tabs::AROUND - level.reserve();
            assert!(
                left >= TABS || level == Level::Overflow,
                "{level:?} at {width}"
            );
            width += 1.0;
        }
    }

    #[test]
    fn each_level_starts_where_the_one_before_leaves_off() {
        let edge = |level: Level| bottom_tabs::AROUND + TABS + level.reserve();
        assert_eq!(Level::of(edge(Level::Strip), TABS), Level::Strip);
        assert_eq!(Level::of(edge(Level::Strip) - 0.5, TABS), Level::Sessions);
        assert_eq!(Level::of(edge(Level::Sessions), TABS), Level::Sessions);
        assert_eq!(
            Level::of(edge(Level::Sessions) - 0.5, TABS),
            Level::Overflow
        );
    }

    #[test]
    fn a_level_asks_for_less_than_the_one_before() {
        assert!(Level::Strip.reserve() > Level::Sessions.reserve());
        assert!(Level::Sessions.reserve() > Level::Overflow.reserve());
    }

    #[test]
    fn a_header_not_yet_measured_shows_everything() {
        assert_eq!(Level::of(f32::INFINITY, TABS), Level::Strip);
    }
}
