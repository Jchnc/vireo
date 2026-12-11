//! Tests of blaming a file in a real repository.

use crate::GitError;
use crate::sandbox::Sandbox;

/// A file whose second line was rewritten by a later commit.
fn two_commits() -> Option<Sandbox> {
    let sb = Sandbox::new(true)?;
    sb.commit_as(&[("dir/a b.txt", "one\ntwo\nthree\n")], "Add the file");
    sb.commit_as(
        &[("dir/a b.txt", "one\nTWO\nthree\n")],
        "Shout the middle line",
    );
    Some(sb)
}

#[test]
fn every_line_names_the_commit_that_wrote_it() {
    let Some(sb) = two_commits() else { return };
    let repo = sb.repo();
    let blame = repo.blame(&sb.at("dir/a b.txt"), None).expect("blame");
    assert_eq!(blame.lines.len(), 3);
    let summaries: Vec<_> = (0..3)
        .map(|row| blame.commit_of(row).expect("commit").summary.as_str())
        .collect();
    assert_eq!(
        summaries,
        ["Add the file", "Shout the middle line", "Add the file"]
    );
    let middle = blame.commit_of(1).expect("middle");
    assert_eq!(middle.id, sb.git(&["rev-parse", "HEAD"]));
    assert_eq!(middle.author, "Test");
    assert_eq!(middle.email, "test@example.com");
    assert_eq!(middle.path, "dir/a b.txt");
    assert!(middle.by_user);
    assert!(!middle.is_uncommitted());
    assert!(middle.time > 0);
}

#[test]
fn unsaved_text_is_blamed_as_uncommitted() {
    let Some(sb) = two_commits() else { return };
    let repo = sb.repo();
    let text = b"one\nTWO\nnew line\nthree\n";
    let blame = repo
        .blame(&sb.at("dir/a b.txt"), Some(text))
        .expect("blame");
    assert_eq!(blame.lines.len(), 4);
    assert!(blame.commit_of(2).expect("new").is_uncommitted());
    assert_eq!(
        blame.commit_of(3).expect("last").summary,
        "Add the file",
        "lines below an insertion keep their commit"
    );
}

#[test]
fn files_git_does_not_know_cannot_be_blamed() {
    let Some(sb) = two_commits() else { return };
    sb.write("new.txt", "x\n");
    assert!(matches!(
        sb.repo().blame(&sb.at("new.txt"), None),
        Err(GitError::Command { .. })
    ));
}

#[test]
fn a_commit_is_described_in_full() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(
        &[("a.txt", "x\n")],
        "Subject line\n\nBody paragraph.\nSecond line.",
    );
    let repo = sb.repo();
    let id = sb.git(&["rev-parse", "HEAD"]);
    let details = repo.commit_details(&id).expect("details");
    assert_eq!(
        details.message,
        "Subject line\n\nBody paragraph.\nSecond line."
    );
    assert_eq!(
        details.date.len(),
        "2024-05-17 14:03".len(),
        "{}",
        details.date
    );
    assert_eq!(repo.head_id().as_deref(), Some(id.as_str()));
    assert!(repo.commit_details("nonexistent").is_err());
}

#[test]
fn head_has_no_id_before_the_first_commit() {
    let Some(sb) = Sandbox::new(true) else { return };
    assert_eq!(sb.repo().head_id(), None);
}

#[test]
fn a_text_converter_the_repository_names_is_not_run() {
    let Some(sb) = two_commits() else { return };
    sb.git(&["config", "diff.mark.textconv", "touch textconv-ran && cat"]);
    sb.write(".gitattributes", "*.txt diff=mark\n");
    let blame = sb.repo().blame(&sb.at("dir/a b.txt"), None).expect("blame");
    assert_eq!(blame.lines.len(), 3);
    assert!(!sb.at("textconv-ran").exists(), "the converter ran");
}
