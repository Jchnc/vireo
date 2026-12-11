//! Tests of stashing against throwaway repositories made with the `git` executable.

use crate::sandbox::Sandbox;
use crate::{FileChange, GitError, StashKind, StashOutcome};

const BASE: &[(&str, &str)] = &[("a.txt", "alpha\n"), ("b.txt", "bravo\n")];

fn based() -> Option<Sandbox> {
    let sb = Sandbox::new(true)?;
    sb.commit_files(BASE);
    Some(sb)
}

#[test]
fn the_list_holds_messages_branches_and_ages_newest_first() {
    let Some(sb) = based() else { return };
    sb.write("a.txt", "one\n");
    sb.repo()
        .stash_push(Some("  first idea  "), StashKind::Tracked)
        .expect("push");
    sb.write("b.txt", "two\n");
    sb.repo()
        .stash_push(None, StashKind::Tracked)
        .expect("push");

    let stashes = sb.repo().stashes().expect("list");
    assert_eq!(stashes.len(), 2);
    assert_eq!(stashes[0].index, 0);
    assert_eq!(stashes[0].message, "base");
    assert_eq!(stashes[0].branch.as_deref(), Some("trunk"));
    assert_eq!(stashes[0].id, sb.git(&["rev-parse", "stash@{0}"]));
    assert_ne!(stashes[0].date, "");
    assert_eq!(stashes[1].message, "first idea");
    assert_eq!(stashes[1].name(), "stash@{1}");
    // The working tree is back at the last commit.
    assert_eq!(sb.read("a.txt"), "alpha\n");
}

#[test]
fn an_empty_list_is_not_an_error() {
    let Some(sb) = based() else { return };
    assert_eq!(sb.repo().stashes().expect("list"), []);
}

#[test]
fn nothing_to_stash_is_reported() {
    let Some(sb) = based() else { return };
    let err = sb.repo().stash_push(None, StashKind::Tracked).unwrap_err();
    assert!(matches!(err, GitError::NothingToStash), "{err}");
    // An untracked file is only taken when asked for.
    sb.write("new.txt", "n\n");
    let err = sb.repo().stash_push(None, StashKind::Tracked).unwrap_err();
    assert!(matches!(err, GitError::NothingToStash), "{err}");
    sb.repo()
        .stash_push(None, StashKind::IncludeUntracked)
        .expect("push");
    assert!(!sb.at("new.txt").exists());
}

#[test]
fn the_kinds_take_different_changes() {
    let Some(sb) = based() else { return };

    // Staged only: the unstaged edit of another file stays on disk.
    sb.write("a.txt", "staged\n");
    sb.git(&["add", "a.txt"]);
    sb.write("b.txt", "unstaged\n");
    sb.repo()
        .stash_push(Some("staged"), StashKind::StagedOnly)
        .expect("push");
    assert_eq!(sb.read("a.txt"), "alpha\n");
    assert_eq!(sb.read("b.txt"), "unstaged\n");
    sb.git(&["checkout", "--", "b.txt"]);

    // Keep index: what was staged stays staged and on disk.
    sb.write("a.txt", "kept\n");
    sb.git(&["add", "a.txt"]);
    sb.write("b.txt", "dropped\n");
    sb.repo()
        .stash_push(Some("keep"), StashKind::KeepIndex)
        .expect("push");
    assert_eq!(sb.read("a.txt"), "kept\n");
    assert_eq!(sb.read("b.txt"), "bravo\n");
    assert_eq!(sb.repo().stashes().expect("list").len(), 2);
}

#[test]
fn applying_keeps_the_stash_and_popping_drops_it() {
    let Some(sb) = based() else { return };
    sb.write("a.txt", "one\n");
    sb.repo()
        .stash_push(None, StashKind::Tracked)
        .expect("push");
    let id = sb.repo().stashes().expect("list")[0].id.clone();

    let outcome = sb.repo().stash_apply(&id).expect("apply");
    assert_eq!(outcome, StashOutcome::Applied);
    assert_eq!(sb.read("a.txt"), "one\n");
    assert_eq!(sb.repo().stashes().expect("list").len(), 1);

    sb.git(&["checkout", "--", "a.txt"]);
    let outcome = sb.repo().stash_pop(&id).expect("pop");
    assert_eq!(outcome, StashOutcome::Applied);
    assert_eq!(sb.read("a.txt"), "one\n");
    assert_eq!(sb.repo().stashes().expect("list"), []);
}

#[test]
fn a_stash_is_found_by_its_id_whatever_its_position() {
    let Some(sb) = based() else { return };
    sb.write("a.txt", "older\n");
    sb.repo()
        .stash_push(Some("older"), StashKind::Tracked)
        .expect("push");
    let older = sb.repo().stashes().expect("list")[0].id.clone();
    sb.write("b.txt", "newer\n");
    sb.repo()
        .stash_push(Some("newer"), StashKind::Tracked)
        .expect("push");

    // The older stash moved to position 1.
    sb.repo().stash_drop(&older).expect("drop");
    let left = sb.repo().stashes().expect("list");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].message, "newer");

    let err = sb.repo().stash_drop(&older).unwrap_err();
    assert!(matches!(err, GitError::StashGone), "{err}");
    let err = sb.repo().stash_apply(&older).unwrap_err();
    assert!(matches!(err, GitError::StashGone), "{err}");
}

#[test]
fn conflicts_are_reported_and_keep_the_stash() {
    let Some(sb) = based() else { return };
    sb.write("a.txt", "from the stash\n");
    sb.repo()
        .stash_push(None, StashKind::Tracked)
        .expect("push");
    sb.commit_as(&[("a.txt", "from a commit\n")], "Change a");
    let id = sb.repo().stashes().expect("list")[0].id.clone();

    let outcome = sb.repo().stash_pop(&id).expect("pop");
    assert_eq!(outcome, StashOutcome::Conflicts(vec![sb.at("a.txt")]));
    assert!(sb.read("a.txt").contains("<<<<<<<"));
    assert_eq!(sb.repo().stashes().expect("list").len(), 1);
}

#[test]
fn local_changes_in_the_way_are_an_error_not_a_conflict() {
    let Some(sb) = based() else { return };
    sb.write("a.txt", "from the stash\n");
    sb.repo()
        .stash_push(None, StashKind::Tracked)
        .expect("push");
    let id = sb.repo().stashes().expect("list")[0].id.clone();
    sb.commit_as(&[("a.txt", "from a commit\n")], "Change a");
    sb.write("a.txt", "unsaved work\n");

    let err = sb.repo().stash_apply(&id).unwrap_err();
    assert!(matches!(err, GitError::Command { .. }), "{err}");
    assert_eq!(sb.read("a.txt"), "unsaved work\n");
}

#[test]
fn a_branch_can_be_made_from_a_stash() {
    let Some(sb) = based() else { return };
    sb.write("a.txt", "one\n");
    sb.repo()
        .stash_push(None, StashKind::Tracked)
        .expect("push");
    let id = sb.repo().stashes().expect("list")[0].id.clone();
    sb.commit_as(&[("b.txt", "later\n")], "Moves on");

    let outcome = sb.repo().stash_branch("from-stash", &id).expect("branch");
    assert_eq!(outcome, StashOutcome::Applied);
    assert_eq!(sb.repo().branch().as_deref(), Some("from-stash"));
    assert_eq!(sb.read("a.txt"), "one\n");
    assert_eq!(sb.read("b.txt"), "bravo\n");
    assert_eq!(sb.repo().stashes().expect("list"), []);

    let err = sb.repo().stash_branch("-bad", &id).unwrap_err();
    assert!(matches!(err, GitError::InvalidBranchName(_)), "{err}");
}

#[test]
fn the_files_of_a_stash_are_listed_with_what_happened_to_them() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(&[
        ("a.txt", "alpha\n"),
        ("b.txt", "bravo\n"),
        ("c.txt", "charlie\n"),
    ]);
    sb.write("a.txt", "changed\n");
    std::fs::remove_file(sb.at("b.txt")).expect("remove");
    sb.write("added.txt", "added\n");
    sb.git(&["add", "added.txt"]);
    sb.write("dir/untracked.txt", "u\n");
    sb.repo()
        .stash_push(None, StashKind::IncludeUntracked)
        .expect("push");
    let id = sb.repo().stashes().expect("list")[0].id.clone();

    let files = sb.repo().stash_files(&id).expect("files");
    let summary: Vec<_> = files
        .iter()
        .map(|file| (file.path.clone(), file.kind.clone()))
        .collect();
    assert_eq!(
        summary,
        [
            (sb.at("a.txt"), FileChange::Modified),
            (sb.at("added.txt"), FileChange::Added),
            (sb.at("b.txt"), FileChange::Deleted),
            (sb.at("dir/untracked.txt"), FileChange::Untracked),
        ]
    );
    // The untracked file's text is on the stash's third parent.
    let rev = sb
        .repo()
        .stash_untracked_revision(&id)
        .expect("third parent");
    let text = sb
        .repo()
        .revision_text(&rev, "dir/untracked.txt")
        .expect("text");
    assert_eq!(text.as_deref(), Some("u\n"));
    assert_eq!(
        sb.repo()
            .revision_text(&format!("{id}^"), "a.txt")
            .expect("text")
            .as_deref(),
        Some("alpha\n")
    );
    assert_eq!(
        sb.repo()
            .revision_text(&id, "a.txt")
            .expect("text")
            .as_deref(),
        Some("changed\n")
    );
}

#[test]
fn a_stash_without_untracked_files_has_no_third_parent() {
    let Some(sb) = based() else { return };
    sb.write("a.txt", "one\n");
    sb.repo()
        .stash_push(None, StashKind::Tracked)
        .expect("push");
    let id = sb.repo().stashes().expect("list")[0].id.clone();
    assert_eq!(sb.repo().stash_untracked_revision(&id), None);
}

#[test]
fn an_id_that_is_not_an_object_id_is_never_given_to_git() {
    let Some(sb) = based() else { return };
    sb.write("a.txt", "one\n");
    sb.repo()
        .stash_push(None, StashKind::Tracked)
        .expect("push");
    let repo = sb.repo();
    for id in ["--output=injected", "-p", "stash@{0}", ""] {
        assert!(
            matches!(repo.stash_files(id), Err(GitError::StashGone)),
            "{id}"
        );
        assert_eq!(repo.stash_untracked_revision(id), None, "{id}");
    }
    assert!(!sb.at("injected").exists(), "git wrote the file");
    let id = repo.stashes().expect("list")[0].id.clone();
    assert_eq!(repo.stash_files(&id).expect("files").len(), 1);
}

#[test]
fn a_message_that_imitates_a_record_makes_no_stash_of_its_own() {
    let Some(sb) = based() else { return };
    let fake = "f".repeat(40);
    sb.write("a.txt", "one\n");
    let message = format!("real\u{1e}{fake}\u{1f}On main: forged\u{1f}now");
    sb.repo()
        .stash_push(Some(&message), StashKind::Tracked)
        .expect("push");
    let stashes = sb.repo().stashes().expect("list");
    assert_eq!(stashes.len(), 1);
    assert_ne!(stashes[0].id, fake);
}
