//! Tests of a commit's details and of the changes between a commit and the working tree.

use crate::FileChange;
use crate::sandbox::Sandbox;

const BODY: &str = "a long enough body\nso that rename detection\nfinds it again\nline four\n";

#[test]
fn a_root_commit_lists_every_file_it_has() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("b.txt", "b\n"), ("dir/a.txt", "a\n")], "First");
    let info = sb.repo().commit_info("HEAD").expect("info");
    assert_eq!(info.parents, Vec::<String>::new());
    assert!(!info.is_merge());
    assert_eq!(info.message, "First");
    let files: Vec<_> = info.files.iter().map(|c| (&c.path, &c.kind)).collect();
    assert_eq!(
        files,
        [
            (&sb.at("b.txt"), &FileChange::Added),
            (&sb.at("dir/a.txt"), &FileChange::Added)
        ]
    );
}

#[test]
fn the_files_show_what_the_commit_did_to_each() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(
        &[("old.txt", BODY), ("edit.txt", "x\n"), ("gone.txt", "y\n")],
        "Base",
    );
    sb.git(&["mv", "old.txt", "new.txt"]);
    sb.write("edit.txt", "x2\n");
    sb.write("added.txt", "z\n");
    sb.git(&["rm", "-q", "gone.txt"]);
    sb.git(&["add", "-A"]);
    sb.git(&["commit", "-q", "-m", "Change everything"]);

    let info = sb.repo().commit_info("HEAD").expect("info");
    let files: Vec<_> = info
        .files
        .iter()
        .map(|c| (c.path.clone(), c.kind.clone()))
        .collect();
    assert_eq!(
        files,
        [
            (sb.at("added.txt"), FileChange::Added),
            (sb.at("edit.txt"), FileChange::Modified),
            (sb.at("gone.txt"), FileChange::Deleted),
            (
                sb.at("new.txt"),
                FileChange::Renamed {
                    from: sb.at("old.txt")
                }
            ),
        ]
    );
}

#[test]
fn a_merge_lists_what_it_brought_in_against_its_first_parent() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("base.txt", "base\n")], "Base");
    sb.git(&["switch", "-q", "-c", "feature"]);
    sb.commit_as(&[("feature.txt", "f\n")], "Feature");
    sb.git(&["switch", "-q", "trunk"]);
    sb.commit_as(&[("trunk.txt", "t\n")], "Trunk");
    sb.git(&["merge", "-q", "--no-ff", "-m", "Merge feature", "feature"]);

    let info = sb.repo().commit_info("HEAD").expect("info");
    assert!(info.is_merge());
    assert_eq!(info.parents.len(), 2);
    let paths: Vec<_> = info.files.iter().map(|c| c.path.clone()).collect();
    assert_eq!(paths, [sb.at("feature.txt")]);
}

#[test]
fn the_message_and_both_people_are_there() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.write("a.txt", "a\n");
    sb.git(&["add", "-A"]);
    sb.git(&[
        "commit",
        "-q",
        "-m",
        "Subject line",
        "-m",
        "The body, which\nruns over lines.",
        "--author=Ada Lovelace <ada@example.com>",
        "--date=2020-01-02T03:04:05+0000",
    ]);
    let info = sb.repo().commit_info("HEAD").expect("info");
    assert_eq!(
        info.message,
        "Subject line\n\nThe body, which\nruns over lines."
    );
    assert_eq!(info.author.name, "Ada Lovelace");
    assert_eq!(info.author.email, "ada@example.com");
    assert_eq!(info.author.time, 1_577_934_245);
    assert_eq!(info.author.date.len(), "2020-01-02 03:04".len());
    assert!(info.committer.date.starts_with('2'));
    assert_eq!(info.committer.name, "Test");
    assert_eq!(info.committer.email, "test@example.com");
    assert!(info.committer.time > info.author.time);
    assert_eq!(info.id, sb.git(&["rev-parse", "HEAD"]));
}

#[test]
fn an_unknown_commit_is_an_error() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("a.txt", "a\n")], "First");
    assert!(sb.repo().commit_info(&"1".repeat(40)).is_err());
    assert!(sb.repo().changes_since(&"1".repeat(40)).is_err());
}

#[test]
fn the_working_tree_is_compared_with_a_commit() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("keep.txt", "k\n"), ("edit.txt", "1\n")], "First");
    let first = sb.git(&["rev-parse", "HEAD"]);
    sb.commit_as(&[("edit.txt", "2\n"), ("later.txt", "l\n")], "Second");
    sb.write("edit.txt", "3\n");
    sb.write("untracked.txt", "u\n");

    let files: Vec<_> = sb
        .repo()
        .changes_since(&first)
        .expect("changes")
        .into_iter()
        .map(|c| (c.path, c.kind))
        .collect();
    // From the first commit to now: one file edited, one added since; untracked ones are not
    // known to git.
    assert_eq!(
        files,
        [
            (sb.at("edit.txt"), FileChange::Modified),
            (sb.at("later.txt"), FileChange::Added),
        ]
    );
}

#[test]
fn a_revision_that_is_an_option_is_never_given_to_git() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("a.txt", "a\n")], "First");
    let repo = sb.repo();
    assert!(repo.commit_info("--output=injected").is_err());
    assert!(repo.changes_since("--output=injected").is_err());
    assert!(repo.commit_details("--output=injected").is_err());
    assert!(repo.revision_text("--output=injected", "a.txt").is_err());
    assert!(!sb.at("injected").exists(), "git wrote the file");
}
