//! Fetching, pulling and pushing: the commands behind the status bar's sync button, the Source
//! Control panel and the palette.

use vireo_ui::gpui::{Context, Div, InteractiveElement as _, PromptLevel, Window};

use super::Workspace;
use super::operations::Operation;
use crate::actions::{GitFetch, GitPublish, GitPull, GitPush, GitSync};

impl Workspace {
    /// Registers the git commands on the workspace's root element.
    pub(super) fn git_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::checkout_branch))
            .on_action(cx.listener(Self::git_fetch))
            .on_action(cx.listener(Self::git_pull))
            .on_action(cx.listener(Self::git_push))
            .on_action(cx.listener(Self::git_publish))
            .on_action(cx.listener(Self::git_sync))
    }

    pub(super) fn git_fetch(&mut self, _: &GitFetch, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git(Operation::Fetch, window, cx, |repo| {
            repo.fetch().map(|()| None)
        });
    }

    pub(super) fn git_pull(&mut self, _: &GitPull, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git(Operation::Pull, window, cx, |repo| {
            repo.pull().map(|()| None)
        });
    }

    pub(super) fn git_push(&mut self, _: &GitPush, window: &mut Window, cx: &mut Context<Self>) {
        self.push(Operation::Push, window, cx);
    }

    pub(super) fn git_sync(&mut self, _: &GitSync, window: &mut Window, cx: &mut Context<Self>) {
        self.push(Operation::Sync, window, cx);
    }

    pub(super) fn git_publish(
        &mut self,
        _: &GitPublish,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.publish(window, cx);
    }

    /// Pushes, or pulls and then pushes for [`Operation::Sync`]. A branch that was never
    /// published is published instead, once the user agrees.
    pub(crate) fn push(
        &mut self,
        operation: Operation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let status = &self.git.sync;
        if let (true, None, Some(branch)) = (status.has_remote, &status.upstream, &status.branch) {
            Self::confirm_publish(&branch.clone(), window, cx);
            return;
        }
        self.run_git(operation, window, cx, move |repo| match operation {
            Operation::Sync => repo.sync().map(|()| None),
            _ => repo.push().map(|()| None),
        });
    }

    /// Creates the current branch on the remote and makes it the upstream.
    fn publish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git(Operation::Publish, window, cx, |repo| {
            let branch = repo.branch().unwrap_or_default();
            let remote = repo.publish()?;
            Ok(Some(format!("Published {branch} to {remote}.")))
        });
    }

    /// Asks before creating the branch on the remote, as pushing it would.
    fn confirm_publish(branch: &str, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Info,
            &format!("The branch '{branch}' has no upstream branch."),
            Some("Publish it to the remote repository?"),
            &["Publish Branch", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if matches!(answer.await, Ok(0)) {
                let _ = this.update_in(cx, Self::publish);
            }
        })
        .detach();
    }
}
