//! Tests of fetching, pulling and pushing against a bare repository next to the working tree.

use std::path::Path;

use crate::GitError;
use crate::sandbox::{Sandbox, run_in};

/// A repository with one commit on `trunk` pushed to its remote.
fn published() -> Option<Sandbox> {
    let sb = Sandbox::with_remote()?;
    sb.commit_as(&[("a.txt", "one\n")], "First");
    sb.git(&["push", "-q", "-u", "origin", "trunk"]);
    Some(sb)
}

/// Commits `content` to `rela` in `checkout` and pushes it.
fn push_from(checkout: &Path, rela: &str, content: &str) {
    std::fs::write(checkout.join(rela), content).expect("write");
    run_in(checkout, &["add", "-A"]);
    run_in(checkout, &["commit", "-q", "-m", "Elsewhere"]);
    run_in(checkout, &["push", "-q", "origin", "trunk"]);
}

#[test]
fn publishing_gives_a_branch_its_upstream() {
    let Some(sb) = Sandbox::with_remote() else {
        return;
    };
    sb.commit_as(&[("a.txt", "one\n")], "First");

    let before = sb.repo().sync_status();
    assert_eq!(before.branch.as_deref(), Some("trunk"));
    assert!(before.has_remote);
    assert_eq!(before.upstream, None);
    assert!(matches!(
        sb.repo().push().expect_err("no upstream"),
        GitError::NoUpstream(branch) if branch == "trunk"
    ));

    assert_eq!(sb.repo().publish().expect("publish"), "origin");
    let after = sb.repo().sync_status();
    assert_eq!(after.upstream.as_deref(), Some("origin/trunk"));
    assert_eq!((after.ahead, after.behind), (0, 0));
    let pushed = run_in(&sb.remote_dir(), &["rev-parse", "trunk"]);
    assert_eq!(pushed, sb.git(&["rev-parse", "HEAD"]));
}

#[test]
fn pushing_sends_new_commits() {
    let Some(sb) = published() else { return };
    sb.commit_as(&[("a.txt", "two\n")], "Second");
    assert_eq!(sb.repo().sync_status().ahead, 1);

    sb.repo().push().expect("push");
    assert_eq!(sb.repo().sync_status().ahead, 0);
    assert_eq!(
        run_in(&sb.remote_dir(), &["rev-parse", "trunk"]),
        sb.git(&["rev-parse", "HEAD"])
    );
}

#[test]
fn fetching_counts_commits_to_pull_and_pulling_applies_them() {
    let Some(sb) = published() else { return };
    let other = sb.clone_of_remote();
    push_from(&other, "b.txt", "from elsewhere\n");
    assert_eq!(sb.repo().sync_status().behind, 0, "not fetched yet");

    sb.repo().fetch().expect("fetch");
    let status = sb.repo().sync_status();
    assert_eq!((status.ahead, status.behind), (0, 1));
    assert!(!sb.at("b.txt").exists(), "fetch leaves the tree alone");

    sb.repo().pull().expect("pull");
    assert_eq!(sb.read("b.txt"), "from elsewhere\n");
    assert_eq!(sb.repo().sync_status().behind, 0);
}

#[test]
fn diverged_branches_are_merged() {
    let Some(sb) = published() else { return };
    let other = sb.clone_of_remote();
    push_from(&other, "b.txt", "from elsewhere\n");
    sb.commit_as(&[("c.txt", "mine\n")], "Mine");

    sb.repo().sync().expect("sync");
    assert_eq!(sb.read("b.txt"), "from elsewhere\n");
    assert_eq!(sb.read("c.txt"), "mine\n");
    let status = sb.repo().sync_status();
    assert_eq!((status.ahead, status.behind), (0, 0), "merged and pushed");
    assert_eq!(
        run_in(&sb.remote_dir(), &["rev-parse", "trunk"]),
        sb.git(&["rev-parse", "HEAD"])
    );
}

#[test]
fn conflicting_pulls_are_reported_and_left_for_resolving() {
    let Some(sb) = published() else { return };
    let other = sb.clone_of_remote();
    push_from(&other, "a.txt", "theirs\n");
    sb.commit_as(&[("a.txt", "mine\n")], "Mine");

    let err = sb.repo().pull().expect_err("conflict");
    assert!(matches!(err, GitError::MergeConflict(_)), "{err:?}");
    assert_eq!(sb.repo().changes().expect("changes").conflicted.len(), 1);
}

#[test]
fn without_a_remote_nothing_is_attempted() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(&[("a.txt", "one\n")]);
    assert!(!sb.repo().sync_status().has_remote);
    for result in [sb.repo().fetch(), sb.repo().pull(), sb.repo().push()] {
        assert!(matches!(result, Err(GitError::NoRemote)), "{result:?}");
    }
    assert!(matches!(sb.repo().publish(), Err(GitError::NoRemote)));
}

#[test]
fn a_detached_head_cannot_be_pushed() {
    let Some(sb) = published() else { return };
    sb.git(&["switch", "-q", "--detach"]);
    assert_eq!(sb.repo().sync_status().branch, None);
    assert!(matches!(sb.repo().push(), Err(GitError::DetachedHead)));
    assert!(matches!(sb.repo().publish(), Err(GitError::DetachedHead)));
}

#[test]
fn an_unreachable_remote_reports_gits_message() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(&[("a.txt", "one\n")]);
    sb.git(&["remote", "add", "origin", "http://127.0.0.1:9/none.git"]);
    let err = sb.repo().fetch().expect_err("unreachable");
    assert!(matches!(err, GitError::Command { .. }), "{err:?}");
    assert_ne!(err.detail(), "");
}

#[test]
fn a_remote_named_like_an_option_is_not_a_remote() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("a.txt", "one\n")], "First");
    sb.git(&["config", "remote.--upload-pack=touch injected.url", "."]);
    let repo = sb.repo();
    assert_eq!(repo.remotes(), Vec::<String>::new());
    assert!(!repo.sync_status().has_remote);
    assert!(matches!(repo.fetch(), Err(GitError::NoRemote)));
    assert!(matches!(repo.publish(), Err(GitError::NoRemote)));
    assert!(!sb.at("injected").exists(), "git ran the option");
}

#[test]
fn a_branch_named_like_an_option_is_not_published() {
    let Some(sb) = Sandbox::with_remote() else {
        return;
    };
    sb.commit_as(&[("a.txt", "one\n")], "First");
    sb.git(&["symbolic-ref", "HEAD", "refs/heads/--receive-pack=touch"]);
    assert!(sb.repo().publish().is_err());
    assert!(!sb.at("touch").exists());
}
