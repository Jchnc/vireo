use vireo_editor_core::{Editor, LineEnding, Point};
use vireo_ui::gpui::InteractiveElement as _;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, App, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div,
};
use vireo_ui::list::StatusItem;
use vireo_ui::loading::Spinner;
use vireo_ui::menu::{DropdownMenuExt as _, Menu, MenuItem};
use vireo_ui::tip::Tip;

use crate::actions::{
    CheckoutBranch, GitPublish, GitSync, GoToLine, RemoteDisconnect, RemoteOpenFolder,
    RemoteReconnect, SelectIndentation, SelectLanguage, SelectLineEnding, ShowRemote,
    ShowTaskOutput,
};
use crate::branch_summary::{self, BranchSummary};
use crate::remote_panel::tint_color;
use crate::tasks::status::{Outcome, duration_text};
use crate::workspace::{LspSummary, Phase, RemoteBadge, TaskStatus};
use vireo_ui::zoom::zoomed;

pub(crate) const HEIGHT: f32 = vireo_ui::list::STATUS_BAR_HEIGHT;

/// The least the branch keeps of its width in a narrow bar: its icon and the start of its name.
const BRANCH_MIN_WIDTH: f32 = 88.0;

/// The least the remote machine's name keeps of its width: its icon and the start of its name.
const REMOTE_MIN_WIDTH: f32 = 72.0;

/// What the status bar shows of the editor it is for, which is when it has to be drawn again
/// for the editor: the cursor blinks and scrolls and selects without changing any of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    cursor: Point,
    insert_spaces: bool,
    tab_width: usize,
    line_ending: LineEnding,
    language: Option<String>,
}

impl Shown {
    pub(crate) fn of(editor: &Editor, language: Option<&str>) -> Self {
        let settings = editor.settings();
        Self {
            cursor: editor.cursor_point(),
            insert_spaces: settings.insert_spaces,
            tab_width: settings.tab_width,
            line_ending: editor.buffer().line_ending(),
            language: language.map(ToOwned::to_owned),
        }
    }
}

pub(crate) fn render(shown: &Shown, summary: &LspSummary, cx: &App) -> impl IntoElement + use<> {
    let indentation = if shown.insert_spaces {
        format!("Spaces: {}", shown.tab_width)
    } else {
        format!("Tab Size: {}", shown.tab_width)
    };
    let line_ending = match shown.line_ending {
        LineEnding::Lf => "LF",
        LineEnding::CrLf => "CRLF",
    };
    // The cursor's column counts characters, as Go to Line takes them.
    let items: [(SharedString, Option<Box<dyn Action>>); 5] = [
        (
            format!(
                "Ln {}, Col {}",
                shown.cursor.row + 1,
                shown.cursor.column + 1
            )
            .into(),
            Some(Box::new(GoToLine)),
        ),
        (indentation.into(), Some(Box::new(SelectIndentation))),
        ("UTF-8".into(), None),
        (line_ending.into(), Some(Box::new(SelectLineEnding))),
        (
            SharedString::from(shown.language.as_deref().unwrap_or("Plain Text").to_owned()),
            Some(Box::new(SelectLanguage)),
        ),
    ];
    bar(cx)
        .child(left(summary, cx))
        .children(
            items
                .into_iter()
                .enumerate()
                .map(|(index, (label, action))| {
                    StatusItem::new(("status-item", index))
                        .child(label)
                        .when_some(action, |item, action| {
                            item.on_click(move |_, window, cx| {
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
    let count = |icon: IconName, count: usize, color| {
        h_flex()
            .gap_1()
            .child(Icon::new(icon).with_size(zoomed(13.0)).text_color(color))
            .child(count.to_string())
    };
    let branch = summary.branch.as_ref().map(|branch| {
        StatusItem::new("branch")
            .icon(IconName::GitBranch)
            .child(branch.name.clone())
            .truncate()
            // The name gives way to a narrow bar, but not to nothing.
            .min_w(zoomed(BRANCH_MIN_WIDTH))
            .tooltip("Checkout to…")
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(CheckoutBranch), cx);
            })
    });
    let sync = summary
        .branch
        .as_ref()
        .filter(|branch| branch.can_sync)
        .map(|branch| sync_button(branch, cx));
    let remote = summary.remote.as_ref().map(|badge| remote_item(badge, cx));
    h_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        // What does not fit is cut, and never drawn under the entries on the right.
        .overflow_hidden()
        .children(remote)
        .children(branch)
        .children(sync)
        .child(
            StatusItem::new("problem-counts")
                .gap_2()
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
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(crate::actions::ToggleProblems), cx);
                }),
        )
        .children(summary.task.as_ref().map(|task| task_item(task, cx)))
        .children(
            summary
                .extra
                .iter()
                .enumerate()
                .map(|(index, text)| StatusItem::new(("status-extra", index))
                    .child(text.clone())
                    .truncate()),
        )
        .when_some(summary.stopped.clone(), |el, (name, reason)| {
            el.child(stopped_server(&name, &reason, cx))
        })
        .when_some(summary.activity.clone(), |el, activity| {
            el.child(
                StatusItem::new("status-activity")
                    // The last to be seen when the bar is narrow: its text gives way first.
                    .flex_shrink(1.0)
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .child(div().flex_none().child(Spinner::new().size(12.0)))
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w(zoomed(320.0))
                                    .truncate()
                                    .child(activity),
                            ),
                    ),
            )
        })
        .into_any_element()
}

/// The machine the window works on: its name, which says by its mark whether the connection is
/// up, and a menu under a click with what can be done about it.
fn remote_item(badge: &RemoteBadge, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (icon, color, state) = if badge.up {
        (
            IconName::Server,
            badge
                .tint
                .map_or(theme.primary, |tint| tint_color(tint, cx)),
            "connected",
        )
    } else {
        (IconName::Unplug, theme.warning, "connection lost")
    };
    let note = if badge.files_only {
        "Files only: the terminal, git, search and language servers are off."
    } else {
        "Files, terminal, git and search run on the host."
    };
    let item = StatusItem::new("remote-indicator")
        .icon(icon)
        .icon_color(color)
        .child(badge.name.clone())
        .truncate()
        .min_w(zoomed(REMOTE_MIN_WIDTH))
        .tooltip(Tip::new(format!("{}: {state}", badge.name)).detail(note));
    let (name, files_only) = (badge.name.clone(), badge.files_only);
    div()
        .id("remote-menu")
        .h_full()
        .flex_none()
        .child(item)
        .dropdown_menu(move |_, _| {
            Menu::new()
                .header(if files_only {
                    format!("{name} (SFTP)")
                } else {
                    name.to_string()
                })
                .item(
                    MenuItem::action("Open Another Folder…", RemoteOpenFolder)
                        .icon(IconName::FolderOpen),
                )
                .item(MenuItem::action("Reconnect", RemoteReconnect).icon(IconName::RotateCw))
                .item(MenuItem::action("Disconnect", RemoteDisconnect).icon(IconName::Unplug))
                .separator()
                .item(MenuItem::action("Show Remote", ShowRemote).icon(IconName::Server))
        })
        .into_any_element()
}

/// The task that ran last: a spinner and its name while it runs, then
/// whether it worked and how long it took. A click shows its terminal.
fn task_item(task: &TaskStatus, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let item = StatusItem::new("task-status").on_click(|_, window, cx| {
        window.dispatch_action(Box::new(ShowTaskOutput), cx);
    });
    match task.phase {
        Phase::Running => item.tooltip(format!("{} is running", task.name)).child(
            h_flex()
                .gap_1()
                .child(Spinner::new().size(13.0).color(theme.muted_foreground))
                .child(task.name.clone()),
        ),
        Phase::Done(outcome, took) => {
            let (icon, color) = match outcome {
                Outcome::Succeeded => (IconName::CircleCheck, theme.success),
                Outcome::Failed(_) => (IconName::CircleX, theme.danger),
                Outcome::Stopped => (IconName::Ban, theme.muted_foreground),
            };
            item.icon(icon)
                .icon_color(color)
                .tooltip(outcome.describe(&task.name, took))
                .child(format!("{} · {}", task.name, duration_text(took)))
                .truncate()
        }
    }
}

/// The sync button: the branch's commits to pull and push, and a click that synchronizes, or
/// publishes a branch that has no upstream yet.
fn sync_button(branch: &BranchSummary, cx: &App) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let publish = branch.upstream.is_none();
    StatusItem::new("sync")
        .child(branch_summary::sync_icon(branch, zoomed(13.0), muted))
        .children(branch_summary::counts(branch, muted))
        .tooltip(branch.tooltip())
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
    let warning = cx.theme().warning;
    let tip = if reason.is_empty() {
        Tip::new(format!("{name} stopped"))
    } else {
        Tip::new(reason.to_owned()).copyable()
    }
    .detail("Click to restart the language servers");
    StatusItem::new("stopped-server")
        .icon(IconName::TriangleAlert)
        .icon_color(warning)
        .child(format!("{name} stopped"))
        .truncate()
        .tooltip(tip)
        .on_click(|_, window, cx| {
            window.dispatch_action(Box::new(crate::actions::RestartLanguageServers), cx);
        })
}

fn bar(cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .h(zoomed(HEIGHT))
        .flex_none()
        .px_1()
        .bg(theme.status_bar)
        .border_t_1()
        .border_color(theme.status_bar_border)
        .text_size(zoomed(12.0))
        .text_color(theme.muted_foreground)
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::{Buffer, Editor, Motion};

    use super::*;

    #[test]
    fn what_is_shown_changes_with_the_cursor_and_not_with_what_blinks() {
        let mut editor = Editor::new(Buffer::new(
            "one
two
",
        ));
        let before = Shown::of(&editor, Some("Rust"));

        // Nothing the bar shows is different, however often the editor is told to draw.
        assert_eq!(Shown::of(&editor, Some("Rust")), before);

        editor.move_cursors(Motion::Right, false);
        assert_ne!(Shown::of(&editor, Some("Rust")), before);
        assert_ne!(Shown::of(&editor, Some("Plain Text")), before);
    }
}
