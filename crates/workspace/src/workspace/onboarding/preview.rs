//! A small picture of a theme: a sidebar, tabs, lines of code in the
//! theme's syntax colors and a status bar, all drawn from its own colors so
//! that every theme can be seen at once, whichever one is showing.

use vireo_theme::{Appearance, Color, Theme};
use vireo_ui::color;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    App, Div, ElementId, FontWeight, InteractiveElement as _, ParentElement as _, Stateful,
    Styled as _, div, px, transparent_black,
};

/// Height of the picture.
const HEIGHT: f32 = 92.0;

/// The color of the syntax capture `key`, or `fallback` when the theme leaves it out.
fn syntax(theme: &Theme, key: &str, fallback: Color) -> Color {
    theme
        .syntax
        .get(key)
        .and_then(|style| style.color)
        .unwrap_or(fallback)
}

/// A line of code: a bar for each word, in the color of what it is.
fn line(indent: f32, words: &[(f32, Color)]) -> Div {
    h_flex()
        .gap(px(4.0))
        .pl(px(indent))
        .children(words.iter().map(|(width, ink)| {
            div()
                .h(px(4.0))
                .w(px(*width))
                .rounded_full()
                .bg(color(*ink))
        }))
}

/// The picture of `theme`.
fn picture(theme: &Theme) -> Div {
    let ui = &theme.colors;
    let text = ui.editor_foreground;
    let keyword = syntax(theme, "keyword", ui.accent);
    let function = syntax(theme, "function", ui.accent);
    let string = syntax(theme, "string", text);
    let kind = syntax(theme, "type", text);
    let comment = syntax(theme, "comment", ui.text_muted);
    let sidebar = v_flex()
        .w(px(34.0))
        .h_full()
        .gap(px(4.0))
        .p(px(6.0))
        .bg(color(ui.sidebar_background))
        .children([22.0, 16.0, 19.0].map(|width| {
            div()
                .h(px(3.0))
                .w(px(width))
                .rounded_full()
                .bg(color(ui.text_muted))
        }));
    let tabs = h_flex()
        .h(px(14.0))
        .bg(color(ui.tab_inactive_background))
        .child(
            div()
                .flex()
                .items_center()
                .px(px(6.0))
                .h_full()
                .bg(color(ui.tab_active_background))
                .child(
                    div()
                        .h(px(3.0))
                        .w(px(26.0))
                        .rounded_full()
                        .bg(color(ui.text)),
                ),
        );
    let code = v_flex()
        .gap(px(5.0))
        .p(px(8.0))
        .child(line(
            0.0,
            &[(16.0, keyword), (24.0, function), (10.0, text)],
        ))
        .child(line(10.0, &[(14.0, kind), (30.0, text)]))
        .child(line(10.0, &[(40.0, string)]))
        .child(line(0.0, &[(34.0, comment)]))
        .child(line(0.0, &[(12.0, keyword), (20.0, kind)]));
    let status = h_flex()
        .h(px(8.0))
        .bg(color(ui.statusbar_background))
        .child(div().h_full().w(px(28.0)).bg(color(ui.accent)));
    v_flex()
        .h(px(HEIGHT))
        .w_full()
        .overflow_hidden()
        .rounded(px(8.0))
        .border_1()
        .border_color(color(ui.border))
        .bg(color(ui.editor_background))
        .child(
            h_flex()
                .flex_1()
                .min_h_0()
                .child(sidebar)
                .child(v_flex().flex_1().h_full().child(tabs).child(code)),
        )
        .child(status)
}

/// A card that shows `theme` and says whether it is the one in use.
pub(super) fn card(
    id: impl Into<ElementId>,
    theme: &Theme,
    active: bool,
    cx: &App,
) -> Stateful<Div> {
    let chrome = cx.theme();
    let (primary, muted) = (chrome.primary, chrome.muted_foreground);
    let (hover, radius) = (chrome.foreground.opacity(0.05), chrome.radius_lg);
    let kind = match theme.appearance {
        Appearance::Dark => "Dark",
        Appearance::Light => "Light",
    };
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .p(px(5.0))
        .rounded(radius)
        .border_2()
        .border_color(if active { primary } else { transparent_black() })
        .cursor_pointer()
        .tab_index(0)
        .when(!active, |el| el.hover(move |style| style.bg(hover)))
        .focus_visible(move |style| style.border_color(primary.opacity(0.6)))
        .child(picture(theme))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px(px(3.0))
                .pt(px(7.0))
                .pb(px(2.0))
                .child(
                    v_flex()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(theme.name.clone()),
                        )
                        .child(div().text_size(px(11.0)).text_color(muted).child(kind)),
                )
                .when(active, |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(18.0))
                            .rounded_full()
                            .bg(primary)
                            .text_color(chrome.primary_foreground)
                            .child(Icon::new(IconName::Check).with_size(px(11.0))),
                    )
                }),
        )
}
