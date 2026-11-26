//! The bar over the page: back, forward, reload, the address, and the
//! buttons for responsive mode, the developer tools and the rest.

use std::time::Duration;
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::{FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Animation, AnimationExt as _, AnyElement, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, div, px, relative,
};
use vireo_ui::menu::{DropdownMenuExt as _, Menu, MenuItem};
use vireo_ui::zoom::zoomed;

use super::{
    BrowserView, CopyAddress, OpenInSystemBrowser, ToggleDevTools, ToggleLiveReload,
    ToggleResponsive,
};

/// Height of the bar.
pub(super) const HEIGHT: f32 = 38.0;
/// How long the loading line takes to cross the bar.
const SWEEP: Duration = Duration::from_millis(1300);
/// How much of the bar's width the loading line is.
const LINE_SHARE: f32 = 0.28;

/// Which buttons of the bar stay in view, by the width of the tab. What does not fit is in the
/// menu at the end, so that the address keeps room to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Visible {
    /// The developer tools and the system browser.
    tools: bool,
    /// The switch of responsive mode.
    responsive: bool,
}

/// The least width of the tab at which the tool buttons are in the bar.
const WIDTH_FOR_TOOLS: f32 = 560.0;
/// The least width of the tab at which the responsive button is in the bar.
const WIDTH_FOR_RESPONSIVE: f32 = 420.0;

impl Visible {
    /// What fits a tab of `width` pixels; a tab that has not been measured yet is wide.
    fn at(width: f32) -> Self {
        let measured = width > 0.0;
        Self {
            tools: !measured || width >= WIDTH_FOR_TOOLS,
            responsive: !measured || width >= WIDTH_FOR_RESPONSIVE,
        }
    }
}

impl BrowserView {
    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let small =
            |id: &'static str, icon: Lucide| IconButton::new(id, icon).size(FieldSize::Small);
        let secure = self.url.starts_with("https://");
        let address_icon = if secure { Lucide::Lock } else { Lucide::Globe };
        let address = TextField::new("browser-address", &self.address)
            .size(FieldSize::Small)
            .leading(address_icon)
            .flex_1()
            .rounded_full();
        let responsive = self.frame.is_some();
        let has_page = !self.url.is_empty();
        let visible = Visible::at(self.paint.space.get().0);
        let more = more_menu(self.live_reload, responsive, has_page, visible);
        let reload = if self.loading {
            small("browser-stop", Lucide::X)
                .tooltip("Stop")
                .on_click(cx.listener(|this, _, window, cx| this.stop(window, cx)))
        } else {
            small("browser-reload", Lucide::RefreshCw)
                .tooltip("Reload")
                .shortcut("F5")
                .disabled(!has_page)
                .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
        };
        div()
            .relative()
            .flex_none()
            .w_full()
            .child(
                h_flex()
                    .h(zoomed(HEIGHT))
                    .px(zoomed(12.0))
                    .gap(zoomed(2.0))
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border)
                    .bg(vireo_ui::color(
                        cx.vireo_theme().colors.tab_inactive_background,
                    ))
                    .child(
                        small("browser-back", Lucide::ArrowLeft)
                            .tooltip("Back")
                            .shortcut("Alt+Left")
                            .disabled(!self.reach.0)
                            .on_click(cx.listener(|this, _, _, cx| this.go_back(cx))),
                    )
                    .child(
                        small("browser-forward", Lucide::ArrowRight)
                            .tooltip("Forward")
                            .shortcut("Alt+Right")
                            .disabled(!self.reach.1)
                            .on_click(cx.listener(|this, _, _, cx| this.go_forward(cx))),
                    )
                    .child(reload)
                    .child(div().w(zoomed(6.0)).flex_none())
                    .child(address)
                    .child(div().w(zoomed(6.0)).flex_none())
                    .when(visible.responsive, |bar| {
                        bar.child(
                            small("browser-responsive", Lucide::Smartphone)
                                .tooltip("Responsive Design Mode")
                                .shortcut("Ctrl+Shift+M")
                                .toggled(responsive)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_responsive(cx);
                                })),
                        )
                    })
                    .when(visible.tools, |bar| {
                        bar.child(
                            small("browser-devtools", Lucide::SquareTerminal)
                                .tooltip("Developer Tools")
                                .shortcut("F12")
                                .disabled(!has_page)
                                .on_click(
                                    cx.listener(|this, _, _, _| this.webview.open_devtools()),
                                ),
                        )
                        .child(
                            small("browser-system", Lucide::ExternalLink)
                                .tooltip("Open in System Browser")
                                .disabled(!has_page)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_in_system_browser(cx);
                                })),
                        )
                    })
                    .child(more),
            )
            .when(self.loading, |bar| bar.child(loading_line(theme.accent)))
            .into_any_element()
    }
}

/// The button at the end of the bar and the menu it opens: the switches of the tab and the
/// ways out of it.
fn more_menu(live: bool, responsive: bool, has_page: bool, visible: Visible) -> impl IntoElement {
    div()
        .id("browser-more")
        .child(
            IconButton::new("browser-more-button", Lucide::Ellipsis)
                .size(FieldSize::Small)
                .tooltip("More"),
        )
        .dropdown_menu(move |_, _| {
            Menu::new()
                .item(
                    MenuItem::action("Reload on Changes", ToggleLiveReload)
                        .icon(Lucide::Zap)
                        .checked(live),
                )
                .when(!visible.responsive, |menu| {
                    menu.item(
                        MenuItem::action("Responsive Design Mode", ToggleResponsive)
                            .icon(Lucide::Smartphone)
                            .checked(responsive),
                    )
                })
                .when(!visible.tools, |menu| {
                    menu.item(
                        MenuItem::action("Developer Tools", ToggleDevTools)
                            .icon(Lucide::SquareTerminal)
                            .disabled(!has_page),
                    )
                })
                .separator()
                .item(MenuItem::action("Copy Address", CopyAddress).icon(Lucide::Copy))
                .item(
                    MenuItem::action("Open in System Browser", OpenInSystemBrowser)
                        .icon(Lucide::ExternalLink)
                        .disabled(!has_page),
                )
        })
}

/// A short line that runs along the bottom edge of the bar while a page loads.
fn loading_line(color: vireo_ui::gpui::Hsla) -> impl IntoElement {
    div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .h(px(2.0))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .h_full()
                .w(relative(LINE_SHARE))
                .bg(color)
                .with_animation(
                    "browser-loading",
                    Animation::new(SWEEP).repeat(),
                    |line, delta| line.left(relative(delta * (1.0 + LINE_SHARE) - LINE_SHARE)),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Visible = Visible {
        tools: true,
        responsive: true,
    };

    #[test]
    fn a_wide_tab_keeps_every_button_and_a_narrow_one_keeps_the_address() {
        assert_eq!(Visible::at(900.0), ALL);
        assert_eq!(
            Visible::at(WIDTH_FOR_TOOLS - 1.0),
            Visible {
                tools: false,
                responsive: true
            }
        );
        assert_eq!(
            Visible::at(WIDTH_FOR_RESPONSIVE - 1.0),
            Visible {
                tools: false,
                responsive: false
            }
        );
    }

    #[test]
    fn a_tab_that_is_not_measured_yet_shows_everything() {
        assert_eq!(Visible::at(0.0), ALL);
    }
}
