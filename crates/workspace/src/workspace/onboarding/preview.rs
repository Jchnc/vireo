//! A small picture of a theme: a window with its sidebar, tabs, lines of code
//! in the theme's syntax colors, a status bar and a command palette floating
//! over it, all drawn from the theme's own colors so that every theme can be
//! seen at once, whichever one is showing.

use vireo_theme::{Appearance, Color, Theme};
use vireo_ui::color;
use vireo_ui::focus::FocusRing as _;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    App, BoxShadow, Div, ElementId, FontWeight, InteractiveElement as _, ParentElement as _,
    Stateful, Styled as _, div, point, px,
};
use vireo_ui::zoom::{crisp, zoomed};

/// Height of the picture.
const HEIGHT: f32 = 136.0;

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
        .h(zoomed(6.0))
        .items_center()
        .gap(zoomed(5.0))
        .pl(zoomed(indent))
        .children(words.iter().map(|(width, ink)| {
            div()
                .h(zoomed(4.0))
                .w(zoomed(*width))
                .rounded_full()
                .bg(color(*ink))
        }))
}

/// The sidebar: the bird in the accent over a few entries.
fn sidebar(theme: &Theme) -> Div {
    let ui = &theme.colors;
    v_flex()
        .w(zoomed(40.0))
        .h_full()
        .flex_none()
        .gap(zoomed(5.0))
        .px(zoomed(8.0))
        .pt(zoomed(9.0))
        .bg(color(ui.sidebar_background))
        .child(div().size(zoomed(8.0)).rounded_full().bg(color(ui.accent)))
        .children([20.0, 14.0, 17.0].map(|width| {
            div()
                .mt(zoomed(2.0))
                .h(zoomed(3.0))
                .w(zoomed(width))
                .rounded_full()
                .bg(color(ui.text_muted).opacity(0.7))
        }))
}

/// The command palette that floats over the code.
fn palette(theme: &Theme) -> Div {
    let ui = &theme.colors;
    div()
        .absolute()
        .top(zoomed(26.0))
        .left(zoomed(88.0))
        .right(zoomed(14.0))
        .child(
            v_flex()
                .gap(zoomed(5.0))
                .px(zoomed(8.0))
                .py(zoomed(7.0))
                .rounded(zoomed(6.0))
                .border_1()
                .border_color(color(ui.border))
                .bg(color(ui.elevated_surface))
                .shadow(vec![BoxShadow {
                    color: vireo_ui::gpui::black().opacity(0.28),
                    offset: point(px(0.0), zoomed(4.0)),
                    blur_radius: zoomed(10.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
                .child(
                    div()
                        .h(zoomed(4.0))
                        .w(zoomed(46.0))
                        .rounded_full()
                        .bg(color(ui.text)),
                )
                .child(
                    div()
                        .h(zoomed(10.0))
                        .rounded(zoomed(3.0))
                        .bg(color(ui.accent).opacity(0.3)),
                ),
        )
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
    let tabs = h_flex()
        .h(zoomed(16.0))
        .bg(color(ui.tab_inactive_background))
        .child(
            div()
                .flex()
                .items_center()
                .px(zoomed(8.0))
                .h_full()
                .bg(color(ui.tab_active_background))
                .child(
                    div()
                        .h(zoomed(3.0))
                        .w(zoomed(28.0))
                        .rounded_full()
                        .bg(color(ui.text)),
                ),
        );
    let code = v_flex()
        .gap(zoomed(6.0))
        .p(zoomed(10.0))
        .child(line(
            0.0,
            &[(18.0, keyword), (28.0, function), (10.0, text)],
        ))
        .child(line(12.0, &[(16.0, kind), (36.0, text)]))
        .child(line(12.0, &[(46.0, string)]))
        .child(line(0.0, &[(38.0, comment)]))
        .child(line(0.0, &[(14.0, keyword), (24.0, kind)]));
    let status = h_flex()
        .h(zoomed(9.0))
        .bg(color(ui.statusbar_background))
        .child(div().h_full().w(zoomed(32.0)).bg(color(ui.accent)));
    v_flex()
        .relative()
        .h(crisp(HEIGHT))
        .w_full()
        .overflow_hidden()
        .rounded(zoomed(10.0))
        .border_1()
        .border_color(color(ui.border))
        .bg(color(ui.editor_background))
        .child(
            h_flex()
                .flex_1()
                .min_h_0()
                .child(sidebar(theme))
                .child(v_flex().flex_1().h_full().child(tabs).child(code)),
        )
        .child(status)
        .child(palette(theme))
}

/// A card that shows `theme` and says whether it is the one in use: the
/// chosen one is ringed in the accent and tinted.
pub(super) fn card(
    id: impl Into<ElementId>,
    theme: &Theme,
    active: bool,
    cx: &App,
) -> Stateful<Div> {
    let chrome = cx.theme();
    let (primary, muted, ring) = (chrome.primary, chrome.muted_foreground, chrome.ring);
    let (hover, radius) = (chrome.foreground.opacity(0.045), chrome.radius_lg);
    let kind = match theme.appearance {
        Appearance::Dark => "Dark",
        Appearance::Light => "Light",
    };
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .p(zoomed(6.0))
        .rounded(radius)
        .border_2()
        .border_color(if active {
            primary
        } else {
            vireo_ui::gpui::transparent_black()
        })
        .cursor_pointer()
        .tab_index(0)
        .focus_ring(ring)
        .when(active, |el| el.bg(primary.opacity(0.08)))
        .when(!active, |el| el.hover(move |style| style.bg(hover)))
        .child(picture(theme))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px(zoomed(4.0))
                .pt(zoomed(9.0))
                .pb(zoomed(3.0))
                .child(
                    h_flex()
                        .min_w_0()
                        .items_baseline()
                        .gap_2()
                        .child(
                            div()
                                .text_size(zoomed(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(theme.name.clone()),
                        )
                        .child(div().text_size(zoomed(12.0)).text_color(muted).child(kind)),
                )
                .when(active, |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(zoomed(18.0))
                            .rounded_full()
                            .bg(primary)
                            .text_color(chrome.primary_foreground)
                            .child(Icon::new(IconName::Check).with_size(zoomed(11.0))),
                    )
                }),
        )
}
