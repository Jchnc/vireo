use vireo_editor_core::{Editor, LineEnding, Point};
use vireo_ui::gpui::InteractiveElement as _;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, App, Div, Hsla, IntoElement, ParentElement as _, Pixels, SharedString,
    Styled as _, TextRun, Window, div, font,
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
use crate::workspace::{LspSummary, Phase, RemoteBadge, ServerLimit, TaskStatus};
use vireo_ui::zoom::{crisp, zoomed};

pub(crate) const HEIGHT: f32 = vireo_ui::list::STATUS_BAR_HEIGHT;

/// The least the branch keeps of its width in a narrow bar: its icon and the start of its name.
const BRANCH_MIN_WIDTH: f32 = 88.0;

/// The least the remote machine's name keeps of its width: its icon and the start of its name.
const REMOTE_MIN_WIDTH: f32 = 72.0;

/// The least of a bar the entries on its left keep, before the zoom: the counts of problems and
/// the start of the branch. The entries on the right give way to them.
const LEFT_MIN_WIDTH: f32 = 160.0;

/// The size of the text of the bar, before the zoom.
const TEXT: f32 = 12.0;

/// The room an entry takes around its text on each side, before the zoom.
const ENTRY_PAD: f32 = 8.0;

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

/// An entry on the right of the bar.
struct Entry {
    label: SharedString,
    action: Option<Box<dyn Action>>,
    /// How long the entry stays as the bar narrows, from 0, which goes last.
    rank: usize,
}

/// How many entries fit in `room`, taking them in the order of their ranks: the widths are
/// given from the entry that goes last to the one that goes first.
fn entries_that_fit(widths: &[f32], room: f32) -> usize {
    let mut used = 0.0;
    widths
        .iter()
        .take_while(|width| {
            used += **width;
            used <= room
        })
        .count()
}

/// The width of `label` as an entry of the bar draws it, with the room around it.
fn entry_width(label: &str, window: &Window, cx: &App) -> f32 {
    let text: SharedString = label.to_owned().into();
    let run = TextRun {
        len: text.len(),
        font: font(cx.theme().font_family.clone()),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text, zoomed(TEXT), &[run], None);
    line.width.as_f32() + 2.0 * zoomed(ENTRY_PAD).as_f32()
}

/// The status bar of a window `width` wide. What does not fit in a narrow one goes from the
/// right, the one that matters least first: the encoding, the line ending, the indentation, the
/// language, and the position of the cursor last.
pub(crate) fn render(
    shown: &Shown,
    summary: &LspSummary,
    width: Pixels,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<> {
    let indentation = if shown.insert_spaces {
        format!("Spaces: {}", shown.tab_width)
    } else {
        format!("Tab Size: {}", shown.tab_width)
    };
    let line_ending = match shown.line_ending {
        LineEnding::Lf => "LF",
        LineEnding::CrLf => "CRLF",
    };
    let entry = |label: SharedString, action: Option<Box<dyn Action>>, rank| Entry {
        label,
        action,
        rank,
    };
    // The cursor's column counts characters, as Go to Line takes them.
    let entries = [
        entry(
            format!(
                "Ln {}, Col {}",
                shown.cursor.row + 1,
                shown.cursor.column + 1
            )
            .into(),
            Some(Box::new(GoToLine)),
            0,
        ),
        entry(indentation.into(), Some(Box::new(SelectIndentation)), 2),
        entry("UTF-8".into(), None, 4),
        entry(line_ending.into(), Some(Box::new(SelectLineEnding)), 3),
        entry(
            SharedString::from(shown.language.as_deref().unwrap_or("Plain Text").to_owned()),
            Some(Box::new(SelectLanguage)),
            1,
        ),
    ];
    let mut by_rank: Vec<(usize, f32)> = entries
        .iter()
        .map(|entry| (entry.rank, entry_width(&entry.label, window, cx)))
        .collect();
    by_rank.sort_by_key(|&(rank, _)| rank);
    let room = width.as_f32() - zoomed(LEFT_MIN_WIDTH).as_f32() - 2.0 * zoomed(4.0).as_f32();
    let widths: Vec<f32> = by_rank.iter().map(|&(_, width)| width).collect();
    let kept = entries_that_fit(&widths, room);
    bar(cx).child(left(summary, cx)).children(
        entries
            .into_iter()
            .enumerate()
            .filter(|(_, entry)| entry.rank < kept)
            .map(|(index, Entry { label, action, .. })| {
                StatusItem::new(("status-item", index))
                    .child(label)
                    // What is a little wider than was measured is cut, not drawn over the
                    // entries beside it.
                    .truncate()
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
    let restricted = summary.restricted.then(|| restricted_item(cx));
    h_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        // What does not fit is cut, and never drawn under the entries on the right.
        .overflow_hidden()
        .children(restricted)
        .children(server_limits(&summary.limits, cx))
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
        .children(summary.extra.iter().map(extra_item))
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

/// A status bar item of an extension, as the window resolved it.
#[derive(Clone)]
pub(crate) struct ExtraStatus {
    /// The extension's id and the item's.
    pub key: (String, String),
    pub text: String,
    /// The path of the icon drawn before the text.
    pub icon: Option<SharedString>,
    pub tooltip: Option<String>,
    /// The command a click runs.
    pub command: Option<String>,
    /// Work that goes on, which a spinner stands for.
    pub busy: bool,
    /// The progress notice a click cancels, by its number.
    pub cancel: Option<u64>,
}

fn extra_item(item: &ExtraStatus) -> StatusItem {
    let id = SharedString::from(format!("status-extra:{}:{}", item.key.0, item.key.1));
    StatusItem::new(id)
        .when_some(item.icon.clone(), |entry, path| {
            entry.icon(Icon::default().path(path))
        })
        .when_some(item.tooltip.clone(), |entry, text| {
            entry.tooltip(Tip::new(text))
        })
        .when_some(item.command.clone(), |entry, command| {
            entry.on_click(move |_, _, cx| crate::extensions::run_in_window(command.clone(), cx))
        })
        .when_some(item.cancel, |entry, id| {
            let extension = item.key.0.clone();
            entry.on_click(move |_, _, cx| {
                crate::extensions::system::cancel_progress(&extension, id, cx);
            })
        })
        .child(
            h_flex()
                .gap_1p5()
                .min_w_0()
                .when(item.busy, |row| {
                    row.child(div().flex_none().child(Spinner::new().size(12.0)))
                })
                .child(div().min_w_0().truncate().child(item.text.clone())),
        )
        .truncate()
}

/// How the connection to the machine of the window stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    /// Signed in.
    Up,
    /// Lost, and being tried again: which try it is on.
    Retrying(u32),
    /// Lost, and left for the person to bring back.
    Lost,
}

impl Link {
    fn of(badge: &RemoteBadge) -> Self {
        match (badge.up, badge.retry) {
            (true, _) => Self::Up,
            (false, Some(attempt)) => Self::Retrying(attempt),
            (false, None) => Self::Lost,
        }
    }
}

/// The machine the window works on: its name, which says by its mark and a word whether the
/// connection is up, being got back or lost, and a menu under a click with what can be done
/// about it.
fn remote_item(badge: &RemoteBadge, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let link = Link::of(badge);
    let note = if badge.files_only {
        "Files only: the terminal, git, search and language servers are off."
    } else {
        "Files, terminal, git and search run on the host."
    };
    let item = StatusItem::new("remote-indicator");
    let (item, tip) = match link {
        Link::Up => (
            item.icon(IconName::Server)
                .icon_color(
                    badge
                        .tint
                        .map_or(theme.primary, |tint| tint_color(tint, cx)),
                )
                .child(badge.name.clone()),
            Tip::new(format!("{}: connected", badge.name)).detail(note),
        ),
        Link::Retrying(attempt) => (
            item.child(
                h_flex()
                    .gap_1p5()
                    .child(Spinner::new().size(13.0).color(theme.warning))
                    .child(format!("{} · Reconnecting…", badge.name)),
            ),
            Tip::new(format!("{}: connection lost", badge.name)).detail(format!(
                "Trying again, {attempt} of {}. Choose Reconnect to try right away.",
                vireo_remote::reconnect::RETRIES
            )),
        ),
        Link::Lost => (
            item.icon(IconName::Unplug)
                .icon_color(theme.warning)
                .child(format!("{} · Lost", badge.name)),
            Tip::new(format!("{}: connection lost", badge.name))
                .detail("Choose Reconnect to get it back."),
        ),
    };
    let item = item.truncate().min_w(zoomed(REMOTE_MIN_WIDTH)).tooltip(tip);
    let (name, files_only) = (badge.name.clone(), badge.files_only);
    div()
        .id("remote-menu")
        .h_full()
        .flex_none()
        .child(item)
        .dropdown_menu(move |_, _| {
            let reconnect =
                || MenuItem::action("Reconnect", RemoteReconnect).icon(IconName::RotateCw);
            let mut menu = Menu::new().header(if files_only {
                format!("{name} (SFTP)")
            } else {
                name.to_string()
            });
            if link != Link::Up {
                menu = menu.item(reconnect());
            }
            menu = menu.item(
                MenuItem::action("Open Another Folder…", RemoteOpenFolder)
                    .icon(IconName::FolderOpen),
            );
            if link == Link::Up {
                menu = menu.item(reconnect());
            }
            menu.item(MenuItem::action("Disconnect", RemoteDisconnect).icon(IconName::Unplug))
                .separator()
                .item(MenuItem::action("Show Remote", ShowRemote).icon(IconName::Server))
        })
        .into_any_element()
}

/// The mark that a folder of the window is restricted: its name, a tip that says what that
/// means, and a click that opens what can be done about it.
fn restricted_item(cx: &App) -> impl IntoElement + use<> {
    StatusItem::new("restricted")
        .icon(IconName::ShieldAlert)
        .icon_color(cx.theme().warning)
        .child("Restricted")
        .tooltip(
            Tip::new("Restricted mode").detail(
                "Tasks, debugging, tests and project tools are off, language servers run in a safe mode and git runs without hooks. Click to manage trust.",
            ),
        )
        .on_click(|_, window, cx| {
            window.dispatch_action(Box::new(crate::actions::ManageTrust), cx);
        })
}

/// The language servers that a folder that is not trusted limits: the one that is, by name, or how
/// many; what is limited about each is on hover, and a click says what restricted mode is.
fn server_limits(limits: &[ServerLimit], cx: &App) -> Option<impl IntoElement + use<>> {
    let first = limits.first()?;
    let label = match limits {
        [only] if only.held => format!("{} off", only.server),
        [only] => format!("{} in safe mode", only.server),
        many => format!("{} servers limited", many.len()),
    };
    let detail = limits
        .iter()
        .map(|limit| format!("{}: {}", limit.server, limit.what))
        .collect::<Vec<_>>()
        .join("\n");
    let warning = cx.theme().warning;
    let item = StatusItem::new("server-limits")
        .icon(IconName::ShieldAlert)
        .icon_color(warning)
        .child(label)
        .truncate()
        .tooltip(
            Tip::new(if first.held && limits.len() == 1 {
                "A language server is not started"
            } else {
                "Language servers in restricted mode"
            })
            .detail(detail),
        )
        .on_click(|_, window, cx| {
            window.dispatch_action(Box::new(crate::actions::ShowRestrictions), cx);
        });
    Some(item)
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
        .h(crisp(HEIGHT))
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
    fn entries_go_from_the_one_that_matters_least() {
        let widths = [90.0, 60.0, 70.0, 40.0, 50.0];
        assert_eq!(entries_that_fit(&widths, 400.0), 5);
        assert_eq!(entries_that_fit(&widths, 310.0), 5);
        assert_eq!(entries_that_fit(&widths, 309.0), 4);
        assert_eq!(entries_that_fit(&widths, 219.0), 2);
        assert_eq!(entries_that_fit(&widths, 150.0), 2);
        assert_eq!(entries_that_fit(&widths, 89.0), 0);
        assert_eq!(entries_that_fit(&widths, -10.0), 0);
    }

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
