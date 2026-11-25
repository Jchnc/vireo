//! The line at the top of the panel: the branch, the commits it is ahead of and behind its
//! upstream, and the buttons that show the commit graph and synchronize.

use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use vireo_ui::gpui::{
    Action, AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
};
use vireo_ui::list::StatusItem;
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;

use super::{ScmEvent, ScmPanel};
use crate::actions::{CheckoutBranch, GitPublish, GitPull, GitPush, GitSync};
use crate::branch_summary::{BranchSummary, commits, sync_icon};

impl ScmPanel {
    /// The branch line; nothing before the branch is known.
    pub(super) fn render_branch_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let branch = self.branch.clone()?;
        let theme = cx.theme().clone();
        let (muted, foreground) = (theme.muted_foreground, theme.foreground);
        // Where the branch stands is in the tip: the line itself only has room for the name.
        let chip = StatusItem::new("scm-branch")
            .chip()
            .focusable(true)
            .icon(IconName::GitBranch)
            .flex_shrink_1()
            .min_w_0()
            .px_1p5()
            .bg(theme.list_hover)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(foreground)
                    .child(branch.name.clone()),
            )
            .child(
                Icon::new(IconName::ChevronDown)
                    .with_size(zoomed(11.0))
                    .flex_none()
                    .text_color(muted),
            )
            .tooltip(Tip::new("Switch Branch…").detail(upstream_note(&branch)))
            .on_click(|_, window, cx| window.dispatch_action(Box::new(CheckoutBranch), cx));
        Some(
            h_flex()
                .flex_none()
                .px_2()
                .pt_1p5()
                .pb_0p5()
                .gap_1()
                .items_center()
                .child(chip)
                .children(sync_counts(&branch, &theme))
                .child(div().flex_1())
                .child(
                    IconButton::new("scm-commit-graph", IconName::GitGraph)
                        .size(FieldSize::Small)
                        .focusable(true)
                        .tooltip("Show Commit Graph")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ScmEvent::ShowCommitGraph))),
                )
                .children(sync_button(&branch, muted))
                .into_any_element(),
        )
    }
}

/// How the branch stands against its upstream, in words, for the tip of the branch.
fn upstream_note(branch: &BranchSummary) -> String {
    match (&branch.upstream, branch.can_sync) {
        (Some(upstream), _) => match (branch.ahead, branch.behind) {
            (0, 0) => format!("Up to date with {upstream}"),
            (ahead, 0) => format!("{} ahead of {upstream}", commits(ahead)),
            (0, behind) => format!("{} behind {upstream}", commits(behind)),
            (ahead, behind) => format!("{ahead} ahead, {behind} behind {upstream}"),
        },
        (None, true) => "Not published yet".to_owned(),
        (None, false) => "Local branch, no remote".to_owned(),
    }
}

/// The commits to pull and to push, which do it when clicked; nothing while the branch is level.
fn sync_counts(
    branch: &BranchSummary,
    theme: &vireo_ui::gpui::component::Theme,
) -> Option<AnyElement> {
    let upstream = branch.upstream.as_ref()?;
    let pull = (branch.behind > 0).then(|| {
        sync_count(
            "scm-pull",
            IconName::ArrowDown,
            branch.behind,
            theme.warning,
            format!("Pull {} from {upstream}", commits(branch.behind)),
            || Box::new(GitPull),
        )
    });
    let push = (branch.ahead > 0).then(|| {
        sync_count(
            "scm-push",
            IconName::ArrowUp,
            branch.ahead,
            theme.info,
            format!("Push {} to {upstream}", commits(branch.ahead)),
            || Box::new(GitPush),
        )
    });
    (pull.is_some() || push.is_some()).then(|| {
        h_flex()
            .flex_none()
            .items_center()
            .children(pull)
            .children(push)
            .into_any_element()
    })
}

/// A count of commits to pull or push, tiny and in the color of its direction.
fn sync_count(
    id: &'static str,
    icon: IconName,
    count: usize,
    color: Hsla,
    tip: String,
    action: fn() -> Box<dyn Action>,
) -> impl IntoElement {
    Tipped::new(
        id,
        Tip::new(tip),
        h_flex()
            .id(id)
            .flex_none()
            .h(zoomed(20.0))
            .px_1()
            .gap_0p5()
            .items_center()
            .rounded(zoomed(4.0))
            .text_size(zoomed(11.0))
            .text_color(color)
            .cursor_pointer()
            .hover(move |style| style.bg(color.opacity(0.14)))
            .child(Icon::new(icon).with_size(zoomed(11.0)))
            .child(count.to_string())
            .on_click(move |_, window, cx| window.dispatch_action(action(), cx)),
    )
}

/// The one button that brings the branch level with its upstream or publishes it, which turns
/// while it works. None where the repository has no remote.
fn sync_button(branch: &BranchSummary, color: Hsla) -> Option<AnyElement> {
    if !branch.can_sync {
        return None;
    }
    let publish = branch.upstream.is_none();
    let busy = branch.busy.is_some();
    Some(
        StatusItem::new("scm-sync")
            .chip()
            .focusable(true)
            .px_0()
            .w(zoomed(FieldSize::Small.height()))
            .justify_center()
            .child(sync_icon(branch, zoomed(14.0), color))
            .tooltip(Tip::new(branch.tooltip()))
            .on_click(move |_, window, cx| {
                if busy {
                    return;
                }
                let action: Box<dyn Action> = if publish {
                    Box::new(GitPublish)
                } else {
                    Box::new(GitSync)
                };
                window.dispatch_action(action, cx);
            })
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(
        upstream: Option<&str>,
        can_sync: bool,
        ahead: usize,
        behind: usize,
    ) -> BranchSummary {
        BranchSummary {
            name: "main".into(),
            upstream: upstream.map(str::to_owned),
            ahead,
            behind,
            can_sync,
            busy: None,
        }
    }

    #[test]
    fn the_tip_tells_how_the_branch_stands_against_its_upstream() {
        let note = |b: BranchSummary| upstream_note(&b);
        assert_eq!(
            note(branch(Some("origin/main"), true, 0, 0)),
            "Up to date with origin/main"
        );
        assert_eq!(
            note(branch(Some("origin/main"), true, 1, 0)),
            "1 commit ahead of origin/main"
        );
        assert_eq!(
            note(branch(Some("origin/main"), true, 0, 3)),
            "3 commits behind origin/main"
        );
        assert_eq!(
            note(branch(Some("origin/main"), true, 2, 1)),
            "2 ahead, 1 behind origin/main"
        );
    }

    #[test]
    fn the_tip_tells_why_a_branch_has_no_upstream() {
        assert_eq!(
            upstream_note(&branch(None, true, 0, 0)),
            "Not published yet"
        );
        assert_eq!(
            upstream_note(&branch(None, false, 0, 0)),
            "Local branch, no remote"
        );
    }
}
