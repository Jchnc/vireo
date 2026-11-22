use vireo_editor_core::{Editor, LineEnding};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};

use crate::workspace::LspSummary;

pub(crate) const HEIGHT: f32 = 24.0;

pub(crate) fn render(
    editor: &Editor,
    language: Option<&str>,
    summary: &LspSummary,
    cx: &App,
) -> impl IntoElement + use<> {
    let cursor = editor.cursor_point();
    let settings = editor.settings();
    let indentation = if settings.insert_spaces {
        format!("Spaces: {}", settings.tab_width)
    } else {
        format!("Tab Size: {}", settings.tab_width)
    };
    let line_ending = match editor.buffer().line_ending() {
        LineEnding::Lf => "LF",
        LineEnding::CrLf => "CRLF",
    };
    let items: [SharedString; 5] = [
        format!("Ln {}, Col {}", cursor.row + 1, cursor.column + 1).into(),
        indentation.into(),
        "UTF-8".into(),
        line_ending.into(),
        SharedString::from(language.unwrap_or("Plain Text").to_owned()),
    ];

    bar(cx).child(left(summary, cx)).children(
        items
            .into_iter()
            .map(|item| div().h_full().flex().items_center().px_2().child(item)),
    )
}

pub(crate) fn render_empty(summary: &LspSummary, cx: &App) -> impl IntoElement + use<> {
    bar(cx).child(left(summary, cx))
}

/// Problem counts and language server activity, on the left.
fn left(summary: &LspSummary, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let count = |icon: IconName, count: usize, color| {
        h_flex()
            .h_full()
            .px_1p5()
            .gap_1()
            .child(Icon::new(icon).with_size(px(13.0)).text_color(color))
            .child(count.to_string())
    };
    h_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .child(count(
            IconName::CircleX,
            summary.errors,
            if summary.errors > 0 {
                theme.danger
            } else {
                theme.muted_foreground
            },
        ))
        .child(count(
            IconName::TriangleAlert,
            summary.warnings,
            if summary.warnings > 0 {
                theme.warning
            } else {
                theme.muted_foreground
            },
        ))
        .when_some(summary.activity.clone(), |el, activity| {
            el.child(
                div()
                    .min_w_0()
                    .px_2()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(activity),
            )
        })
        .into_any_element()
}

fn bar(cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .h(px(HEIGHT))
        .flex_none()
        .px_1()
        .bg(theme.status_bar)
        .border_t_1()
        .border_color(theme.status_bar_border)
        .text_size(px(12.0))
        .text_color(theme.muted_foreground)
}
