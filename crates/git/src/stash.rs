//! Stashes: setting local changes aside, and bringing them back.
//!
//! Stashes are named by the id of their commit, not by their position in the list, because the
//! position changes whenever a stash is made or dropped, possibly by another program.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use crate::branch::check_branch_name;
use crate::changes::{Change, FileChange};
use crate::cli::{Output, command_error, is_object_id, run, run_checked, run_internal};
use crate::error::GitError;
use crate::repository::Repository;

/// Starts each stash in the list output. A NUL is the one byte that git never prints from a
/// message, where the other separators can be written into one to make a stash of its own.
const RECORD: char = '\0';
const SEPARATOR: char = '\x1f';
const FORMAT: &str = "--format=%x00%H%x1f%gs%x1f%cr";

/// What `git stash` writes for the branch of a detached `HEAD`.
const NO_BRANCH: &str = "(no branch)";

/// A set of changes put aside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stash {
    /// Position in the list, 0 for the newest. Only good until the list changes.
    pub index: usize,
    /// Full object id of the stash commit, which stays the same while the list changes.
    pub id: String,
    /// What the user wrote when stashing, or the last commit's subject when they wrote nothing.
    pub message: String,
    /// The branch that was checked out when the stash was made; `None` for a detached `HEAD`.
    pub branch: Option<String>,
    /// When it was made, as git words it: `3 days ago`.
    pub date: String,
}

impl Stash {
    /// The name git knows it by while it is at this position: `stash@{0}`.
    #[must_use]
    pub fn name(&self) -> String {
        stash_name(self.index)
    }
}

/// Which changes a new stash takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StashKind {
    /// Changes to tracked files, staged or not. Untracked files stay.
    #[default]
    Tracked,
    /// Tracked changes and new files git does not know yet.
    IncludeUntracked,
    /// Tracked changes, leaving what is staged in the index as well, to commit it as it is.
    KeepIndex,
    /// Only what is staged.
    StagedOnly,
}

impl StashKind {
    fn flags(self) -> &'static [&'static str] {
        match self {
            Self::Tracked => &[],
            Self::IncludeUntracked => &["--include-untracked"],
            Self::KeepIndex => &["--keep-index"],
            Self::StagedOnly => &["--staged"],
        }
    }
}

/// How bringing a stash back ended, when git did not refuse outright.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StashOutcome {
    /// Every change was put back.
    Applied,
    /// The changes met others in the same places. The files named hold conflict markers to
    /// resolve, and the stash is kept.
    Conflicts(Vec<PathBuf>),
}

fn stash_name(index: usize) -> String {
    format!("stash@{{{index}}}")
}

impl Repository {
    /// Every stash, newest first.
    ///
    /// # Errors
    /// Fails when git cannot run or cannot read the stash list.
    pub fn stashes(&self) -> Result<Vec<Stash>, GitError> {
        let out = run_checked(self.target(), &["stash", "list", FORMAT], None, true)?;
        Ok(parse_stashes(&String::from_utf8_lossy(&out.stdout)))
    }

    /// Sets the local changes `kind` takes aside, with `message` when it has text, and puts the
    /// files back to the last commit (except what [`StashKind::KeepIndex`] keeps).
    ///
    /// # Errors
    /// [`GitError::NothingToStash`] when there is nothing to take, [`GitError::IdentityMissing`]
    /// when `user.name` or `user.email` is not set, or git's own failure.
    pub fn stash_push(&self, message: Option<&str>, kind: StashKind) -> Result<(), GitError> {
        let before = self.stash_top();
        let mut args: Vec<OsString> = ["stash", "push"].map(OsString::from).into();
        args.extend(kind.flags().iter().map(OsString::from));
        if let Some(message) = message.map(str::trim).filter(|m| !m.is_empty()) {
            args.extend(["-m", message].map(OsString::from));
        }
        let out = run_internal(self.target(), &args)?;
        if !out.success {
            return Err(self.explain_stash_failure(&args, &out));
        }
        // Git says "No local changes to save" and still succeeds; the words depend on the locale,
        // so the stash ref is what tells.
        if self.stash_top() == before {
            return Err(GitError::NothingToStash);
        }
        Ok(())
    }

    /// Puts the changes of stash `id` back, keeping the stash.
    ///
    /// # Errors
    /// [`GitError::StashGone`] when the stash is not in the list any more, or git's own failure,
    /// such as local changes that the stash would overwrite.
    pub fn stash_apply(&self, id: &str) -> Result<StashOutcome, GitError> {
        let name = self.stash_name_of(id)?;
        self.bring_back(&["stash", "apply", &name])
    }

    /// Puts the changes of stash `id` back and drops the stash, unless they conflict with local
    /// changes: then the stash is kept.
    ///
    /// # Errors
    /// Those of [`Repository::stash_apply`].
    pub fn stash_pop(&self, id: &str) -> Result<StashOutcome, GitError> {
        let name = self.stash_name_of(id)?;
        self.bring_back(&["stash", "pop", &name])
    }

    /// Deletes stash `id`.
    ///
    /// # Errors
    /// [`GitError::StashGone`] when the stash is not in the list any more.
    pub fn stash_drop(&self, id: &str) -> Result<(), GitError> {
        let name = self.stash_name_of(id)?;
        let out = run_internal(self.target(), &["stash", "drop", &name])?;
        if out.success {
            Ok(())
        } else {
            Err(command_error(&["stash", "drop"], &out))
        }
    }

    /// Creates the branch `name` at the commit stash `id` was made on, switches to it and puts
    /// the stash's changes there. The stash is dropped, unless they conflict.
    ///
    /// # Errors
    /// [`GitError::InvalidBranchName`], [`GitError::StashGone`], or git's own failure: the branch
    /// exists, local changes would be overwritten.
    pub fn stash_branch(&self, name: &str, id: &str) -> Result<StashOutcome, GitError> {
        check_branch_name(self, name)?;
        let stash = self.stash_name_of(id)?;
        self.bring_back(&["stash", "branch", name, &stash])
    }

    /// The files stash `id` changed, as a commit would have: `Added`, `Modified`, `Deleted`,
    /// `Renamed`, and `Untracked` for the new files a stash made with
    /// [`StashKind::IncludeUntracked`] holds. Sorted by path.
    ///
    /// # Errors
    /// [`GitError::StashGone`] when `id` is not the id of an object, or git's own failure when git
    /// cannot run or it is not a stash.
    pub fn stash_files(&self, id: &str) -> Result<Vec<Change>, GitError> {
        if !is_object_id(id) {
            return Err(GitError::StashGone);
        }
        let (parent, stashed) = (format!("{id}^1"), id.to_owned());
        let out = run_checked(
            self.target(),
            &[
                "diff",
                "--name-status",
                "-z",
                "-M",
                "--no-color",
                "--no-ext-diff",
                &parent,
                &stashed,
            ],
            None,
            true,
        )?;
        let mut files = parse_name_status(self.workdir(), &out.stdout);
        files.extend(self.stash_untracked(id)?);
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    }

    /// The revision that holds the files `id` carries that git did not know: the stash's third
    /// parent, when it has one.
    #[must_use]
    pub fn stash_untracked_revision(&self, id: &str) -> Option<String> {
        if !is_object_id(id) {
            return None;
        }
        let rev = format!("{id}^3");
        run(
            self.target(),
            &["rev-parse", "--verify", "--quiet", &rev],
            None,
            true,
        )
        .ok()
        .filter(|out| out.success)
        .map(|_| rev)
    }

    fn stash_untracked(&self, id: &str) -> Result<Vec<Change>, GitError> {
        let Some(rev) = self.stash_untracked_revision(id) else {
            return Ok(Vec::new());
        };
        let out = run_checked(
            self.target(),
            &["ls-tree", "-r", "--name-only", "-z", &rev],
            None,
            true,
        )?;
        Ok(out
            .stdout
            .split(|byte| *byte == 0)
            .filter(|name| !name.is_empty())
            .filter_map(|name| inside(self.workdir(), &String::from_utf8_lossy(name)))
            .map(|path| Change {
                path,
                kind: FileChange::Untracked,
            })
            .collect())
    }

    /// The id of the newest stash, to see whether a push made one.
    fn stash_top(&self) -> Option<String> {
        let out = run(
            self.target(),
            &["rev-parse", "--verify", "--quiet", "refs/stash"],
            None,
            true,
        )
        .ok()?;
        out.success.then(|| out.stdout_text())
    }

    /// The name stash `id` has now: `stash@{2}`.
    fn stash_name_of(&self, id: &str) -> Result<String, GitError> {
        self.stashes()?
            .iter()
            .find(|stash| stash.id == id)
            .map(Stash::name)
            .ok_or(GitError::StashGone)
    }

    /// Runs a command that writes stashed changes into the working tree, and tells conflicts
    /// from other failures: conflicts leave files unmerged that were not before.
    fn bring_back(&self, args: &[&str]) -> Result<StashOutcome, GitError> {
        let before = self.unmerged();
        let out = run_internal(self.target(), args)?;
        if out.success {
            return Ok(StashOutcome::Applied);
        }
        let new: Vec<PathBuf> = self
            .unmerged()
            .into_iter()
            .filter(|path| !before.contains(path))
            .collect();
        if new.is_empty() {
            Err(command_error(args, &out))
        } else {
            Ok(StashOutcome::Conflicts(new))
        }
    }

    /// The files with unresolved conflicts.
    pub(crate) fn unmerged(&self) -> Vec<PathBuf> {
        self.changes()
            .map(|changes| changes.conflicted.into_iter().map(|c| c.path).collect())
            .unwrap_or_default()
    }

    fn explain_stash_failure(&self, args: &[OsString], out: &Output) -> GitError {
        for var in ["GIT_COMMITTER_IDENT", "GIT_AUTHOR_IDENT"] {
            if let Ok(ident) = run(self.target(), &["var", var], None, true)
                && !ident.success
            {
                return GitError::IdentityMissing(
                    String::from_utf8_lossy(&ident.stderr).trim().to_owned(),
                );
            }
        }
        command_error(args, out)
    }
}

/// Parses `git stash list` output made with [`FORMAT`], newest first.
fn parse_stashes(text: &str) -> Vec<Stash> {
    text.split(RECORD)
        .filter(|record| !record.trim().is_empty())
        .enumerate()
        .filter_map(|(index, record)| parse_stash(index, record.trim_end()))
        .collect()
}

fn parse_stash(index: usize, record: &str) -> Option<Stash> {
    let mut fields = record.split(SEPARATOR);
    let id = fields.next().filter(|id| is_object_id(id))?;
    let subject = fields.next()?;
    let date = fields.next()?;
    let (branch, message) = split_subject(subject);
    Some(Stash {
        index,
        id: id.to_owned(),
        message,
        branch,
        date: date.to_owned(),
    })
}

/// The branch and the message of a stash's reflog subject: `On main: wip`, or git's own
/// `WIP on main: 1a2b3c4 Last subject`, whose abbreviated id is left out.
fn split_subject(subject: &str) -> (Option<String>, String) {
    let (rest, automatic) = match subject.strip_prefix("WIP on ") {
        Some(rest) => (rest, true),
        None => match subject.strip_prefix("On ") {
            Some(rest) => (rest, false),
            None => return (None, subject.to_owned()),
        },
    };
    // Branch names cannot hold a colon, so the first one ends the branch.
    let Some((branch, message)) = rest.split_once(": ") else {
        return (None, subject.to_owned());
    };
    let message = if automatic {
        message
            .split_once(' ')
            .map_or(message, |(_, subject)| subject)
    } else {
        message
    };
    let branch = (branch != NO_BRANCH).then(|| branch.to_owned());
    (branch, message.to_owned())
}

/// `name`, a path that git printed, under `workdir`; `None` when it would lead anywhere else.
/// The names are those of a commit's tree, which its author chooses: joining one that is absolute,
/// that holds `..` or that starts with a drive or a network share would leave the working tree,
/// and Windows connects to the share to open it.
pub(crate) fn inside(workdir: &Path, name: &str) -> Option<PathBuf> {
    let relative = Path::new(name);
    relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
        .then(|| workdir.join(relative))
}

/// Parses `git diff --name-status -z`: a status, then one path, or two for a rename or a copy.
/// An entry whose path does not lie under `workdir` is left out.
pub(crate) fn parse_name_status(workdir: &Path, bytes: &[u8]) -> Vec<Change> {
    let mut parts = bytes
        .split(|byte| *byte == 0)
        .map(|part| String::from_utf8_lossy(part).into_owned());
    let mut files = Vec::new();
    while let Some(status) = parts.next() {
        let Some(letter) = status.chars().next() else {
            continue;
        };
        let Some(first) = parts.next() else { break };
        let kind = match letter {
            'A' => FileChange::Added,
            'D' => FileChange::Deleted,
            'T' => FileChange::TypeChange,
            'R' | 'C' => {
                let Some(new) = parts.next() else { break };
                if let (Some(path), Some(from)) = (inside(workdir, &new), inside(workdir, &first)) {
                    files.push(Change {
                        path,
                        kind: if letter == 'R' {
                            FileChange::Renamed { from }
                        } else {
                            FileChange::Added
                        },
                    });
                }
                continue;
            }
            _ => FileChange::Modified,
        };
        if let Some(path) = inside(workdir, &first) {
            files.push(Change { path, kind });
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real `git stash list` output: a message, an automatic one, a detached `HEAD`, and a stash
    /// made by `git stash store`.
    const FIXTURE: &str = "\u{0}1111111111111111111111111111111111111111\u{1f}On feature/x: try the new parser\u{1f}2 hours ago\n\
\u{0}2222222222222222222222222222222222222222\u{1f}WIP on main: 3e1f6a0 Tidy the greeting\u{1f}3 days ago\n\
\u{0}3333333333333333333333333333333333333333\u{1f}WIP on (no branch): 9d8c7b6 Detached\u{1f}2 weeks ago\n\
\u{0}4444444444444444444444444444444444444444\u{1f}saved by a script\u{1f}1 year ago\n";

    #[test]
    fn the_list_reads_messages_branches_and_ages() {
        let stashes = parse_stashes(FIXTURE);
        assert_eq!(stashes.len(), 4);

        let named = &stashes[0];
        assert_eq!(named.index, 0);
        assert_eq!(named.id, "1".repeat(40));
        assert_eq!(named.message, "try the new parser");
        assert_eq!(named.branch.as_deref(), Some("feature/x"));
        assert_eq!(named.date, "2 hours ago");
        assert_eq!(named.name(), "stash@{0}");

        let automatic = &stashes[1];
        assert_eq!(automatic.message, "Tidy the greeting");
        assert_eq!(automatic.branch.as_deref(), Some("main"));
        assert_eq!(automatic.name(), "stash@{1}");
    }

    #[test]
    fn a_detached_head_and_foreign_subjects_have_no_branch() {
        let stashes = parse_stashes(FIXTURE);
        assert_eq!(stashes[2].branch, None);
        assert_eq!(stashes[2].message, "Detached");
        assert_eq!(stashes[3].branch, None);
        assert_eq!(stashes[3].message, "saved by a script");
    }

    #[test]
    fn a_message_may_hold_colons_and_nothing_parses_from_nothing() {
        let (branch, message) = split_subject("On main: fix: the parser: again");
        assert_eq!(branch.as_deref(), Some("main"));
        assert_eq!(message, "fix: the parser: again");
        assert_eq!(parse_stashes(""), []);
    }

    #[test]
    fn a_record_whose_id_is_not_an_object_id_is_not_a_stash_but_keeps_its_place() {
        let text = format!(
            "\u{0}--output=/tmp/x\u{1f}On main: forged\u{1f}now\n\u{0}{}\u{1f}On main: real\u{1f}now\n",
            "5".repeat(40)
        );
        let stashes = parse_stashes(&text);
        assert_eq!(stashes.len(), 1);
        assert_eq!(stashes[0].message, "real");
        assert_eq!(stashes[0].index, 1);
    }

    #[test]
    fn a_path_that_leaves_the_working_tree_is_left_out() {
        let root = Path::new("root");
        let mut bytes = b"M\0ok.txt\0A\0../outside.txt\0A\0/etc/passwd\0D\0a/../../b\0".to_vec();
        bytes.extend_from_slice(
            b"R100\0ok.txt\0../moved.txt\0R100\0../old.txt\0new.txt\0M\0fine/too.txt\0",
        );
        if cfg!(windows) {
            bytes.extend_from_slice(b"A\0\\\\host\\share\\x\0A\0C:\\x\0");
        }
        let files = parse_name_status(root, &bytes);
        let paths: Vec<_> = files.iter().map(|change| change.path.clone()).collect();
        assert_eq!(paths, [root.join("ok.txt"), root.join("fine/too.txt")]);
    }

    #[test]
    fn name_status_output_becomes_changes() {
        let root = Path::new("root");
        let bytes = b"M\0a.txt\0A\0dir/new.txt\0D\0gone.txt\0R096\0old.txt\0moved.txt\0T\0link\0";
        let files = parse_name_status(root, bytes);
        let summary: Vec<_> = files
            .iter()
            .map(|c| (c.path.clone(), c.kind.clone()))
            .collect();
        assert_eq!(
            summary,
            [
                (root.join("a.txt"), FileChange::Modified),
                (root.join("dir/new.txt"), FileChange::Added),
                (root.join("gone.txt"), FileChange::Deleted),
                (
                    root.join("moved.txt"),
                    FileChange::Renamed {
                        from: root.join("old.txt")
                    }
                ),
                (root.join("link"), FileChange::TypeChange),
            ]
        );
    }
}
