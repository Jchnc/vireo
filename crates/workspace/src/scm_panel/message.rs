//! What the commit message and the changes say about whether and how to commit: the length of the
//! subject line against the usual limits, why the button is disabled, and what it is called.

use std::collections::HashSet;
use std::path::Path;

use vireo_git::{Change, FileChange};

/// The length up to which a subject line reads well in a list of commits.
const SUBJECT_SHORT: usize = 50;
/// The length past which tools cut a subject line short.
const SUBJECT_LONG: usize = 72;

/// How a subject line stands against the limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SubjectLevel {
    /// Within the short limit.
    Short,
    /// Past the short limit, still within the long one.
    Long,
    /// Past the long limit.
    TooLong,
}

/// The length of the subject line, the limit it is read against and how it stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SubjectHint {
    pub length: usize,
    pub limit: usize,
    pub level: SubjectLevel,
}

/// How the first line of `message` stands against the 50 and 72 column guides. `None` while the
/// message is blank, when there is nothing to measure.
pub(super) fn subject_hint(message: &str) -> Option<SubjectHint> {
    let subject = message
        .lines()
        .map(str::trim_end)
        .find(|line| !line.trim().is_empty())?;
    let length = subject.chars().count();
    let (limit, level) = if length <= SUBJECT_SHORT {
        (SUBJECT_SHORT, SubjectLevel::Short)
    } else if length <= SUBJECT_LONG {
        (SUBJECT_LONG, SubjectLevel::Long)
    } else {
        (SUBJECT_LONG, SubjectLevel::TooLong)
    };
    Some(SubjectHint {
        length,
        limit,
        level,
    })
}

/// Why committing is not possible right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Blocker {
    /// Another git operation is running, and git locks the index while it works.
    Busy,
    /// No file changed, and no commit is being amended.
    NothingToCommit,
    /// The message is blank.
    NoMessage,
}

impl Blocker {
    /// The reason in words, for the button's tooltip and for the error shown on Ctrl+Enter.
    pub(super) fn reason(self) -> &'static str {
        match self {
            Self::Busy => "Another git operation is still running",
            Self::NothingToCommit => "Nothing to commit",
            Self::NoMessage => "Write a commit message first",
        }
    }
}

/// What stops a commit, if anything. Amending a commit needs no changes, since it may only
/// reword it.
pub(super) fn blocker(
    busy: bool,
    amend: bool,
    has_changes: bool,
    message: &str,
) -> Option<Blocker> {
    if busy {
        Some(Blocker::Busy)
    } else if !amend && !has_changes {
        Some(Blocker::NothingToCommit)
    } else if message.trim().is_empty() {
        Some(Blocker::NoMessage)
    } else {
        None
    }
}

/// How many files and which of them stand against the next commit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Counts {
    pub staged: usize,
    /// Every file with changes, staged or not, counted once.
    pub total: usize,
}

impl Counts {
    pub(super) fn of(staged: &[Change], unstaged: &[Change], untracked: &[Change]) -> Self {
        // A file changed in the index and on disk is in both lists. Thousands
        // of changes make a scan of the staged ones for each of the others
        // take longer than a frame.
        let staged_paths: HashSet<&Path> =
            staged.iter().map(|change| change.path.as_path()).collect();
        let also_unstaged = unstaged
            .iter()
            .filter(|change| staged_paths.contains(change.path.as_path()))
            .count();
        Self {
            staged: staged.len(),
            total: staged.len() + unstaged.len() - also_unstaged + untracked.len(),
        }
    }
}

/// The text of the commit button: committing everything is said out loud, since it also stages.
pub(super) fn commit_label(amend: bool, staged: usize) -> &'static str {
    match (amend, staged) {
        (true, _) => "Amend Commit",
        (false, 0) => "Commit All",
        (false, _) => "Commit",
    }
}

/// What the commit button will do, for its tooltip.
pub(super) fn commit_tooltip(amend: bool, counts: Counts) -> String {
    match (amend, counts.staged) {
        (true, 0) => "Reword the last commit".to_owned(),
        (true, staged) => format!("Add {} to the last commit", plural(staged, "staged file")),
        (false, 0) => format!("Stage and commit {}", plural(counts.total, "changed file")),
        (false, staged) => format!("Commit {}", plural(staged, "staged file")),
    }
}

/// `1 file`, `3 files`.
fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// Splits the unstaged changes of a repository into the changes to files it tracks and the files
/// it has not seen yet, in this order.
pub(super) fn split_untracked(unstaged: Vec<Change>) -> (Vec<Change>, Vec<Change>) {
    unstaged
        .into_iter()
        .partition(|change| change.kind != FileChange::Untracked)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn change(path: &str, kind: FileChange) -> Change {
        Change {
            path: PathBuf::from(path),
            kind,
        }
    }

    #[test]
    fn a_blank_message_has_no_subject_to_measure() {
        assert_eq!(subject_hint(""), None);
        assert_eq!(subject_hint("  \n\t\n"), None);
    }

    #[test]
    fn the_subject_is_the_first_line_in_characters() {
        let hint = subject_hint("Fix café\n\nA body line that is far longer than the subject.")
            .expect("hint");
        assert_eq!(hint.length, 8);
        assert_eq!(hint.limit, 50);
        assert_eq!(hint.level, SubjectLevel::Short);
        // Leading blank lines are dropped by git, so they do not count.
        assert_eq!(subject_hint("\n\nFix").map(|hint| hint.length), Some(3));
    }

    #[test]
    fn the_limits_are_inclusive() {
        let level = |length: usize| subject_hint(&"x".repeat(length)).expect("hint").level;
        assert_eq!(level(50), SubjectLevel::Short);
        assert_eq!(level(51), SubjectLevel::Long);
        assert_eq!(level(72), SubjectLevel::Long);
        assert_eq!(level(73), SubjectLevel::TooLong);
        let hint = subject_hint(&"x".repeat(60)).expect("hint");
        assert_eq!((hint.length, hint.limit), (60, 72));
        let hint = subject_hint(&"x".repeat(90)).expect("hint");
        assert_eq!((hint.length, hint.limit), (90, 72));
    }

    #[test]
    fn the_blockers_come_in_order_of_what_to_fix_first() {
        assert_eq!(blocker(true, false, true, "msg"), Some(Blocker::Busy));
        assert_eq!(
            blocker(false, false, false, ""),
            Some(Blocker::NothingToCommit)
        );
        assert_eq!(blocker(false, false, true, " \n"), Some(Blocker::NoMessage));
        assert_eq!(blocker(false, false, true, "msg"), None);
    }

    #[test]
    fn amending_needs_no_changes_but_a_message() {
        assert_eq!(blocker(false, true, false, "reworded"), None);
        assert_eq!(blocker(false, true, false, ""), Some(Blocker::NoMessage));
    }

    #[test]
    fn every_blocker_explains_itself() {
        assert_eq!(Blocker::NothingToCommit.reason(), "Nothing to commit");
        assert!(Blocker::NoMessage.reason().contains("message"));
        assert!(Blocker::Busy.reason().contains("running"));
    }

    #[test]
    fn a_file_changed_in_the_index_and_on_disk_counts_once() {
        let staged = [
            change("a", FileChange::Modified),
            change("b", FileChange::Added),
        ];
        let unstaged = [change("a", FileChange::Modified)];
        let untracked = [change("c", FileChange::Untracked)];
        let counts = Counts::of(&staged, &unstaged, &untracked);
        assert_eq!(
            counts,
            Counts {
                staged: 2,
                total: 3
            }
        );
        assert_eq!(Counts::of(&[], &[], &[]), Counts::default());
    }

    #[test]
    fn thousands_of_changes_are_counted_at_once() {
        let named = |prefix: &str, count: usize, kind: &FileChange| -> Vec<Change> {
            (0..count)
                .map(|index| change(&format!("{prefix}{index}"), kind.clone()))
                .collect()
        };
        // 3,000 staged files, and 3,000 unstaged ones of which 1,000 are staged too.
        let staged = named("f", 3000, &FileChange::Modified);
        let mut unstaged = named("g", 2000, &FileChange::Modified);
        unstaged.extend(named("f", 1000, &FileChange::Modified));
        let counts = Counts::of(&staged, &unstaged, &[]);
        assert_eq!(
            counts,
            Counts {
                staged: 3000,
                total: 3000 + 2000
            }
        );
    }

    #[test]
    fn the_button_says_what_it_commits() {
        assert_eq!(commit_label(false, 0), "Commit All");
        assert_eq!(commit_label(false, 2), "Commit");
        assert_eq!(commit_label(true, 0), "Amend Commit");
        assert_eq!(commit_label(true, 2), "Amend Commit");
    }

    #[test]
    fn the_tooltip_counts_what_is_committed() {
        let counts = |staged, total| Counts { staged, total };
        assert_eq!(commit_tooltip(false, counts(1, 4)), "Commit 1 staged file");
        assert_eq!(commit_tooltip(false, counts(3, 4)), "Commit 3 staged files");
        assert_eq!(
            commit_tooltip(false, counts(0, 4)),
            "Stage and commit 4 changed files"
        );
        assert_eq!(commit_tooltip(true, counts(0, 4)), "Reword the last commit");
        assert_eq!(
            commit_tooltip(true, counts(2, 4)),
            "Add 2 staged files to the last commit"
        );
    }

    #[test]
    fn untracked_files_are_told_from_changes_to_tracked_ones() {
        let (tracked, untracked) = split_untracked(vec![
            change("a", FileChange::Modified),
            change("b", FileChange::Untracked),
            change("c", FileChange::Deleted),
            change("d", FileChange::Untracked),
        ]);
        let paths = |list: &[Change]| -> Vec<PathBuf> {
            list.iter().map(|change| change.path.clone()).collect()
        };
        assert_eq!(paths(&tracked), [PathBuf::from("a"), PathBuf::from("c")]);
        assert_eq!(paths(&untracked), [PathBuf::from("b"), PathBuf::from("d")]);
    }
}
