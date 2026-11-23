use vireo_editor_core::{Editor, LineEnding};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::tooltip::Tooltip;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use crate::actions::{
    CheckoutBranch, GitPublish, GitSync, GoToLine, SelectIndentation, SelectLanguage,
    SelectLineEnding,
};
use crate::branch_summary::{self, BranchSummary};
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
    // `cursor_point` counts characters, as Go to Line takes them.
    let column = cursor.column;
    let items: [(SharedString, Option<Box<dyn Action>>); 5] = [
        (
            format!("Ln {}, Col {}", cursor.row + 1, column + 1).into(),
            Some(Box::new(GoToLine)),
        ),
        (indentation.into(), Some(Box::new(SelectIndentation))),
        ("UTF-8".into(), None),
        (line_ending.into(), Some(Box::new(SelectLineEnding))),
        (
            SharedString::from(language.unwrap_or("Plain Text").to_owned()),
            Some(Box::new(SelectLanguage)),
        ),
    ];
    let hover = cx.theme().list_hover;
    bar(cx)
        .child(left(summary, cx))
        .children(
            items
                .into_iter()
                .enumerate()
                .map(|(index, (label, action))| {
                    div()
                        .id(("status-item", index))
                        .h_full()
                        .flex()
                        .items_center()
                        .px_2()
                        .child(label)
                        .when_some(action, |el, action| {
                            el.cursor_pointer()
                                .hover(move |style| style.bg(hover))
                                .on_click(move |_, window, cx| {
                                    window.dispatch_action(action.boxed_clone(), cx);
                                })
                        })
                }),
        )
}

pub(crate) fn render_empty(summary: &LspSummary, cx: &App) -> impl IntoElement + use<> {
    bar(cx).child(left(summary, cx))
}

/// Problem counts and language server activity, on the left.
fn left(summary: &LspSummary, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let hover = theme.list_hover;
    let count = |icon: IconName, count: usize, color| {
        h_flex()
            .h_full()
            .px_1p5()
            .gap_1()
            .child(Icon::new(icon).with_size(px(13.0)).text_color(color))
            .child(count.to_string())
    };
    let branch = summary.branch.as_ref().map(|branch| {
        h_flex()
            .id("branch")
            .h_full()
            .px_2()
            .gap_1()
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(
                Icon::new(IconName::GitBranch)
                    .with_size(px(13.0))
                    .text_color(theme.muted_foreground),
            )
            .child(branch.name.clone())
            .tooltip(vireo_ui::tooltip("Checkout to…"))
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(CheckoutBranch), cx);
            })
    });
    let sync = summary
        .branch
        .as_ref()
        .filter(|branch| branch.can_sync)
        .map(|branch| sync_button(branch, cx));
    h_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .children(branch)
        .children(sync)
        .child(
            h_flex()
                .id("problem-counts")
                .h_full()
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(crate::actions::ToggleProblems), cx);
                })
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
                )),
        )
        .children(
            summary
                .extra
                .iter()
                .map(|text| div().px_2().whitespace_nowrap().child(text.clone())),
        )
        .when_some(summary.stopped.clone(), |el, (name, reason)| {
            el.child(stopped_server(&name, &reason, cx))
        })
        .when_some(summary.activity.clone(), |el, activity| {
            el.child(
                div()
                    .min_w_0()
                    .max_w(px(320.0))
                    .px_2()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(activity),
            )
        })
        .into_any_element()
}

/// The sync button: the branch's commits to pull and push, and a click that synchronizes, or
/// publishes a branch that has no upstream yet.
fn sync_button(branch: &BranchSummary, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let hover = theme.list_hover;
    let publish = branch.upstream.is_none();
    h_flex()
        .id("sync")
        .h_full()
        .px_1p5()
        .gap_1()
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .child(branch_summary::sync_icon(
            branch,
            px(13.0),
            theme.muted_foreground,
        ))
        .children(branch_summary::counts(branch, theme.muted_foreground))
        .tooltip(vireo_ui::tooltip(branch.tooltip()))
        .on_click(move |_, window, cx| {
            let action: Box<dyn Action> = if publish {
                Box::new(GitPublish)
            } else {
                Box::new(GitSync)
            };
            window.dispatch_action(action, cx);
        })
}

/// A language server that stopped: why, on hover, and a restart on click.
fn stopped_server(name: &str, reason: &str, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let hover = theme.list_hover;
    let reason = SharedString::from(reason.to_owned());
    h_flex()
        .id("stopped-server")
        .h_full()
        .cursor_pointer()
        .px_2()
        .gap_1()
        .whitespace_nowrap()
        .hover(move |style| style.bg(hover))
        .child(
            Icon::new(IconName::TriangleAlert)
                .with_size(px(13.0))
                .text_color(theme.warning),
        )
        .child(format!("{name} stopped"))
        .tooltip(move |window, cx| {
            let reason = reason.clone();
            Tooltip::element(move |_, cx| {
                v_flex()
                    .max_w(px(380.0))
                    .gap_1()
                    .when(!reason.is_empty(), |el| el.child(reason.clone()))
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child("Click to restart the language servers"),
                    )
            })
            .build(window, cx)
        })
        .on_click(|_, window, cx| {
            window.dispatch_action(Box::new(crate::actions::RestartLanguageServers), cx);
        })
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
