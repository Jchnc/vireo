//! Tests of what can be done at a commit: checking it out, tagging it, picking it, reverting it
//! and resetting to it.

use crate::sandbox::Sandbox;
use crate::{GitError, PickOutcome, ResetMode};

/// `trunk` with three commits that each add a line to `f.txt`, and the id of each.
fn three_commits() -> Option<(Sandbox, [String; 3])> {
    let sb = Sandbox::new(true)?;
    let mut ids = Vec::new();
    for (at, text) in ["one\n", "one\ntwo\n", "one\ntwo\nthree\n"]
        .iter()
        .enumerate()
    {
        sb.commit_as(&[("f.txt", text)], &format!("Step {}", at + 1));
        ids.push(sb.git(&["rev-parse", "HEAD"]));
    }
    let ids: [String; 3] = ids.try_into().expect("three ids");
    Some((sb, ids))
}

fn head(sb: &Sandbox) -> String {
    sb.git(&["rev-parse", "HEAD"])
}

#[test]
fn checking_out_a_commit_detaches_head_there() {
    let Some((sb, ids)) = three_commits() else {
        return;
    };
    sb.repo().checkout_commit(&ids[0]).expect("checkout");
    assert_eq!(head(&sb), ids[0]);
    assert!(sb.repo().is_detached());
    assert_eq!(sb.read("f.txt"), "one\n");
}

#[test]
fn checking_out_refuses_local_changes_it_would_overwrite() {
    let Some((sb, ids)) = three_commits() else {
        return;
    };
    sb.write("f.txt", "edited\n");
    assert!(sb.repo().checkout_commit(&ids[0]).is_err());
    assert_eq!(head(&sb), ids[2]);
}

#[test]
fn a_tag_is_made_at_the_commit_and_names_are_checked() {
    let Some((sb, ids)) = three_commits() else {
        return;
    };
    let repo = sb.repo();
    repo.create_tag("v0.1", &ids[1]).expect("tag");
    assert_eq!(sb.git(&["rev-parse", "v0.1^{commit}"]), ids[1]);
    assert!(repo.create_tag("v0.1", &ids[0]).is_err(), "a tag exists");
    for bad in ["", "a b", "-x", "..", "x~1"] {
        assert!(
            matches!(
                repo.create_tag(bad, &ids[0]),
                Err(GitError::InvalidTagName(_))
            ),
            "{bad:?}"
        );
    }
}

#[test]
fn ids_that_look_like_options_are_refused() {
    let Some((sb, _)) = three_commits() else {
        return;
    };
    let repo = sb.repo();
    assert!(repo.checkout_commit("--help").is_err());
    assert!(repo.cherry_pick("-n").is_err());
    assert!(repo.revert_commit("--abort").is_err());
    assert!(repo.reset_to("--hard", ResetMode::Hard).is_err());
    assert!(repo.create_tag("t", "--all").is_err());
}

#[test]
fn a_commit_is_picked_onto_another_branch() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("a.txt", "a\n")], "Base");
    sb.git(&["switch", "-q", "-c", "feature"]);
    sb.commit_as(&[("b.txt", "b\n")], "Add b");
    let picked = head(&sb);
    sb.git(&["switch", "-q", "trunk"]);
    // With a parent of its own the pick is a different commit, whatever second it is made in.
    sb.commit_as(&[("c.txt", "c\n")], "Add c");

    let outcome = sb.repo().cherry_pick(&picked).expect("pick");
    assert_eq!(outcome, PickOutcome::Done);
    assert_eq!(sb.read("b.txt"), "b\n");
    assert_eq!(sb.git(&["log", "-1", "--format=%s"]), "Add b");
    assert_ne!(head(&sb), picked, "a new commit, not the same one");
}

#[test]
fn a_merge_is_picked_against_its_first_parent() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("a.txt", "a\n")], "Base");
    sb.git(&["switch", "-q", "-c", "other"]);
    sb.git(&["switch", "-q", "trunk"]);
    sb.git(&["switch", "-q", "-c", "feature"]);
    sb.commit_as(&[("b.txt", "b\n")], "Add b");
    sb.git(&["switch", "-q", "trunk"]);
    sb.commit_as(&[("c.txt", "c\n")], "Add c");
    sb.git(&["merge", "-q", "--no-ff", "-m", "Merge feature", "feature"]);
    let merge = head(&sb);
    sb.git(&["switch", "-q", "other"]);

    // Against its first parent the merge adds b.txt, and nothing else.
    assert_eq!(
        sb.repo().cherry_pick(&merge).expect("pick"),
        PickOutcome::Done
    );
    assert_eq!(sb.read("b.txt"), "b\n");
    assert!(!sb.at("c.txt").exists());
}

#[test]
fn a_pick_that_conflicts_waits_and_names_the_files() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("f.txt", "base\n")], "Base");
    sb.git(&["switch", "-q", "-c", "feature"]);
    sb.commit_as(&[("f.txt", "feature\n")], "Feature edit");
    let picked = head(&sb);
    sb.git(&["switch", "-q", "trunk"]);
    sb.commit_as(&[("f.txt", "trunk\n")], "Trunk edit");

    let outcome = sb.repo().cherry_pick(&picked).expect("pick");
    assert_eq!(outcome, PickOutcome::Conflicts(vec![sb.at("f.txt")]));
    assert!(sb.read("f.txt").contains("<<<<<<<"));
    assert!(sb.at(".git/CHERRY_PICK_HEAD").exists());
}

#[test]
fn a_pick_that_changes_nothing_is_an_error_and_leaves_nothing_waiting() {
    let Some((sb, ids)) = three_commits() else {
        return;
    };
    // The change is in already.
    let result = sb.repo().cherry_pick(&ids[2]);
    assert!(result.is_err());
    assert!(!sb.at(".git/CHERRY_PICK_HEAD").exists());
    assert_eq!(head(&sb), ids[2]);
}

#[test]
fn a_revert_commits_the_opposite_change() {
    let Some((sb, ids)) = three_commits() else {
        return;
    };
    let outcome = sb.repo().revert_commit(&ids[2]).expect("revert");
    assert_eq!(outcome, PickOutcome::Done);
    assert_eq!(sb.read("f.txt"), "one\ntwo\n");
    assert!(sb.git(&["log", "-1", "--format=%s"]).starts_with("Revert"));
}

#[test]
fn a_revert_that_conflicts_waits_and_names_the_files() {
    let Some((sb, ids)) = three_commits() else {
        return;
    };
    // The second step cannot be undone under the third, which builds on it.
    let outcome = sb.repo().revert_commit(&ids[1]).expect("revert");
    assert_eq!(outcome, PickOutcome::Conflicts(vec![sb.at("f.txt")]));
    assert!(sb.at(".git/REVERT_HEAD").exists());
}

/// What `git status --porcelain` says, to see where a reset left the index and the files.
fn status(sb: &Sandbox) -> String {
    sb.git(&["status", "--porcelain"])
}

#[test]
fn a_soft_reset_keeps_the_changes_staged() {
    let Some((sb, ids)) = three_commits() else {
        return;
    };
    sb.repo().reset_to(&ids[0], ResetMode::Soft).expect("reset");
    assert_eq!(head(&sb), ids[0]);
    assert_eq!(status(&sb), "M  f.txt");
    assert_eq!(sb.read("f.txt"), "one\ntwo\nthree\n");
}

#[test]
fn a_mixed_reset_keeps_the_changes_unstaged() {
    let Some((sb, ids)) = three_commits() else {
        return;
    };
    sb.repo()
        .reset_to(&ids[0], ResetMode::Mixed)
        .expect("reset");
    assert_eq!(head(&sb), ids[0]);
    assert_eq!(status(&sb), "M f.txt");
    assert_eq!(sb.read("f.txt"), "one\ntwo\nthree\n");
}

#[test]
fn a_hard_reset_puts_the_files_back() {
    let Some((sb, ids)) = three_commits() else {
        return;
    };
    sb.write("f.txt", "local edit\n");
    sb.repo().reset_to(&ids[0], ResetMode::Hard).expect("reset");
    assert_eq!(head(&sb), ids[0]);
    assert_eq!(status(&sb), "");
    assert_eq!(sb.read("f.txt"), "one\n");
}

#[test]
fn a_commit_that_does_not_exist_cannot_be_reset_to() {
    let Some((sb, _)) = three_commits() else {
        return;
    };
    let nowhere = "1".repeat(40);
    assert!(sb.repo().reset_to(&nowhere, ResetMode::Hard).is_err());
    assert!(sb.repo().checkout_commit(&nowhere).is_err());
}
