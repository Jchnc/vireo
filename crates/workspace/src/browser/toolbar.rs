//! The bar over the page: back, forward, reload, the address, and the
//! buttons for responsive mode, the developer tools and the rest.

use std::time::Duration;
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::{FieldFrame, FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Animation, AnimationExt as _, AnyElement, Context, Focusable as _, FontWeight, HighlightStyle,
    InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, StyledText, Window, div,
    px, relative,
};
use vireo_ui::menu::{DropdownMenuExt as _, Menu, MenuItem};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;
use vireo_webview::address::{self, Parts, Security};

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
    pub(super) fn render_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let small =
            |id: &'static str, icon: Lucide| IconButton::new(id, icon).size(FieldSize::Small);
        let address = self.address_element(window, cx);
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

/// The icon that stands for how far an address can be trusted.
fn security_icon(security: Security) -> Lucide {
    match security {
        Security::Secure => Lucide::Lock,
        Security::Local => Lucide::Server,
        Security::Open => Lucide::TriangleAlert,
        Security::File => Lucide::File,
        Security::Other => Lucide::Globe,
    }
}

/// What a tip says of an address's security: a name and a sentence.
fn security_tip(security: Security) -> Option<Tip> {
    let (name, detail) = match security {
        Security::Secure => ("Secure connection", "This page was loaded over HTTPS."),
        Security::Local => (
            "Local server",
            "This page comes from this computer, which needs no encryption.",
        ),
        Security::Open => (
            "Not secure",
            "This page was loaded over HTTP, which can be read on the way.",
        ),
        Security::File => ("Local file", "This page is a file of this computer."),
        Security::Other => return None,
    };
    Some(Tip::new(name).detail(detail))
}

/// The address written for reading: the host in full weight and the rest, which only says where
/// in it, muted. The ranges are of the text `lead + name + rest`.
fn reading_of(
    parts: &Parts,
    muted: vireo_ui::gpui::Hsla,
) -> (String, Vec<(std::ops::Range<usize>, HighlightStyle)>) {
    let text = format!("{}{}{}", parts.lead, parts.name, parts.rest);
    let name = parts.lead.len()..parts.lead.len() + parts.name.len();
    let quiet = HighlightStyle {
        color: Some(muted),
        ..HighlightStyle::default()
    };
    let strong = HighlightStyle {
        font_weight: Some(FontWeight::MEDIUM),
        ..HighlightStyle::default()
    };
    let mut ranges = Vec::new();
    if !parts.lead.is_empty() {
        ranges.push((0..name.start, quiet));
    }
    ranges.push((name.clone(), strong));
    if !parts.rest.is_empty() {
        ranges.push((name.end..text.len(), quiet));
    }
    (text, ranges)
}

impl BrowserView {
    /// The address: read, in two weights, until it is clicked, and then a field to type in.
    fn address_element(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let parts = address::parts(&self.url);
        let editing = self.url.is_empty() || self.address.focus_handle(cx).is_focused(window);
        if !editing {
            return self.address_reading(parts.as_ref(), cx);
        }
        let icon = parts
            .as_ref()
            .map_or(Lucide::Globe, |parts| security_icon(parts.security));
        TextField::new("browser-address", &self.address)
            .size(FieldSize::Small)
            .quiet(true)
            .leading(icon)
            .flex_1()
            .rounded_full()
            .into_any_element()
    }

    /// The address when it is not being edited: a lock for how far the page can be trusted, then
    /// the host, then the rest of the address muted. A click on it edits it.
    fn address_reading(&self, parts: Option<&Parts>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let size = FieldSize::Small;
        let (muted, warning) = (
            theme.muted_foreground,
            vireo_ui::color(cx.vireo_theme().colors.warning),
        );
        let security = parts.map(|parts| parts.security);
        let icon = security.map_or(Lucide::Globe, security_icon);
        let tint = if security == Some(Security::Open) {
            warning.into()
        } else {
            muted
        };
        let mark = Tipped::new(
            "browser-security",
            security_tip(security.unwrap_or(Security::Other))
                .unwrap_or_else(|| Tip::new("Address")),
            div()
                .id("browser-security")
                .h_full()
                .flex()
                .items_center()
                .child(Icon::new(icon).size(zoomed(size.icon())).text_color(tint)),
        );
        let text = match parts {
            Some(parts) => {
                let (text, ranges) = reading_of(parts, muted);
                StyledText::new(text).with_highlights(ranges)
            }
            None => StyledText::new(address::display(&self.url)),
        };
        FieldFrame::new("browser-address-reading")
            .size(size)
            .quiet(true)
            .focus_on_press(self.address.focus_handle(cx))
            .flex_1()
            .rounded_full()
            .cursor_text()
            .child(
                div()
                    .flex_none()
                    .h_full()
                    .pl(zoomed(size.inset()))
                    .child(mark),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(zoomed(size.gap()))
                    .pr(zoomed(size.inset()))
                    .truncate()
                    .child(text),
            )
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

    fn parts(url: &str) -> Parts {
        address::parts(url).expect("an address")
    }

    #[test]
    fn the_host_is_written_in_weight_and_the_rest_is_muted() {
        let muted = vireo_ui::gpui::hsla(0.0, 0.0, 0.5, 1.0);
        let (text, ranges) = reading_of(&parts("https://docs.rs/url/latest?x=1"), muted);
        assert_eq!(text, "docs.rs/url/latest?x=1");
        let spans: Vec<_> = ranges.iter().map(|(range, _)| range.clone()).collect();
        assert_eq!(spans, [0..7, 7..22]);
        assert!(ranges[0].1.font_weight.is_some());
        assert_eq!(ranges[1].1.color, Some(muted));
    }

    #[test]
    fn a_host_alone_has_nothing_muted_after_it() {
        let muted = vireo_ui::gpui::hsla(0.0, 0.0, 0.5, 1.0);
        let (text, ranges) = reading_of(&parts("http://localhost:5173/"), muted);
        assert_eq!(text, "localhost:5173");
        assert_eq!(ranges.len(), 1);
    }

    #[test]
    fn a_file_is_led_by_its_folder_in_muted_type() {
        let muted = vireo_ui::gpui::hsla(0.0, 0.0, 0.5, 1.0);
        let (text, ranges) = reading_of(&parts("file:///c:/site/index.html"), muted);
        assert!(text.ends_with("index.html"));
        assert_eq!(ranges.len(), 2);
        assert_eq!(ranges[0].1.color, Some(muted));
        assert_eq!(ranges[1].0.end, text.len());
    }

    #[test]
    fn only_addresses_that_are_not_https_say_they_are_not_secure() {
        assert_eq!(security_icon(Security::Secure), Lucide::Lock);
        assert_eq!(security_icon(Security::Open), Lucide::TriangleAlert);
        assert!(security_tip(Security::Other).is_none());
        assert!(security_tip(Security::Open).is_some());
    }
}
