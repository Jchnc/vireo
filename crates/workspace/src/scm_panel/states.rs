//! What the panel shows where there is nothing to list: no folder, no repository to track the
//! folder, and a working tree with nothing in it to commit, which takes a line.

use vireo_git::HeadCommit;
use vireo_ui::form::FieldSize;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, div,
};
use vireo_ui::list::ListRow;
use vireo_ui::sidebar::{EmptyState, LinkButton};
use vireo_ui::tip::{Tip, Tipped};

use super::{ScmEvent, ScmPanel};
use crate::local_history::{ago, now_seconds};
use vireo_ui::zoom::zoomed;

impl ScmPanel {
    /// No folder is open.
    pub(super) fn render_no_folder() -> impl IntoElement + use<> {
        EmptyState::new(IconName::FolderOpen, "No folder open")
            .hint("Open a folder that is in a git repository to see its changes here.")
    }

    /// The folder is under no repository: says what one gives, and offers to create it.
    pub(super) fn render_no_repository(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let initialize = LinkButton::new("scm-initialize", "Initialize repository")
            .icon(IconName::GitBranch)
            .disabled(self.busy)
            .on_click(cx.listener(|this, _, _, cx| this.initialize(cx)));
        // Among several folders it takes a line, so that the folders that have repositories
        // keep the room.
        if self.compact {
            return h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .text_size(zoomed(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.muted_foreground)
                        .child("No repository yet"),
                )
                .child(initialize)
                .into_any_element();
        }
        v_flex()
            .w_full()
            .flex_none()
            .child(
                EmptyState::new(IconName::FolderGit, "No repository yet")
                    .hint("Initialize one to track changes, commit your work and sync it.")
                    .action(initialize),
            )
            .children(
                self.render_error(cx)
                    .map(|error| div().px_3().w_full().child(error)),
            )
            .into_any_element()
    }

    /// Nothing to commit: says so in a line, and shows the commit the work stands on in another.
    pub(super) fn render_clean(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        v_flex()
            .flex_none()
            .px_1()
            .pb_1p5()
            .child(
                h_flex()
                    .h(zoomed(FieldSize::Small.height()))
                    .px(zoomed(6.0))
                    .gap_1p5()
                    .items_center()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(
                        Icon::new(IconName::CircleCheck)
                            .with_size(zoomed(13.0))
                            .text_color(theme.success.opacity(0.85)),
                    )
                    .child("Working tree clean"),
            )
            .children(self.head.as_ref().map(|head| last_commit(head, &theme, cx)))
            .into_any_element()
    }
}

/// The last commit as one muted row: its subject and how long ago it was made, with its id in
/// the tip. Opens the commit graph.
fn last_commit(head: &HeadCommit, theme: &Theme, cx: &mut Context<ScmPanel>) -> impl IntoElement {
    let age = ago(now_seconds(), u64::try_from(head.time).unwrap_or(0));
    let muted = theme.muted_foreground;
    Tipped::new(
        "scm-last-commit-tip",
        Tip::new("Show Commit Graph").detail(format!("{} · {age}", head.id)),
        ListRow::new("scm-last-commit")
            .w_full()
            .icon(IconName::GitCommitHorizontal)
            .icon_opacity(0.8)
            .label(div().text_color(muted).child(head.subject.clone()))
            .detail(age)
            .keep_detail()
            .detail_end()
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ScmEvent::ShowCommitGraph))),
    )
}
