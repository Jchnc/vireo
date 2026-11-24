//! Running git operations that change the repository in the background, one at a time, and
//! reporting how they ended.
//!
//! The window stays usable meanwhile, and nothing here blocks the interface thread.

use vireo_git::{GitError, Repository};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::notification::Notification;
use vireo_ui::gpui::{AppContext as _, Context, Window};

use super::Workspace;
use crate::scm_panel;

/// What a git operation reports when it worked: a message to show, if any.
pub(super) type Outcome = Result<Option<String>, GitError>;

/// A git operation that runs without blocking the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operation {
    Checkout,
    Fetch,
    Pull,
    Push,
    Publish,
    Sync,
    Stash,
    StashApply,
    StashPop,
    StashDrop,
    StashBranch,
    CheckoutCommit,
    CreateBranch,
    Tag,
    CherryPick,
    Revert,
    Reset,
}

impl Operation {
    /// What is going on while it runs.
    pub(crate) fn progress(self) -> &'static str {
        match self {
            Self::Checkout => "Switching branch…",
            Self::Fetch => "Fetching…",
            Self::Pull => "Pulling…",
            Self::Push => "Pushing…",
            Self::Publish => "Publishing branch…",
            Self::Sync => "Synchronizing…",
            Self::Stash => "Stashing changes…",
            Self::StashApply => "Applying the stash…",
            Self::StashPop => "Popping the stash…",
            Self::StashDrop => "Dropping the stash…",
            Self::StashBranch => "Creating a branch from the stash…",
            Self::CheckoutCommit => "Checking out the commit…",
            Self::CreateBranch => "Creating the branch…",
            Self::Tag => "Creating the tag…",
            Self::CherryPick => "Cherry-picking…",
            Self::Revert => "Reverting…",
            Self::Reset => "Resetting…",
        }
    }

    /// Whether it talks to the remote, which the sync buttons show.
    pub(crate) fn is_remote(self) -> bool {
        matches!(
            self,
            Self::Fetch | Self::Pull | Self::Push | Self::Publish | Self::Sync
        )
    }

    /// The title of the notification when it fails.
    fn failure(self) -> &'static str {
        match self {
            Self::Checkout => "Cannot switch branch",
            Self::Fetch => "Fetch failed",
            Self::Pull => "Pull failed",
            Self::Push => "Push failed",
            Self::Publish => "Cannot publish branch",
            Self::Sync => "Sync failed",
            Self::Stash => "Cannot stash changes",
            Self::StashApply => "Cannot apply the stash",
            Self::StashPop => "Cannot pop the stash",
            Self::StashDrop => "Cannot drop the stash",
            Self::StashBranch => "Cannot create a branch from the stash",
            Self::CheckoutCommit => "Cannot check out the commit",
            Self::CreateBranch => "Cannot create the branch",
            Self::Tag => "Cannot create the tag",
            Self::CherryPick => "Cannot cherry-pick the commit",
            Self::Revert => "Cannot revert the commit",
            Self::Reset => "Cannot reset the branch",
        }
    }
}

impl Workspace {
    /// Runs `work` on a background thread with the folder's repository. Operations run one at a
    /// time, since they lock the repository and a second one would only fail.
    pub(super) fn run_git(
        &mut self,
        operation: Operation,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Repository) -> Outcome + Send + 'static,
    ) {
        let Some(root) = self.git_root() else {
            window.push_notification(
                Notification::info("Open a folder in a git repository first."),
                cx,
            );
            return;
        };
        if let Some(running) = self.git.running {
            window.push_notification(
                Notification::info(format!("{} Try again when it is done.", running.progress())),
                cx,
            );
            return;
        }
        self.git.running = Some(operation);
        self.update_branch_summary(cx);
        self.git.operation_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(
                    async move { scm_panel::open(&root).and_then(|repo| work(&repo)) },
                )
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.git.running = None;
                match result {
                    Ok(Some(message)) => {
                        window.push_notification(Notification::success(message), cx);
                    }
                    Ok(None) => {}
                    Err(err) => report_failure(operation, &err, window, cx),
                }
                // The branch and the changes may both have moved.
                this.refresh_git(cx);
            });
        }));
    }
}

/// Tells the user why an operation failed, in git's words.
fn report_failure(
    operation: Operation,
    err: &GitError,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let note = match err {
        GitError::AuthenticationFailed(detail) => Notification::error(format!(
            "Git could not sign in to the remote. Check your credential helper or SSH key, \
             then try again.\n{detail}"
        ))
        .title("Authentication failed"),
        GitError::MergeConflict(message) => {
            Notification::warning(message.clone()).title("Merge conflicts")
        }
        GitError::NothingToStash => Notification::info(err.detail()).title("Nothing to stash"),
        other => Notification::error(other.detail()).title(operation.failure()),
    };
    window.push_notification(note, cx);
}
