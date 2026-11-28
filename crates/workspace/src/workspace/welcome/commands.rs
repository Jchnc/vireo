//! The commands the welcome page offers, set out like the entries of a
//! command palette: an icon and a name, and at the end the keys, written
//! quietly rather than as key caps. They stand in two columns where the page
//! is wide enough, and in one list where it is not.

use vireo_ui::focus::FocusRing as _;
use vireo_ui::form::IconButton;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, Context, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Stateful, StatefulInteractiveElement as _, Styled, div, relative,
};
use vireo_ui::loading::Spinner;
use vireo_ui::zoom::{crisp, zoomed};

use crate::actions::{
    CloneRepository, CommandPalette, ConnectToHost, GoToFile, NewFile, NewRequestTab, Open,
    OpenFolder,
};
use crate::keybindings::shortcut;
use crate::workspace::Workspace;

/// How many of the commands the first column has, the rest standing in the second.
const COLUMN: usize = 4;
/// Space between the two columns.
const COLUMN_GAP: f32 = 24.0;
/// Height of an entry.
const ENTRY_HEIGHT: f32 = 32.0;

/// A command the page offers.
pub(super) struct Command {
    id: &'static str,
    icon: IconName,
    title: &'static str,
    action: Box<dyn Action>,
}

/// Every command, the ones that start work first.
pub(super) fn all() -> [Command; 8] {
    let command = |id, icon, title, action: Box<dyn Action>| Command {
        id,
        icon,
        title,
        action,
    };
    [
        command(
            "open-folder",
            IconName::FolderOpen,
            "Open Folder",
            Box::new(OpenFolder),
        ),
        command(
            "clone",
            IconName::CloudDownload,
            "Clone Repository",
            Box::new(CloneRepository),
        ),
        command(
            "new-file",
            IconName::FilePlus,
            "New File",
            Box::new(NewFile),
        ),
        command(
            "new-request",
            IconName::SendHorizontal,
            "New Request",
            Box::new(NewRequestTab),
        ),
        command(
            "connect",
            IconName::Server,
            "Connect to Remote",
            Box::new(ConnectToHost),
        ),
        command("open-file", IconName::File, "Open File", Box::new(Open)),
        command(
            "go-to-file",
            IconName::Search,
            "Go to File",
            Box::new(GoToFile),
        ),
        command(
            "commands",
            IconName::ListFilter,
            "Show All Commands",
            Box::new(CommandPalette),
        ),
    ]
}

/// How the commands are laid out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Style {
    /// Two columns side by side, rather than one list.
    pub columns: bool,
    /// Whether the keys of a command are written at the end of its entry.
    pub keys: bool,
}

impl Workspace {
    /// The commands in the `style` given; the clone one turns into its
    /// progress while a clone runs.
    pub(super) fn render_commands(&self, style: Style, cx: &mut Context<Self>) -> AnyElement {
        let entries: Vec<AnyElement> = all()
            .into_iter()
            .enumerate()
            .map(|(index, command)| {
                if command.id == "clone" && self.cloning() {
                    return self.render_clone_progress(cx);
                }
                let keys = shortcut(&*command.action, cx).filter(|_| style.keys);
                let action = command.action;
                entry(
                    command.id,
                    command.icon,
                    command.title,
                    keys,
                    index == 0,
                    cx,
                )
                .on_click(move |_, window, cx| {
                    window.dispatch_action(action.boxed_clone(), cx);
                })
                .into_any_element()
            })
            .collect();
        if !style.columns {
            return v_flex().w_full().children(entries).into_any_element();
        }
        // Each column is read down, the ones that start work leading the first.
        let mut entries = entries.into_iter();
        let first: Vec<AnyElement> = entries.by_ref().take(COLUMN).collect();
        h_flex()
            .w_full()
            .items_start()
            .gap(zoomed(COLUMN_GAP))
            .child(v_flex().flex_1().min_w_0().children(first))
            .child(v_flex().flex_1().min_w_0().children(entries))
            .into_any_element()
    }

    /// The clone entry while a clone runs: what git is doing, how far it
    /// got and a way to stop it.
    fn render_clone_progress(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (primary, muted) = (theme.primary, theme.muted_foreground);
        let (name, status, percent) = self.clone_status().unwrap_or_default();
        let bar = div()
            .absolute()
            .left(zoomed(12.0))
            .right(zoomed(12.0))
            .bottom(zoomed(3.0))
            .h(zoomed(2.0))
            .rounded_full()
            .bg(theme.foreground.opacity(0.08))
            .child(
                div()
                    .h_full()
                    .rounded_full()
                    .bg(primary)
                    .w(relative(f32::from(percent.unwrap_or(4)) / 100.0)),
            );
        div()
            .id("clone")
            .relative()
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .h(crisp(ENTRY_HEIGHT + 14.0))
            .px_3()
            .rounded(theme.radius)
            .bg(primary.opacity(0.07))
            .child(
                div()
                    .flex_none()
                    .text_color(primary)
                    .child(Spinner::new().size(16.0).color(primary)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(zoomed(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(format!("Cloning {name}")),
                    )
                    .child(
                        div()
                            .text_size(zoomed(11.5))
                            .text_color(muted)
                            .truncate()
                            .child(status),
                    ),
            )
            .child(
                IconButton::new("clone-cancel", IconName::X)
                    .tooltip("Stop cloning")
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_clone(cx))),
            )
            .child(bar)
            .into_any_element()
    }
}

/// One entry: the icon, the name and the keys that run the same command.
/// `lead` draws it in the accent.
fn entry(
    id: &'static str,
    icon: IconName,
    title: &'static str,
    keys: Option<String>,
    lead: bool,
    cx: &Context<Workspace>,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (primary, muted, ring) = (theme.primary, theme.muted_foreground, theme.ring);
    let (hover, active) = (theme.list_hover, theme.list_active);
    div()
        .id(ElementId::from(id))
        .flex()
        .items_center()
        .gap_3()
        .h(crisp(ENTRY_HEIGHT))
        .px_3()
        .rounded(theme.radius)
        .cursor_pointer()
        .tab_index(0)
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(active))
        .focus_ring(ring)
        .child(
            div()
                .flex_none()
                .text_color(if lead { primary } else { muted })
                .child(Icon::new(icon).with_size(zoomed(16.0))),
        )
        .child(
            div()
                .flex_1()
                .whitespace_nowrap()
                .text_size(zoomed(13.5))
                .when(lead, |el| el.font_weight(FontWeight::MEDIUM))
                .child(title),
        )
        .children(keys.map(|keys| {
            div()
                .flex_none()
                .text_size(zoomed(11.5))
                .text_color(muted.opacity(0.75))
                .child(keys)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_has_its_own_id() {
        let mut ids: Vec<&str> = all().iter().map(|command| command.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all().len());
    }

    #[test]
    fn the_commands_that_start_work_come_first() {
        let commands = all();
        assert_eq!(commands[0].id, "open-folder");
        assert_eq!(commands[COLUMN - 1].id, "new-request");
        assert_eq!(commands[COLUMN].id, "connect");
    }
}
