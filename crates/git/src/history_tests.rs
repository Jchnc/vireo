//! Tests of a file's history and of reading it at past revisions.

use std::path::PathBuf;

use crate::GitError;
use crate::sandbox::Sandbox;

const BODY: &str = "a long enough body\nso that rename detection\nfinds it again\nline four\n";

/// A file created, edited, renamed into a folder and edited again, with an unrelated commit
/// between. The newest commit comes last.
fn renamed_file() -> Option<Sandbox> {
    let sb = Sandbox::new(true)?;
    sb.commit_as(&[("old.txt", BODY)], "Add the file");
    sb.commit_as(&[("other.txt", "x\n")], "Unrelated");
    sb.commit_as(&[("old.txt", &format!("{BODY}five\n"))], "Edit: add a line");
    std::fs::create_dir_all(sb.at("docs")).expect("docs");
    sb.git(&["mv", "old.txt", "docs/new name.txt"]);
    sb.git(&["commit", "-q", "-m", "Rename into docs"]);
    sb.commit_as(
        &[("docs/new name.txt", &format!("{BODY}six\n"))],
        "Edit again",
    );
    Some(sb)
}

#[test]
fn history_follows_a_file_through_a_rename() {
    let Some(sb) = renamed_file() else { return };
    let commits = sb
        .repo()
        .file_history(&sb.at("docs/new name.txt"), 50)
        .expect("history");
    let summary: Vec<_> = commits
        .iter()
        .map(|c| {
            (
                c.subject.as_str(),
                c.path.as_str(),
                c.previous_path.as_str(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("Edit again", "docs/new name.txt", "docs/new name.txt"),
            ("Rename into docs", "docs/new name.txt", "old.txt"),
            ("Edit: add a line", "old.txt", "old.txt"),
            ("Add the file", "old.txt", "old.txt"),
        ]
    );
    let newest = &commits[0];
    assert_eq!(newest.id, sb.git(&["rev-parse", "HEAD"]));
    assert!(newest.id.starts_with(&newest.short_id));
    assert_eq!(newest.author, "Test");
    assert_ne!(newest.date, "");
}

#[test]
fn the_limit_caps_the_list() {
    let Some(sb) = renamed_file() else { return };
    let commits = sb
        .repo()
        .file_history(&sb.at("docs/new name.txt"), 2)
        .expect("history");
    assert_eq!(commits.len(), 2);
}

#[test]
fn unknown_files_have_no_history_and_outside_paths_are_errors() {
    let Some(sb) = renamed_file() else { return };
    let repo = sb.repo();
    assert_eq!(
        repo.file_history(&sb.at("missing.txt"), 10).expect("ok"),
        []
    );
    let outside = PathBuf::from(if cfg!(windows) {
        "C:\\elsewhere\\a.txt"
    } else {
        "/elsewhere/a.txt"
    });
    assert!(matches!(
        repo.file_history(&outside, 10),
        Err(GitError::OutsideRepository(_))
    ));
}

#[test]
fn non_ascii_paths_come_back_unescaped() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("dossier/déjà vu.txt", "x\n")], "Add");
    sb.commit_as(&[("dossier/déjà vu.txt", "y\n")], "Edit");
    let commits = sb
        .repo()
        .file_history(&sb.at("dossier/déjà vu.txt"), 10)
        .expect("history");
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0].path, "dossier/déjà vu.txt");
    assert_eq!(commits[1].path, "dossier/déjà vu.txt");
}

#[test]
fn revisions_give_the_text_before_and_after_a_commit() {
    let Some(sb) = renamed_file() else { return };
    let repo = sb.repo();
    let commits = repo
        .file_history(&sb.at("docs/new name.txt"), 50)
        .expect("history");
    let edit = &commits[2];
    assert_eq!(
        repo.revision_text(&edit.id, &edit.path).expect("after"),
        Some(format!("{BODY}five\n"))
    );
    assert_eq!(
        repo.revision_text(&format!("{}^", edit.id), &edit.previous_path)
            .expect("before"),
        Some(BODY.to_owned())
    );
    // Across the rename, the old name holds the text before it.
    let rename = &commits[1];
    assert_eq!(
        repo.revision_text(&format!("{}^", rename.id), &rename.previous_path)
            .expect("before rename"),
        Some(format!("{BODY}five\n"))
    );
    assert_eq!(
        repo.revision_text(&rename.id, &rename.path)
            .expect("after rename"),
        Some(format!("{BODY}five\n"))
    );
}

#[test]
fn a_missing_side_is_none() {
    let Some(sb) = renamed_file() else { return };
    let repo = sb.repo();
    let commits = repo
        .file_history(&sb.at("docs/new name.txt"), 50)
        .expect("history");
    let root = commits.last().expect("root commit");
    // The first commit has no parent, and the file did not exist under its new name yet.
    assert_eq!(
        repo.revision_text(&format!("{}^", root.id), &root.previous_path)
            .expect("no parent"),
        None
    );
    assert_eq!(
        repo.revision_text(&root.id, "docs/new name.txt")
            .expect("absent"),
        None
    );
}

#[test]
fn line_endings_are_normalised_and_binary_is_refused() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("a.txt", "one\r\ntwo\r\n")], "Windows");
    std::fs::write(sb.at("b.bin"), [0_u8, 1, 2, 0]).expect("write");
    sb.git(&["add", "-A"]);
    sb.git(&["commit", "-q", "-m", "Binary"]);
    let repo = sb.repo();
    assert_eq!(
        repo.revision_text("HEAD", "a.txt").expect("text"),
        Some("one\ntwo\n".to_owned())
    );
    assert_eq!(repo.revision_text("HEAD", "b.bin").expect("binary"), None);
}

#[test]
fn a_subject_that_imitates_a_record_makes_no_commit_of_its_own() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("a.txt", "a\n")], "Base");
    let fake = "f".repeat(40);
    let subject = format!("Real\u{1e}{fake}\u{1f}fffffff\u{1f}Eve\u{1f}now\u{1f}Forged");
    sb.commit_as(&[("a.txt", "b\n")], &subject);
    let commits = sb
        .repo()
        .file_history(&sb.at("a.txt"), 10)
        .expect("history");
    assert_eq!(commits.len(), 2);
    assert!(commits.iter().all(|commit| commit.id != fake));
}
