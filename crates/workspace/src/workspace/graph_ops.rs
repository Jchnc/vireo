//! What the Commits tab asks to be done to a commit: checking it out, branching or tagging it,
//! picking or reverting its change, and moving the branch to it.
//!
//! Each runs in the background through [`Workspace::run_git`], which reports how it ended in a
//! notification. Those that cannot be taken back, or that leave `HEAD` on no branch, ask first.

use std::path::PathBuf;

use vireo_git::{GitError, GraphCommit, PickOutcome, Repository, ResetMode};
use vireo_ui::confirm::{Kind, Prompt, confirm};
use vireo_ui::gpui::{Context, Window};

use super::Workspace;
use super::operations::{Operation, Outcome};
use super::stash::conflict_lines;
use crate::commit_graph::CommitOperation;
use crate::quick_input::QuickInputOptions;
use crate::settings::settings;

impl Workspace {
    /// Carries out what the Commits tab asked.
    pub(super) fn run_commit_operation(
        &mut self,
        operation: CommitOperation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match operation {
            CommitOperation::Checkout(commit) => self.confirm_checkout(commit, window, cx),
            CommitOperation::CreateBranch(commit) => self.ask_branch_at(commit, window, cx),
            CommitOperation::CreateTag(commit) => self.ask_tag_name(commit, window, cx),
            CommitOperation::CherryPick(commit) => self.cherry_pick(commit, window, cx),
            CommitOperation::Revert(commit) => self.revert(commit, window, cx),
            CommitOperation::Reset(commit, mode) => Self::confirm_reset(commit, mode, window, cx),
        }
    }

    /// Asks before leaving the branch, unless the user asked not to be: `HEAD` is on no branch
    /// afterwards.
    fn confirm_checkout(
        &mut self,
        commit: GraphCommit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !settings(cx).git.confirm_checkout {
            self.checkout_commit(commit, window, cx);
            return;
        }
        let answer = confirm(
            window,
            cx,
            Prompt::new(format!("Check out {}?", commit.short_id))
                .kind(Kind::Info)
                .message(
                    "HEAD is detached there: commits made on it belong to no branch until you \
                     create one.",
                )
                .primary("Checkout")
                .dont_ask_again("Don't ask again"),
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            if answer.accepted() {
                let _ = this.update_in(cx, |this, window, cx| {
                    if answer.dont_ask_again {
                        Self::stop_asking(
                            "git.confirm_checkout",
                            |settings| settings.git.confirm_checkout = false,
                            window,
                            cx,
                        );
                    }
                    this.checkout_commit(commit, window, cx);
                });
            }
        })
        .detach();
    }

    fn checkout_commit(
        &mut self,
        commit: GraphCommit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_git(Operation::CheckoutCommit, window, cx, move |repo| {
            repo.checkout_commit(&commit.id)?;
            Ok(Some(format!("Checked out {}.", commit.short_id)))
        });
    }

    fn ask_branch_at(&mut self, commit: GraphCommit, window: &mut Window, cx: &mut Context<Self>) {
        let options = QuickInputOptions {
            title: Some(format!("Create a branch at {}", commit.short_id).into()),
            placeholder: "Branch name; press Enter to create and switch to it".into(),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, text, _, _, window, cx| {
            let name = text.trim().to_owned();
            if name.is_empty() {
                return;
            }
            this.run_git(Operation::CreateBranch, window, cx, move |repo| {
                repo.create_branch(&name, Some(&commit.id))?;
                Ok(Some(format!(
                    "Created {name} at {} and switched to it.",
                    commit.short_id
                )))
            });
        });
    }

    fn ask_tag_name(&mut self, commit: GraphCommit, window: &mut Window, cx: &mut Context<Self>) {
        let options = QuickInputOptions {
            title: Some(format!("Tag {}", commit.short_id).into()),
            placeholder: "Tag name; press Enter to create it".into(),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, text, _, _, window, cx| {
            let name = text.trim().to_owned();
            if name.is_empty() {
                return;
            }
            this.run_git(Operation::Tag, window, cx, move |repo| {
                repo.create_tag(&name, &commit.id)?;
                Ok(Some(format!("Tagged {} as {name}.", commit.short_id)))
            });
        });
    }

    fn cherry_pick(&mut self, commit: GraphCommit, window: &mut Window, cx: &mut Context<Self>) {
        let branch = self.git.branch.clone();
        self.run_git(Operation::CherryPick, window, cx, move |repo| {
            let outcome = repo.cherry_pick(&commit.id)?;
            finished(outcome, repo, &commit, Pick::CherryPick, branch.as_deref())
        });
    }

    fn revert(&mut self, commit: GraphCommit, window: &mut Window, cx: &mut Context<Self>) {
        let branch = self.git.branch.clone();
        self.run_git(Operation::Revert, window, cx, move |repo| {
            let outcome = repo.revert_commit(&commit.id)?;
            finished(outcome, repo, &commit, Pick::Revert, branch.as_deref())
        });
    }

    /// Resets at once for a soft or mixed reset, which lose nothing, and asks before a hard one,
    /// which throws away every change not committed.
    fn confirm_reset(
        commit: GraphCommit,
        mode: ResetMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if mode != ResetMode::Hard {
            cx.spawn_in(window, async move |this, cx| {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.reset_to(commit, mode, window, cx);
                });
            })
            .detach();
            return;
        }
        let answer = confirm(
            window,
            cx,
            Prompt::new(format!("Reset hard to {}?", commit.short_id))
                .message(
                    "The files and the index are put back as they were at that commit. Changes \
                     not committed are lost, and so are the commits after it that no other branch \
                     holds. You can't undo this action.",
                )
                .destructive()
                .primary("Reset Hard"),
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.accepted() {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.reset_to(commit, mode, window, cx);
                });
            }
        })
        .detach();
    }

    fn reset_to(
        &mut self,
        commit: GraphCommit,
        mode: ResetMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (what, branch) = (reset_name(mode), self.git.branch.clone());
        self.run_git(Operation::Reset, window, cx, move |repo| {
            repo.reset_to(&commit.id, mode)?;
            Ok(Some(format!(
                "Reset {} to {} ({what}).",
                branch.as_deref().unwrap_or("HEAD"),
                commit.short_id
            )))
        });
    }
}

/// The two ways a commit's change is made again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    CherryPick,
    Revert,
}

impl Pick {
    /// What it is called as an action.
    const fn name(self) -> &'static str {
        match self {
            Self::CherryPick => "Cherry-pick",
            Self::Revert => "Revert",
        }
    }

    /// What it is called once done.
    const fn done(self) -> &'static str {
        match self {
            Self::CherryPick => "Cherry-picked",
            Self::Revert => "Reverted",
        }
    }
}

/// What a pick or a revert says when it is done: a message, or for conflicts a warning that
/// names the files, since the change waits for them to be resolved.
fn finished(
    outcome: PickOutcome,
    repo: &Repository,
    commit: &GraphCommit,
    pick: Pick,
    branch: Option<&str>,
) -> Outcome {
    match outcome {
        PickOutcome::Done => Ok(Some(format!(
            "{} {} on {}.",
            pick.done(),
            commit.short_id,
            branch.unwrap_or("HEAD")
        ))),
        PickOutcome::Conflicts(files) => Err(GitError::MergeConflict(conflict_message(
            &files,
            repo.workdir(),
            commit,
            pick,
        ))),
    }
}

/// Says which files the change of a commit conflicts in, and where to go from there.
fn conflict_message(
    files: &[PathBuf],
    root: &std::path::Path,
    commit: &GraphCommit,
    pick: Pick,
) -> String {
    let mut lines = vec![format!(
        "{} {} meets your changes in:",
        pick.name(),
        commit.short_id
    )];
    lines.extend(conflict_lines(files, root));
    lines.push(format!(
        "Resolve the conflicts under Merge Changes in Source Control, then commit to finish \
         the {}.",
        pick.name().to_lowercase()
    ));
    lines.join("\n")
}

/// How a reset is called in the message that says it was done.
const fn reset_name(mode: ResetMode) -> &'static str {
    match mode {
        ResetMode::Soft => "soft",
        ResetMode::Mixed => "mixed",
        ResetMode::Hard => "hard",
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn commit() -> GraphCommit {
        GraphCommit {
            id: "abc123def456".into(),
            short_id: "abc123d".into(),
            parents: Vec::new(),
            author: "Ada".into(),
            time: 0,
            subject: "Tidy".into(),
            refs: Vec::new(),
        }
    }

    #[test]
    fn conflicts_name_the_files_and_say_what_to_do() {
        let files: Vec<PathBuf> = ["a.txt", "dir/b.txt"]
            .iter()
            .map(|name| Path::new("/repo").join(name))
            .collect();
        let text = conflict_message(&files, Path::new("/repo"), &commit(), Pick::CherryPick);
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines[0], "Cherry-pick abc123d meets your changes in:");
        assert!(lines[1].ends_with("a.txt"));
        assert!(lines[2].ends_with("b.txt"));
        assert!(lines[3].starts_with("Resolve the conflicts under Merge Changes"));
        assert!(lines[3].ends_with("finish the cherry-pick."));
        assert_eq!(Pick::Revert.done(), "Reverted");
    }

    #[test]
    fn the_kinds_of_reset_are_named() {
        assert_eq!(reset_name(ResetMode::Soft), "soft");
        assert_eq!(reset_name(ResetMode::Mixed), "mixed");
        assert_eq!(reset_name(ResetMode::Hard), "hard");
    }
}
