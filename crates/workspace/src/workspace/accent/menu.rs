//! The dot in the title bar and the menu it opens, in which the window's accent is chosen.
//!
//! The dot is the window's accent where it is seen first. Pressing it opens the palette with the
//! other ways to choose: a hex code that is typed, the color of the repository, and none. A window
//! without an accent has no dot, but its folder's name shows a faint one to add a color with when
//! the pointer is on it, so that the title stays clean.

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex};
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, Styled as _, WeakEntity, Window, div, hsla,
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
/// The name of the group that shows the faint dot while the pointer is on the folder's name.
const GROUP: &str = "title-folder";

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
        let setting = Setting::parse(&self.window_settings.workbench.accent_color);
        let seed = self.local_folder().map(accent::folder_seed);
        State {
            current: self.accent.settled,
            following: setting == Setting::Auto,
            auto: seed.as_deref().map(Accent::derived),
            set: setting != Setting::Off,
        }
    }

    /// The folder's name for the title bar, with the dot of its accent before it.
    pub(in crate::workspace) fn title_folder(
        &self,
        folder: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dot = self.accent_dot(window, cx);
        h_flex()
            .group(GROUP)
            .relative()
            .min_w_0()
            .flex_shrink_1()
            .items_center()
            .children(dot)
            .child(title_part(folder).text_color(cx.theme().foreground))
            .into_any_element()
    }

    /// The dot before the folder's name: the accent in a small circle, and the menu to change it
    /// from. Without an accent it is an outline that shows while the pointer is on the folder's
    /// name, and takes no room.
    fn accent_dot(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let accent = self.accent_color(cx);
        if accent.is_none() && self.local_folder().is_none() {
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
                // Out of the flow, just before the name, and out of sight until it is wanted.
                slot.absolute()
                    .top_0()
                    .bottom_0()
                    .left(-zoomed(SLOT + 2.0))
                    .opacity(0.0)
                    .group_hover(GROUP, |style| style.opacity(1.0))
                    .hover(move |style| style.bg(foreground.opacity(0.1)))
                    .text_color(muted)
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
        let _ = preview.update(cx, Workspace::end_accent_preview);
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
