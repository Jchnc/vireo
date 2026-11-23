//! Choosing a branch: the picker behind the status bar's branch and "Git: Checkout to…", and
//! creating new branches from it.

use vireo_git::{Branch, BranchKind};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::notification::Notification;
use vireo_ui::gpui::{AppContext as _, Context, Window};

use super::Workspace;
use super::operations::Operation;
use crate::actions::CheckoutBranch;
use crate::quick_input::{QuickInputOptions, QuickItem};
use crate::scm_panel;

/// Entries before the branches: create a branch, create one from another.
const CREATE_ENTRIES: usize = 2;

impl Workspace {
    /// Lists the branches, then offers them in the quick input.
    pub(super) fn checkout_branch(
        &mut self,
        _: &CheckoutBranch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.git_root() else {
            window.push_notification(
                Notification::info("Open a folder in a git repository first."),
                cx,
            );
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let read = cx
                .background_spawn(
                    async move { scm_panel::open(&root).and_then(|repo| repo.branches()) },
                )
                .await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(branches) => this.show_branch_picker(order(branches), window, cx),
                Err(err) => window.push_notification(
                    Notification::error(err.detail()).title("The branches could not be listed"),
                    cx,
                ),
            });
        })
        .detach();
    }

    fn show_branch_picker(
        &mut self,
        branches: Vec<Branch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = vec![
            QuickItem {
                label: "Create new branch…".into(),
                ..QuickItem::default()
            },
            QuickItem {
                label: "Create new branch from…".into(),
                ..QuickItem::default()
            },
        ];
        items.extend(branches.iter().map(branch_item));
        let options = QuickInputOptions {
            placeholder: "Select a branch to switch to, or create one".into(),
            items,
            empty_text: Some("No matching branches".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(
            options,
            window,
            cx,
            move |this, _, item, _, window, cx| match item {
                Some(0) => this.ask_branch_name(None, window, cx),
                Some(1) => this.pick_branch_start(branches, window, cx),
                Some(index) => {
                    if let Some(branch) = index
                        .checked_sub(CREATE_ENTRIES)
                        .and_then(|index| branches.get(index))
                    {
                        this.switch_to(branch, window, cx);
                    }
                }
                None => {}
            },
        );
    }

    /// Asks which branch a new one starts from.
    fn pick_branch_start(
        &mut self,
        branches: Vec<Branch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = QuickInputOptions {
            placeholder: "Select the branch to create the new branch from".into(),
            items: branches.iter().map(branch_item).collect(),
            empty_text: Some("No matching branches".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            if let Some(branch) = item.and_then(|index| branches.get(index)) {
                this.ask_branch_name(Some(branch.name.clone()), window, cx);
            }
        });
    }

    /// Asks for the name of the branch to create, from `start` or the current commit.
    fn ask_branch_name(
        &mut self,
        start: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = QuickInputOptions {
            title: Some(
                match &start {
                    Some(start) => format!("Create a new branch from {start}"),
                    None => "Create a new branch from the current commit".to_owned(),
                }
                .into(),
            ),
            placeholder: "Branch name".into(),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, text, _, _, window, cx| {
            let name = text.trim().to_owned();
            if name.is_empty() {
                return;
            }
            this.run_git(Operation::Checkout, window, cx, move |repo| {
                repo.create_branch(&name, start.as_deref()).map(|()| None)
            });
        });
    }

    /// Checks out `branch`, creating a local one to track it when it is a remote branch.
    fn switch_to(&mut self, branch: &Branch, window: &mut Window, cx: &mut Context<Self>) {
        if branch.current {
            return;
        }
        let (name, kind) = (branch.name.clone(), branch.kind);
        self.run_git(Operation::Checkout, window, cx, move |repo| {
            match kind {
                BranchKind::Local => repo.switch_branch(&name),
                BranchKind::Remote => repo.switch_remote_branch(&name),
            }
            .map(|()| None)
        });
    }
}

/// Local branches first, the current one at the top, then remote branches; git's order (newest
/// commit first) holds within each group.
fn order(mut branches: Vec<Branch>) -> Vec<Branch> {
    branches.sort_by_key(|branch| (branch.kind == BranchKind::Remote, !branch.current));
    branches
}

/// A picker row: the branch, then its last commit's subject and age.
fn branch_item(branch: &Branch) -> QuickItem {
    let mut detail = Vec::new();
    if branch.current {
        detail.push("Current");
    }
    detail.extend([branch.subject.as_str(), branch.date.as_str()]);
    QuickItem {
        label: branch.name.clone().into(),
        detail: detail
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
            .into(),
        ..QuickItem::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str, kind: BranchKind, current: bool) -> Branch {
        Branch {
            name: name.to_owned(),
            kind,
            current,
            upstream: None,
            ahead: 0,
            behind: 0,
            id: "abc1234".into(),
            subject: "Fix the parser".into(),
            date: "2 hours ago".into(),
        }
    }

    #[test]
    fn the_current_branch_leads_the_locals_and_remotes_come_last() {
        let ordered = order(vec![
            branch("origin/main", BranchKind::Remote, false),
            branch("wip", BranchKind::Local, false),
            branch("origin/wip", BranchKind::Remote, false),
            branch("main", BranchKind::Local, true),
            branch("old", BranchKind::Local, false),
        ]);
        let names: Vec<_> = ordered.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["main", "wip", "old", "origin/main", "origin/wip"]);
    }

    #[test]
    fn rows_show_the_last_commit_and_mark_the_current_branch() {
        let current = branch_item(&branch("main", BranchKind::Local, true));
        assert_eq!(current.label, "main");
        assert_eq!(current.detail, "Current · Fix the parser · 2 hours ago");
        let other = branch_item(&branch("origin/x", BranchKind::Remote, false));
        assert_eq!(other.detail, "Fix the parser · 2 hours ago");
    }
}
