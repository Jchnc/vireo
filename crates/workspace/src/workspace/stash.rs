//! Stashing: the commands behind the Stashes section of the Source Control panel and the palette.
//!
//! Every git call runs in the background through [`Workspace::run_git`], which reports how it
//! ended in a notification. Conflicts left by applying a stash are reported as such, with the
//! files they are in.

use std::path::{Path, PathBuf};

use vireo_git::{Change, FileChange, FileCommit, GitError, Stash, StashKind, StashOutcome};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::notification::Notification;
use vireo_ui::gpui::{AppContext as _, Context, Div, InteractiveElement as _, PromptLevel, Window};

use super::Workspace;
use super::operations::{Operation, Outcome};
use crate::actions::{
    GitStash, GitStashApply, GitStashBranch, GitStashDrop, GitStashIncludeUntracked,
    GitStashKeepIndex, GitStashPop, GitStashShowChanges, GitStashStaged,
};
use crate::quick_input::{QuickColumn, QuickInputOptions, QuickItem};
use crate::scm_panel::{self, StashRequest, status_letter};

/// The most files a conflict notification lists by name.
const LISTED_FILES: usize = 5;

/// Width of the cell that tells what a stash did to a file.
const STATUS_WIDTH: f32 = 16.0;

impl Workspace {
    /// Registers the stash commands on the workspace's root element.
    pub(super) fn stash_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(|this, _: &GitStash, window, cx| {
            this.ask_stash_message(StashKind::Tracked, window, cx);
        }))
        .on_action(
            cx.listener(|this, _: &GitStashIncludeUntracked, window, cx| {
                this.ask_stash_message(StashKind::IncludeUntracked, window, cx);
            }),
        )
        .on_action(cx.listener(|this, _: &GitStashKeepIndex, window, cx| {
            this.ask_stash_message(StashKind::KeepIndex, window, cx);
        }))
        .on_action(cx.listener(|this, _: &GitStashStaged, window, cx| {
            this.ask_stash_message(StashKind::StagedOnly, window, cx);
        }))
        .on_action(cx.listener(|this, _: &GitStashApply, window, cx| {
            this.pick_stash("Apply a stash", window, cx, |this, stash, window, cx| {
                this.apply_stash(stash, window, cx);
            });
        }))
        .on_action(cx.listener(|this, _: &GitStashPop, window, cx| {
            this.pick_stash("Pop a stash", window, cx, |this, stash, window, cx| {
                this.pop_stash(stash, window, cx);
            });
        }))
        .on_action(cx.listener(|this, _: &GitStashDrop, window, cx| {
            this.pick_stash("Drop a stash", window, cx, |_, stash, window, cx| {
                Self::confirm_drop_stash(stash, window, cx);
            });
        }))
        .on_action(cx.listener(|this, _: &GitStashBranch, window, cx| {
            this.pick_stash(
                "Create a branch from a stash",
                window,
                cx,
                Self::ask_stash_branch_name,
            );
        }))
        .on_action(cx.listener(|this, _: &GitStashShowChanges, window, cx| {
            this.pick_stash(
                "Show the changes of a stash",
                window,
                cx,
                Self::pick_stash_file,
            );
        }))
    }

    /// Carries out what the Source Control panel asked of the stashes.
    pub(super) fn handle_stash_request(
        &mut self,
        request: &StashRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            StashRequest::Push { message, kind } => {
                self.stash_changes(message.clone(), *kind, window, cx);
            }
            StashRequest::Apply(stash) => self.apply_stash(stash.clone(), window, cx),
            StashRequest::Pop(stash) => self.pop_stash(stash.clone(), window, cx),
            StashRequest::Drop(stash) => Self::confirm_drop_stash(stash.clone(), window, cx),
            StashRequest::Branch(stash) => self.ask_stash_branch_name(stash.clone(), window, cx),
            StashRequest::OpenFile { stash, change } => {
                self.open_stash_file(stash, change, window, cx);
            }
        }
    }

    /// Asks for the message of a new stash, then stashes.
    fn ask_stash_message(&mut self, kind: StashKind, window: &mut Window, cx: &mut Context<Self>) {
        let options = QuickInputOptions {
            title: Some(stash_title(kind).into()),
            placeholder: "Message (optional); press Enter to stash".into(),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, text, _, _, window, cx| {
            let message = (!text.trim().is_empty()).then(|| text.trim().to_owned());
            this.stash_changes(message, kind, window, cx);
        });
    }

    fn stash_changes(
        &mut self,
        message: Option<String>,
        kind: StashKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_git(Operation::Stash, window, cx, move |repo| {
            repo.stash_push(message.as_deref(), kind)?;
            Ok(Some(match &message {
                Some(message) => format!("Stashed the changes as “{message}”."),
                None => "Stashed the changes.".to_owned(),
            }))
        });
    }

    fn apply_stash(&mut self, stash: Stash, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git(Operation::StashApply, window, cx, move |repo| {
            let outcome = repo.stash_apply(&stash.id)?;
            finish(outcome, repo.workdir(), &stash, "Applied")
        });
    }

    fn pop_stash(&mut self, stash: Stash, window: &mut Window, cx: &mut Context<Self>) {
        self.run_git(Operation::StashPop, window, cx, move |repo| {
            let outcome = repo.stash_pop(&stash.id)?;
            finish(outcome, repo.workdir(), &stash, "Popped")
        });
    }

    /// Asks before deleting a stash: nothing keeps its changes once it is gone.
    fn confirm_drop_stash(stash: Stash, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Drop the stash “{}”?", label(&stash)),
            Some("Its changes are deleted. You can't undo this action."),
            &["Drop Stash", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if matches!(answer.await, Ok(0)) {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.run_git(Operation::StashDrop, window, cx, move |repo| {
                        repo.stash_drop(&stash.id)?;
                        Ok(Some(format!("Dropped the stash “{}”.", label(&stash))))
                    });
                });
            }
        })
        .detach();
    }

    /// Asks for the name of the branch to make from `stash`.
    fn ask_stash_branch_name(&mut self, stash: Stash, window: &mut Window, cx: &mut Context<Self>) {
        let options = QuickInputOptions {
            title: Some(format!("Create a branch from the stash “{}”", label(&stash)).into()),
            placeholder: "Branch name".into(),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, text, _, _, window, cx| {
            let name = text.trim().to_owned();
            if name.is_empty() {
                return;
            }
            this.run_git(Operation::StashBranch, window, cx, move |repo| {
                let outcome = repo.stash_branch(&name, &stash.id)?;
                finish(
                    outcome,
                    repo.workdir(),
                    &stash,
                    &format!("Created {name} from"),
                )
            });
        });
    }

    /// Lists the stashes in the quick input, and calls `then` with the one chosen.
    fn pick_stash(
        &mut self,
        title: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Stash, &mut Window, &mut Context<Self>) + 'static,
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
                .background_spawn(async move { scm_panel::open(&root).and_then(|r| r.stashes()) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(stashes) if stashes.is_empty() => {
                    window.push_notification(Notification::info("There are no stashes."), cx);
                }
                Ok(stashes) => {
                    let options = QuickInputOptions {
                        title: Some(title.into()),
                        placeholder: "Select a stash".into(),
                        items: stashes.iter().map(stash_item).collect(),
                        empty_text: Some("No matching stashes".into()),
                        ..QuickInputOptions::default()
                    };
                    this.show_quick_input(
                        options,
                        window,
                        cx,
                        move |this, _, item, _, window, cx| {
                            if let Some(stash) = item.and_then(|index| stashes.get(index)) {
                                then(this, stash.clone(), window, cx);
                            }
                        },
                    );
                }
                Err(err) => window.push_notification(
                    Notification::error(err.detail()).title("The stashes could not be listed"),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Lists the files `stash` changed; choosing one opens what the stash changed in it.
    fn pick_stash_file(&mut self, stash: Stash, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.git_root() else {
            return;
        };
        let id = stash.id.clone();
        cx.spawn_in(window, async move |this, cx| {
            let dir = root.clone();
            let read = cx
                .background_spawn(async move {
                    scm_panel::open(&dir).and_then(|repo| repo.stash_files(&id))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(files) if files.is_empty() => {
                    window.push_notification(Notification::info("The stash has no changes."), cx);
                }
                Ok(files) => {
                    let options = QuickInputOptions {
                        title: Some(format!("Changes in the stash “{}”", label(&stash)).into()),
                        placeholder: "Select a file to see what the stash changed in it".into(),
                        items: files
                            .iter()
                            .map(|change| file_item(change, &root))
                            .collect(),
                        empty_text: Some("No matching files".into()),
                        ..QuickInputOptions::default()
                    };
                    this.show_quick_input(
                        options,
                        window,
                        cx,
                        move |this, _, item, _, window, cx| {
                            if let Some(change) = item.and_then(|index| files.get(index)) {
                                this.open_stash_file(&stash, change, window, cx);
                            }
                        },
                    );
                }
                Err(err) => window.push_notification(
                    Notification::error(err.detail()).title("The stash could not be read"),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Opens what `stash` changed in one of its files, against the commit it was made on.
    fn open_stash_file(
        &mut self,
        stash: &Stash,
        change: &Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.git_root() else {
            return;
        };
        let commit = stash_file_commit(stash, change, &root);
        self.open_commit_diff(&change.path, &commit, window, cx);
    }
}

/// What a stash is called in messages: what its author wrote, or the stash's position.
fn label(stash: &Stash) -> String {
    if stash.message.trim().is_empty() {
        stash.name()
    } else {
        stash.message.clone()
    }
}

fn stash_title(kind: StashKind) -> &'static str {
    match kind {
        StashKind::Tracked => "Stash changes",
        StashKind::IncludeUntracked => "Stash changes, including untracked files",
        StashKind::KeepIndex => "Stash changes, keeping what is staged",
        StashKind::StagedOnly => "Stash only the staged changes",
    }
}

/// A picker row: the stash's message, then its position, branch and age.
fn stash_item(stash: &Stash) -> QuickItem {
    let mut detail = vec![stash.name()];
    detail.extend(stash.branch.clone());
    detail.push(stash.date.clone());
    QuickItem {
        label: label(stash).into(),
        detail: detail.join(" · ").into(),
        ..QuickItem::default()
    }
}

/// A picker row: the file's name, its folder, and a letter for what the stash did to it.
fn file_item(change: &Change, root: &Path) -> QuickItem {
    let name = change
        .path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let dir = change
        .path
        .parent()
        .and_then(|dir| dir.strip_prefix(root).ok())
        .map(|dir| dir.display().to_string())
        .unwrap_or_default();
    QuickItem {
        label: name.into(),
        detail: dir.into(),
        columns: vec![QuickColumn::new(status_letter(&change.kind), STATUS_WIDTH).end()],
        ..QuickItem::default()
    }
}

/// The comparison the diff view makes for one file of a stash: its text in the stash against its
/// text in the commit the stash was made on. The stash commit stands in for a commit that
/// changed the file; a new file the stash took lives on the stash's third parent, which has no
/// parent of its own and so compares with nothing.
pub(crate) fn stash_file_commit(stash: &Stash, change: &Change, root: &Path) -> FileCommit {
    let path = slash_path(&change.path, root);
    let previous_path = match &change.kind {
        FileChange::Renamed { from } => slash_path(from, root),
        _ => path.clone(),
    };
    let id = if change.kind == FileChange::Untracked {
        format!("{}^3", stash.id)
    } else {
        stash.id.clone()
    };
    FileCommit {
        id,
        short_id: stash.name(),
        author: String::new(),
        date: stash.date.clone(),
        subject: label(stash),
        path,
        previous_path,
    }
}

/// `path` relative to `root` with `/` separators, as git names files.
pub(super) fn slash_path(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// What to tell when a stash was brought back: the files in conflict make it a warning, and the
/// stash is kept.
fn finish(outcome: StashOutcome, root: &Path, stash: &Stash, did: &str) -> Outcome {
    match outcome {
        StashOutcome::Applied => Ok(Some(format!("{did} the stash “{}”.", label(stash)))),
        StashOutcome::Conflicts(files) => Err(GitError::MergeConflict(conflict_message(
            &files, root, stash,
        ))),
    }
}

/// The files in conflict, one to a line: as many as a notification lists by name, and how many
/// more there are.
pub(super) fn conflict_lines(files: &[PathBuf], root: &Path) -> Vec<String> {
    let mut lines: Vec<String> = files
        .iter()
        .take(LISTED_FILES)
        .map(|file| {
            let shown = file.strip_prefix(root).unwrap_or(file);
            format!("  \u{2022} {}", shown.display())
        })
        .collect();
    if files.len() > LISTED_FILES {
        lines.push(format!("  and {} more", files.len() - LISTED_FILES));
    }
    lines
}

/// Says which files the stash's changes conflict in, and that it is still there.
fn conflict_message(files: &[PathBuf], root: &Path, stash: &Stash) -> String {
    let mut lines = vec![format!(
        "The stash “{}” conflicts with your changes in:",
        label(stash)
    )];
    lines.extend(conflict_lines(files, root));
    lines.push(
        "The stash is kept. Resolve the conflicts under Merge Changes in Source Control, \
         then drop it."
            .to_owned(),
    );
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stash(message: &str) -> Stash {
        Stash {
            index: 2,
            id: "abc123".into(),
            message: message.into(),
            branch: Some("main".into()),
            date: "3 days ago".into(),
        }
    }

    fn change(path: &str, kind: FileChange) -> Change {
        Change {
            path: Path::new("/repo").join(path),
            kind,
        }
    }

    #[test]
    fn a_stash_without_a_message_is_called_by_its_position() {
        assert_eq!(label(&stash("try it")), "try it");
        assert_eq!(label(&stash("  ")), "stash@{2}");
    }

    #[test]
    fn picker_rows_show_the_position_branch_and_age() {
        let item = stash_item(&stash("try it"));
        assert_eq!(item.label, "try it");
        assert_eq!(item.detail, "stash@{2} · main · 3 days ago");
        let mut detached = stash("x");
        detached.branch = None;
        assert_eq!(stash_item(&detached).detail, "stash@{2} · 3 days ago");
    }

    #[test]
    fn a_stashed_file_is_compared_with_the_commit_before_the_stash() {
        let commit = stash_file_commit(
            &stash("try it"),
            &change("src/a.rs", FileChange::Modified),
            Path::new("/repo"),
        );
        assert_eq!(commit.id, "abc123");
        assert_eq!(
            (commit.path.as_str(), commit.previous_path.as_str()),
            ("src/a.rs", "src/a.rs")
        );
        assert_eq!(commit.short_id, "stash@{2}");
        assert_eq!(commit.subject, "try it");
    }

    #[test]
    fn a_renamed_file_is_compared_under_its_old_name() {
        let kind = FileChange::Renamed {
            from: Path::new("/repo").join("old/name.rs"),
        };
        let commit = stash_file_commit(&stash("x"), &change("new.rs", kind), Path::new("/repo"));
        assert_eq!(commit.path, "new.rs");
        assert_eq!(commit.previous_path, "old/name.rs");
    }

    #[test]
    fn an_untracked_file_is_read_from_the_third_parent() {
        let commit = stash_file_commit(
            &stash("x"),
            &change("new.txt", FileChange::Untracked),
            Path::new("/repo"),
        );
        // `<id>^3` is the commit holding the file; its own parent, `<id>^3^`, does not exist.
        assert_eq!(commit.id, "abc123^3");
    }

    #[test]
    fn conflicts_name_the_files_and_say_the_stash_is_kept() {
        let files: Vec<PathBuf> = (0..7)
            .map(|n| Path::new("/repo").join("dir").join(format!("f{n}.txt")))
            .collect();
        let text = conflict_message(&files, Path::new("/repo"), &stash("try it"));
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(
            lines[0],
            "The stash “try it” conflicts with your changes in:"
        );
        let shown = |n: usize| {
            Path::new("dir")
                .join(format!("f{n}.txt"))
                .display()
                .to_string()
        };
        assert_eq!(lines[1], format!("  \u{2022} {}", shown(0)));
        assert_eq!(lines[5], format!("  \u{2022} {}", shown(4)));
        assert_eq!(lines[6], "  and 2 more");
        assert!(lines[7].starts_with("The stash is kept."));
    }

    #[test]
    fn bringing_a_stash_back_without_conflicts_reports_it() {
        let outcome = finish(
            StashOutcome::Applied,
            Path::new("/repo"),
            &stash("x"),
            "Popped",
        );
        assert_eq!(
            outcome.expect("fine").as_deref(),
            Some("Popped the stash “x”.")
        );
        let outcome = finish(
            StashOutcome::Conflicts(vec![Path::new("/repo/a").to_path_buf()]),
            Path::new("/repo"),
            &stash("x"),
            "Popped",
        );
        assert!(matches!(outcome, Err(GitError::MergeConflict(_))));
    }

    #[test]
    fn titles_tell_the_kinds_apart() {
        let titles: Vec<_> = [
            StashKind::Tracked,
            StashKind::IncludeUntracked,
            StashKind::KeepIndex,
            StashKind::StagedOnly,
        ]
        .map(stash_title)
        .into();
        for (at, title) in titles.iter().enumerate() {
            assert!(!titles[at + 1..].contains(title));
        }
    }
}
