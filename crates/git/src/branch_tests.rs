//! Tests of listing and switching branches against throwaway repositories.

use crate::sandbox::{Sandbox, run_in};
use crate::{BranchKind, GitError};

#[test]
fn branches_list_tracking_counts_and_remote_branches() {
    let Some(sb) = Sandbox::with_remote() else {
        return;
    };
    sb.commit_as(&[("a.txt", "one\n")], "First");
    sb.git(&["push", "-q", "-u", "origin", "trunk"]);
    sb.git(&["branch", "side"]);
    sb.commit_as(&[("a.txt", "two\n")], "Second: ahead of origin");

    let branches = sb.repo().branches().expect("branches");
    let names: Vec<_> = branches.iter().map(|b| b.name.as_str()).collect();
    assert!(
        names.contains(&"trunk") && names.contains(&"side"),
        "{names:?}"
    );
    assert!(names.contains(&"origin/trunk"), "{names:?}");
    assert!(
        !names.iter().any(|name| name.ends_with("HEAD")),
        "{names:?}"
    );

    let trunk = branches.iter().find(|b| b.name == "trunk").expect("trunk");
    assert!(trunk.current && trunk.kind == BranchKind::Local);
    assert_eq!(trunk.upstream.as_deref(), Some("origin/trunk"));
    assert_eq!((trunk.ahead, trunk.behind), (1, 0));
    assert_eq!(trunk.subject, "Second: ahead of origin");
    assert!(!trunk.id.is_empty() && !trunk.date.is_empty());

    let side = branches.iter().find(|b| b.name == "side").expect("side");
    assert!(!side.current);
    assert_eq!(side.upstream, None);
    assert_eq!(side.subject, "First");

    let remote = branches
        .iter()
        .find(|b| b.name == "origin/trunk")
        .expect("remote");
    assert_eq!(remote.kind, BranchKind::Remote);
    assert_eq!(remote.local_name(), "trunk");
}

#[test]
fn creating_and_switching_branches() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("a.txt", "one\n")], "First");

    sb.repo().create_branch("feature", None).expect("create");
    assert_eq!(sb.repo().branch().as_deref(), Some("feature"));
    sb.commit_as(&[("a.txt", "feature\n")], "On feature");

    sb.repo().switch_branch("trunk").expect("switch");
    assert_eq!(sb.repo().branch().as_deref(), Some("trunk"));
    assert_eq!(sb.read("a.txt"), "one\n");

    sb.repo()
        .create_branch("from-feature", Some("feature"))
        .expect("create from");
    assert_eq!(sb.read("a.txt"), "feature\n");
}

#[test]
fn bad_branch_names_are_refused_before_git_sees_them() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(&[("a.txt", "one\n")]);
    for name in ["", "  ", "-d", "a b", "x..y", "bad~name", "trailing."] {
        let err = sb.repo().create_branch(name, None).expect_err(name);
        assert!(
            matches!(err, GitError::InvalidBranchName(_)),
            "{name}: {err}"
        );
    }
    let err = sb.repo().switch_branch("--detach").expect_err("option");
    assert!(matches!(err, GitError::InvalidBranchName(_)));
    assert_eq!(sb.repo().branch().as_deref(), Some("trunk"));
}

#[test]
fn switching_with_conflicting_changes_reports_gits_message() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("a.txt", "one\n")], "First");
    sb.git(&["switch", "-q", "-c", "other"]);
    sb.commit_as(&[("a.txt", "other\n")], "Other");
    sb.git(&["switch", "-q", "trunk"]);
    sb.write("a.txt", "dirty\n");

    let err = sb.repo().switch_branch("other").expect_err("conflict");
    assert!(
        err.detail().contains("would be overwritten"),
        "{}",
        err.detail()
    );
    assert_eq!(sb.repo().branch().as_deref(), Some("trunk"));
    assert_eq!(sb.read("a.txt"), "dirty\n");
}

#[test]
fn a_remote_branch_becomes_a_tracking_local_branch() {
    let Some(sb) = Sandbox::with_remote() else {
        return;
    };
    sb.commit_as(&[("a.txt", "one\n")], "First");
    sb.git(&["push", "-q", "-u", "origin", "trunk"]);
    let other = sb.clone_of_remote();
    run_in(&other, &["switch", "-q", "-c", "feature/x"]);
    std::fs::write(other.join("x.txt"), "x\n").expect("write");
    run_in(&other, &["add", "-A"]);
    run_in(&other, &["commit", "-q", "-m", "Add x"]);
    run_in(&other, &["push", "-q", "origin", "feature/x"]);
    sb.git(&["fetch", "-q"]);

    sb.repo()
        .switch_remote_branch("origin/feature/x")
        .expect("switch");
    assert_eq!(sb.repo().branch().as_deref(), Some("feature/x"));
    assert_eq!(sb.read("x.txt"), "x\n");
    let tracked = sb
        .repo()
        .branches()
        .expect("branches")
        .into_iter()
        .find(|b| b.name == "feature/x")
        .expect("local branch");
    assert_eq!(tracked.upstream.as_deref(), Some("origin/feature/x"));

    // With the local branch already there, choosing the remote one just switches to it.
    sb.repo().switch_branch("trunk").expect("back");
    sb.repo()
        .switch_remote_branch("origin/feature/x")
        .expect("again");
    assert_eq!(sb.repo().branch().as_deref(), Some("feature/x"));
}

#[test]
fn a_new_branch_from_a_remote_branch_tracks_it() {
    let Some(sb) = Sandbox::with_remote() else {
        return;
    };
    sb.commit_as(&[("a.txt", "one\n")], "First");
    sb.git(&["push", "-q", "-u", "origin", "trunk"]);
    sb.repo()
        .create_branch("mine", Some("origin/trunk"))
        .expect("create");
    let mine = sb
        .repo()
        .branches()
        .expect("branches")
        .into_iter()
        .find(|b| b.name == "mine")
        .expect("mine");
    assert_eq!(mine.upstream.as_deref(), Some("origin/trunk"));
}

#[test]
fn a_start_point_that_is_an_option_is_not_taken_for_one() {
    let Some(sb) = Sandbox::with_remote() else {
        return;
    };
    sb.commit_as(&[("a.txt", "one\n")], "First");
    sb.write("a.txt", "local change\n");
    let repo = sb.repo();
    assert!(
        repo.create_branch("topic", Some("--discard-changes"))
            .is_err()
    );
    assert!(repo.switch_remote_branch("--discard-changes").is_err());
    assert_eq!(sb.read("a.txt"), "local change\n");
    assert_eq!(repo.branch().as_deref(), Some("trunk"));
}
