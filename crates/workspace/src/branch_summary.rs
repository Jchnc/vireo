//! What the status bar and the Source Control panel show of the current branch: its name, how far
//! it is from its upstream, and the button that synchronizes it.

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{Icon, Sizable as _, h_flex};
use vireo_ui::gpui::{
    AnyElement, Hsla, IntoElement as _, ParentElement as _, Pixels, SharedString, Styled as _,
};
use vireo_ui::loading::Spinner;
use vireo_ui::zoom::zoomed;

/// The checked out branch and where it stands against its upstream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BranchSummary {
    pub name: String,
    /// The remote branch it tracks, such as `origin/main`; `None` before it is published.
    pub upstream: Option<String>,
    /// Commits to push.
    pub ahead: usize,
    /// Commits to pull.
    pub behind: usize,
    /// Whether the branch can be synchronized: it is on a repository that has a remote.
    pub can_sync: bool,
    /// What the running git operation is doing, such as "Pulling…".
    pub busy: Option<&'static str>,
}

impl BranchSummary {
    /// The icon of the sync button: publishing a branch looks different from synchronizing it.
    pub fn icon(&self) -> IconName {
        if self.upstream.is_some() {
            IconName::RefreshCw
        } else {
            IconName::CloudUpload
        }
    }

    /// What the sync button does, for its tooltip.
    pub fn tooltip(&self) -> SharedString {
        if let Some(busy) = self.busy {
            return busy.into();
        }
        let Some(upstream) = &self.upstream else {
            return "Publish Branch".into();
        };
        sync_description(self.ahead, self.behind, upstream).into()
    }
}

/// `1 commit`, `3 commits`.
pub(crate) fn commits(count: usize) -> String {
    if count == 1 {
        "1 commit".to_owned()
    } else {
        format!("{count} commits")
    }
}

/// `Synchronize Changes: pull 2 commits and push 1 commit, with origin/main`.
fn sync_description(ahead: usize, behind: usize, upstream: &str) -> String {
    match (ahead, behind) {
        (0, 0) => format!("Synchronize Changes with {upstream}"),
        (0, behind) => format!(
            "Synchronize Changes: pull {} from {upstream}",
            commits(behind)
        ),
        (ahead, 0) => format!("Synchronize Changes: push {} to {upstream}", commits(ahead)),
        (ahead, behind) => format!(
            "Synchronize Changes: pull {} and push {}, with {upstream}",
            commits(behind),
            commits(ahead)
        ),
    }
}

/// The sync button's icon, turning while an operation runs.
pub(crate) fn sync_icon(summary: &BranchSummary, size: Pixels, color: Hsla) -> AnyElement {
    if summary.busy.is_some() {
        Spinner::new()
            .icon(IconName::RefreshCw)
            .size(size.as_f32())
            .color(color)
            .into_any_element()
    } else {
        Icon::new(summary.icon())
            .with_size(size)
            .text_color(color)
            .into_any_element()
    }
}

/// `↓ 2  ↑ 1`: commits to pull and to push; nothing when both are zero.
pub(crate) fn counts(summary: &BranchSummary, color: Hsla) -> Option<AnyElement> {
    if summary.ahead == 0 && summary.behind == 0 {
        return None;
    }
    let count = |icon: IconName, count: usize| {
        (count > 0).then(|| {
            h_flex()
                .gap_0p5()
                .child(Icon::new(icon).with_size(zoomed(11.0)).text_color(color))
                .child(count.to_string())
        })
    };
    Some(
        h_flex()
            .gap_1()
            .children(count(IconName::ArrowDown, summary.behind))
            .children(count(IconName::ArrowUp, summary.ahead))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(upstream: Option<&str>, ahead: usize, behind: usize) -> BranchSummary {
        BranchSummary {
            name: "main".into(),
            upstream: upstream.map(str::to_owned),
            ahead,
            behind,
            can_sync: true,
            busy: None,
        }
    }

    #[test]
    fn the_tooltip_tells_what_a_sync_would_do() {
        let tip = |s: &BranchSummary| s.tooltip().to_string();
        assert_eq!(
            tip(&summary(Some("origin/main"), 0, 0)),
            "Synchronize Changes with origin/main"
        );
        assert_eq!(
            tip(&summary(Some("origin/main"), 0, 1)),
            "Synchronize Changes: pull 1 commit from origin/main"
        );
        assert_eq!(
            tip(&summary(Some("origin/main"), 3, 0)),
            "Synchronize Changes: push 3 commits to origin/main"
        );
        assert_eq!(
            tip(&summary(Some("origin/main"), 1, 2)),
            "Synchronize Changes: pull 2 commits and push 1 commit, with origin/main"
        );
    }

    #[test]
    fn an_unpublished_branch_offers_to_publish() {
        let unpublished = summary(None, 0, 0);
        assert_eq!(unpublished.tooltip(), "Publish Branch");
        assert_eq!(unpublished.icon(), IconName::CloudUpload);
        assert_eq!(
            summary(Some("origin/main"), 0, 0).icon(),
            IconName::RefreshCw
        );
    }

    #[test]
    fn a_running_operation_names_itself() {
        let mut running = summary(Some("origin/main"), 1, 0);
        running.busy = Some("Pulling…");
        assert_eq!(running.tooltip(), "Pulling…");
    }
}
