use vireo_editor_core::{Editor, LineEnding};
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex};
use vireo_ui::gpui::{
    App, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};

pub(crate) const HEIGHT: f32 = 24.0;

pub(crate) fn render(
    editor: &Editor,
    language: Option<&str>,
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

    bar(cx).children(
        items
            .into_iter()
            .map(|item| div().h_full().flex().items_center().px_2().child(item)),
    )
}

pub(crate) fn render_empty(cx: &App) -> impl IntoElement + use<> {
    bar(cx)
}

fn bar(cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .h(px(HEIGHT))
        .flex_none()
        .justify_end()
        .px_1()
        .bg(theme.status_bar)
        .border_t_1()
        .border_color(theme.status_bar_border)
        .text_size(px(12.0))
        .text_color(theme.muted_foreground)
}
