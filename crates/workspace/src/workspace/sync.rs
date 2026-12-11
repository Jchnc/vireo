//! Fetching, pulling and pushing: the commands behind the status bar's sync button, the Source
//! Control panel and the palette.

use std::path::{Path, PathBuf};
use std::time::Duration;

use vireo_ui::confirm::{Kind, Prompt, confirm};
use vireo_ui::gpui::{AppContext as _, Context, Div, InteractiveElement as _, Window};

use super::Workspace;
use super::operations::Operation;
use crate::actions::{GitFetch, GitPublish, GitPull, GitPush, GitSync};
use crate::scm_panel;

/// How long after startup the remote is first fetched in the background.
const AUTOFETCH_FIRST: Duration = Duration::from_secs(15);
/// How often the remote is fetched in the background after that.
const AUTOFETCH_EVERY: Duration = Duration::from_secs(180);

impl Workspace {
    /// Registers the git commands on the workspace's root element.
    pub(super) fn git_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::checkout_branch))
            .on_action(cx.listener(Self::git_fetch))
            .on_action(cx.listener(Self::git_pull))
            .on_action(cx.listener(Self::git_push))
            .on_action(cx.listener(Self::git_publish))
            .on_action(cx.listener(Self::git_sync))
            .on_action(cx.listener(Self::view_file_history))
            .on_action(cx.listener(Self::show_commit_graph))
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
        let status = self
            .git_state(cx)
            .map(|state| state.sync.clone())
            .unwrap_or_default();
        if let (true, None, Some(branch)) = (status.has_remote, &status.upstream, &status.branch) {
            self.confirm_publish(&branch.clone(), window, cx);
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

    /// Asks before creating the branch on the remote, as pushing it would, unless the user
    /// asked not to be.
    fn confirm_publish(&mut self, branch: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.window_settings.git.confirm_publish {
            self.publish(window, cx);
            return;
        }
        let answer = confirm(
            window,
            cx,
            Prompt::new(format!("The branch '{branch}' has no upstream branch."))
                .kind(Kind::Info)
                .message("Publish it to the remote repository?")
                .primary("Publish Branch")
                .dont_ask_again("Don't ask again"),
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            if answer.accepted() {
                let _ = this.update_in(cx, |this, window, cx| {
                    if answer.dont_ask_again {
                        this.stop_asking(
                            "git.confirm_publish",
                            |settings| settings.git.confirm_publish = false,
                            window,
                            cx,
                        );
                    }
                    this.publish(window, cx);
                });
            }
        })
        .detach();
    }

    /// Starts fetching the remote now and then in the background, while `git.autofetch` allows
    /// it. Call once.
    pub(super) fn start_autofetch(&mut self, cx: &mut Context<Self>) {
        self.git.autofetch_timer = Some(cx.spawn(async move |this, cx| {
            let mut wait = AUTOFETCH_FIRST;
            loop {
                cx.background_executor().timer(wait).await;
                wait = AUTOFETCH_EVERY;
                if this.update(cx, Self::autofetch).is_err() {
                    break;
                }
            }
        }));
    }

    /// One background fetch of every trusted repository that has a remote. Quiet: a remote that
    /// cannot be reached right now is not news.
    fn autofetch(&mut self, cx: &mut Context<Self>) {
        let idle = self.git.running.is_none() && self.git.autofetch.is_none();
        if !idle || !self.window_settings.git.autofetch {
            return;
        }
        let roots = autofetch_roots(
            self.projects
                .iter()
                .map(|project| (project.root.as_path(), project.git.sync.has_remote)),
            |root| crate::trust::standing(cx, root).is_trusted(),
        );
        if roots.is_empty() {
            return;
        }
        self.git.autofetch = Some(cx.spawn(async move |this, cx| {
            let fetched = cx
                .background_spawn(async move {
                    roots
                        .into_iter()
                        .map(|root| scm_panel::open(&root).and_then(|repo| repo.fetch()))
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.git.autofetch = None;
                for result in fetched {
                    if let Err(err) = result {
                        tracing::debug!("background fetch failed: {err}");
                    }
                }
                this.refresh_git(cx);
            });
        }));
    }
}

/// The folders a background fetch may visit: those with a remote that the user has trusted. A
/// folder that is not trusted is never contacted unprompted, because fetching runs programs and
/// reaches addresses its repository names.
fn autofetch_roots<'a>(
    projects: impl Iterator<Item = (&'a Path, bool)>,
    trusted: impl Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    projects
        .filter(|&(root, has_remote)| has_remote && trusted(root))
        .map(|(root, _)| root.to_path_buf())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_trusted_folders_with_a_remote_are_fetched_unprompted() {
        let projects = [
            (Path::new("trusted"), true),
            (Path::new("local-only"), false),
            (Path::new("untrusted"), true),
        ];
        let roots = autofetch_roots(projects.into_iter(), |root| root != Path::new("untrusted"));
        assert_eq!(roots, vec![PathBuf::from("trusted")]);
    }
}
