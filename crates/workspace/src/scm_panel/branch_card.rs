//! The card at the top of the panel: the branch, where it stands against its upstream, and the
//! buttons that switch it, pull, push and synchronize.

use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use vireo_ui::list::StatusItem;
use vireo_ui::tip::{Tip, Tipped};

use super::{ScmEvent, ScmPanel, icon_tile};
use crate::actions::{CheckoutBranch, GitPublish, GitPull, GitPush, GitSync};
use crate::branch_summary::{BranchSummary, commits};
use vireo_ui::zoom::zoomed;

impl ScmPanel {
    /// The branch card; nothing before the branch is known.
    pub(super) fn render_branch_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let branch = self.branch.clone()?;
        let theme = cx.theme().clone();
        let (muted, accent) = (theme.muted_foreground, theme.primary);
        let name = StatusItem::new("scm-branch")
            .chip()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(branch.name.clone()),
            )
            .child(
                Icon::new(IconName::ChevronsUpDown)
                    .with_size(px(12.0))
                    .flex_none()
                    .text_color(muted),
            )
            .tooltip("Switch Branch…")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(CheckoutBranch), cx));
        let title = h_flex()
            .gap_1p5()
            .items_center()
            .child(icon_tile(IconName::GitBranch, accent))
            .child(name)
            .child(
                IconButton::new("scm-commit-graph", IconName::GitGraph)
                    .row()
                    .tooltip("Show Commit Graph")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ScmEvent::ShowCommitGraph))),
            );
        Some(
            v_flex()
                .mx_2()
                .mt_2()
                .p_1p5()
                .gap_1()
                .rounded(theme.radius + px(2.0))
                .border_1()
                .border_color(theme.border)
                .bg(theme.secondary.opacity(0.5))
                .child(title)
                .child(sync_row(&branch, &theme))
                .into_any_element(),
        )
    }
}

/// How the branch stands against its upstream, and the button that brings them level.
fn sync_row(branch: &BranchSummary, theme: &vireo_ui::gpui::component::Theme) -> impl IntoElement {
    let muted = theme.muted_foreground;
    let publish = branch.upstream.is_none();
    let standing: AnyElement = match &branch.upstream {
        Some(upstream) => h_flex()
            .min_w_0()
            .gap_1p5()
            .items_center()
            .child(div().min_w_0().truncate().child(upstream.clone()))
            .when(branch.ahead == 0 && branch.behind == 0, |el| {
                el.child(
                    Icon::new(IconName::Check)
                        .with_size(px(12.0))
                        .flex_none()
                        .text_color(theme.success),
                )
            })
            .children((branch.behind > 0).then(|| {
                sync_pill(
                    "scm-pull",
                    IconName::ArrowDown,
                    branch.behind,
                    theme.warning,
                    format!("Pull {} from {upstream}", commits(branch.behind)),
                    || Box::new(GitPull),
                )
            }))
            .children((branch.ahead > 0).then(|| {
                sync_pill(
                    "scm-push",
                    IconName::ArrowUp,
                    branch.ahead,
                    theme.info,
                    format!("Push {} to {upstream}", commits(branch.ahead)),
                    || Box::new(GitPush),
                )
            }))
            .into_any_element(),
        None if branch.can_sync => div().child("Not published yet").into_any_element(),
        None => div().child("Local branch, no remote").into_any_element(),
    };
    let button = branch.can_sync.then(|| {
        let (label, icon) = match (branch.busy, publish) {
            (Some(busy), _) => (busy, branch.icon()),
            (None, true) => ("Publish", IconName::CloudUpload),
            (None, false) => ("Sync", IconName::RefreshCw),
        };
        Button::new("scm-sync", label)
            .kind(ButtonKind::Secondary)
            .size(FieldSize::Small)
            .icon(icon)
            .busy(branch.busy.is_some())
            .tooltip(Tip::new(branch.tooltip()))
            .on_click(move |_, window, cx| {
                let action: Box<dyn Action> = if publish {
                    Box::new(GitPublish)
                } else {
                    Box::new(GitSync)
                };
                window.dispatch_action(action, cx);
            })
    });
    h_flex()
        .min_h(zoomed(FieldSize::Small.height()))
        .px_1()
        .gap_2()
        .items_center()
        .justify_between()
        .text_size(zoomed(11.5))
        .text_color(muted)
        .child(div().min_w_0().flex_1().child(standing))
        .children(button)
}

/// A count of commits to pull or push, which does it when clicked.
fn sync_pill(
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
            .h(zoomed(18.0))
            .px_1p5()
            .gap_0p5()
            .items_center()
            .rounded(px(9.0))
            .bg(color.opacity(0.14))
            .text_size(zoomed(11.0))
            .text_color(color)
            .cursor_pointer()
            .hover(move |style| style.bg(color.opacity(0.26)))
            .child(Icon::new(icon).with_size(px(11.0)))
            .child(count.to_string())
            .on_click(move |_, window, cx| window.dispatch_action(action(), cx)),
    )
}
