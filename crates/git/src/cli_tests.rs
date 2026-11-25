//! Tests of the operations that run the `git` executable. Each one builds a throwaway repository
//! with that executable and skips itself when it is not installed.

// `is_empty()` reads better than comparing against an empty array in these assertions.
#![allow(clippy::assert_is_empty)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::cli;
use crate::sandbox::Sandbox;
use crate::{Change, Changes, FileChange, GitError, Repository};

impl Sandbox {
    fn changes(&self) -> Changes {
        self.repo().changes().expect("changes")
    }
}

fn change(sb: &Sandbox, rela: &str, kind: FileChange) -> Change {
    Change {
        path: sb.at(rela),
        kind,
    }
}

const BASE: &[(&str, &str)] = &[
    ("a.txt", "alpha\n"),
    ("b.txt", "bravo\n"),
    (
        "old.txt",
        "a long enough body\nso that rename detection\nfinds it again\nline four\nline five\n",
    ),
    ("keep.txt", "keep\n"),
];

#[test]
fn changes_report_every_kind() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    assert!(sb.changes().is_empty());

    sb.write("a.txt", "alpha changed\n");
    std::fs::remove_file(sb.at("b.txt")).expect("remove");
    sb.git(&["mv", "old.txt", "new.txt"]);
    sb.write("added.txt", "added\n");
    sb.git(&["add", "added.txt"]);
    sb.write("untracked.txt", "u\n");

    let changes = sb.changes();
    assert_eq!(
        changes.staged,
        vec![
            change(&sb, "added.txt", FileChange::Added),
            change(
                &sb,
                "new.txt",
                FileChange::Renamed {
                    from: sb.at("old.txt")
                }
            ),
        ]
    );
    assert_eq!(
        changes.unstaged,
        vec![
            change(&sb, "a.txt", FileChange::Modified),
            change(&sb, "b.txt", FileChange::Deleted),
            change(&sb, "untracked.txt", FileChange::Untracked),
        ]
    );
    assert!(changes.conflicted.is_empty());
}

#[test]
fn one_file_can_be_staged_and_unstaged() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.write("a.txt", "one\n");
    sb.git(&["add", "a.txt"]);
    sb.write("a.txt", "two\n");

    let changes = sb.changes();
    assert_eq!(
        changes.staged,
        vec![change(&sb, "a.txt", FileChange::Modified)]
    );
    assert_eq!(
        changes.unstaged,
        vec![change(&sb, "a.txt", FileChange::Modified)]
    );
}

#[test]
fn spaces_and_non_ascii_survive_the_round_trip() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    let rela = "dir with space/naïve ファイル.txt";
    sb.write(rela, "x\n");
    assert_eq!(
        sb.changes().unstaged,
        vec![change(&sb, rela, FileChange::Untracked)]
    );
    sb.repo().stage(&[sb.at(rela)]).expect("stage");
    assert_eq!(
        sb.changes().staged,
        vec![change(&sb, rela, FileChange::Added)]
    );
}

#[test]
fn glob_characters_in_names_are_literal() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.write("star[1].txt", "s\n");
    sb.write("other.txt", "o\n");
    sb.repo().stage(&[sb.at("star[1].txt")]).expect("stage");
    assert_eq!(
        sb.changes().staged,
        vec![change(&sb, "star[1].txt", FileChange::Added)]
    );
    sb.repo().unstage(&[sb.at("star[1].txt")]).expect("unstage");
    assert!(sb.changes().staged.is_empty());
}

#[test]
fn stage_and_unstage_individual_files() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.write("a.txt", "changed\n");
    std::fs::remove_file(sb.at("b.txt")).expect("remove");
    sb.write("new.txt", "n\n");

    sb.repo()
        .stage(&[sb.at("a.txt"), sb.at("b.txt"), sb.at("new.txt")])
        .expect("stage");
    let changes = sb.changes();
    assert_eq!(
        changes.staged,
        vec![
            change(&sb, "a.txt", FileChange::Modified),
            change(&sb, "b.txt", FileChange::Deleted),
            change(&sb, "new.txt", FileChange::Added),
        ]
    );
    assert!(changes.unstaged.is_empty());

    sb.repo()
        .unstage(&[sb.at("a.txt"), sb.at("new.txt")])
        .expect("unstage");
    let changes = sb.changes();
    assert_eq!(
        changes.staged,
        vec![change(&sb, "b.txt", FileChange::Deleted)]
    );
    assert_eq!(
        changes.unstaged,
        vec![
            change(&sb, "a.txt", FileChange::Modified),
            change(&sb, "new.txt", FileChange::Untracked),
        ]
    );
    assert_eq!(sb.read("a.txt"), "changed\n", "unstaging keeps the file");
    sb.repo().stage(&[]).expect("empty list is a no-op");
}

#[test]
fn stage_all_and_unstage_all() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.write(".gitignore", "*.log\n");
    sb.write("a.txt", "changed\n");
    sb.write("n.txt", "n\n");
    sb.write("noise.log", "ignored\n");

    sb.repo().stage_all().expect("stage_all");
    let changes = sb.changes();
    assert_eq!(
        changes.staged,
        vec![
            change(&sb, ".gitignore", FileChange::Added),
            change(&sb, "a.txt", FileChange::Modified),
            change(&sb, "n.txt", FileChange::Added),
        ]
    );
    assert!(changes.unstaged.is_empty(), "ignored files stay out");

    sb.repo().unstage_all().expect("unstage_all");
    let changes = sb.changes();
    assert!(changes.staged.is_empty());
    assert_eq!(changes.unstaged.len(), 3);
}

#[test]
fn staging_works_before_the_first_commit() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.write("a.txt", "a\n");
    sb.write("b.txt", "b\n");
    assert!(sb.repo().head_commit().is_none());
    assert!(sb.repo().last_commit_message().is_none());

    sb.repo().stage(&[sb.at("a.txt")]).expect("stage");
    assert_eq!(
        sb.changes().staged,
        vec![change(&sb, "a.txt", FileChange::Added)]
    );
    sb.repo().unstage(&[sb.at("a.txt")]).expect("unstage");
    assert!(sb.changes().staged.is_empty());

    sb.repo().stage_all().expect("stage_all");
    assert_eq!(sb.changes().staged.len(), 2);
    sb.repo().unstage_all().expect("unstage_all");
    assert!(sb.changes().staged.is_empty());
    assert_eq!(sb.changes().unstaged.len(), 2);
}

#[test]
fn discard_restores_tracked_and_deletes_untracked() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.write(".gitignore", "*.log\n");
    sb.git(&["add", ".gitignore"]);
    sb.git(&["commit", "-q", "-m", "ignore"]);
    sb.write("a.txt", "changed\n");
    std::fs::remove_file(sb.at("b.txt")).expect("remove");
    sb.write("keep.txt", "staged edit\n");
    sb.git(&["add", "keep.txt"]);
    sb.write("sub/untracked.txt", "u\n");
    sb.write("sub/other.txt", "o\n");
    sb.write("noise.log", "ignored\n");

    sb.repo()
        .discard(&[
            sb.at("a.txt"),
            sb.at("b.txt"),
            sb.at("sub/untracked.txt"),
            sb.at("noise.log"),
            sb.at("keep.txt"),
        ])
        .expect("discard");

    assert_eq!(sb.read("a.txt"), "alpha\n");
    assert_eq!(sb.read("b.txt"), "bravo\n");
    assert!(!sb.at("sub/untracked.txt").exists());
    assert!(sb.at("sub/other.txt").exists(), "unlisted file survives");
    assert!(
        sb.at("noise.log").exists(),
        "ignored files are never touched"
    );
    assert_eq!(
        sb.read("keep.txt"),
        "staged edit\n",
        "staged edits are kept"
    );
    let changes = sb.changes();
    assert_eq!(
        changes.staged,
        vec![change(&sb, "keep.txt", FileChange::Modified)]
    );
    assert_eq!(
        changes.unstaged,
        vec![change(&sb, "sub/other.txt", FileChange::Untracked)]
    );

    sb.repo()
        .discard(&[sb.at("sub")])
        .expect("discard a folder");
    assert!(!sb.at("sub/other.txt").exists());
}

#[test]
fn commit_and_amend_keep_the_message_verbatim() {
    let Some(sb) = Sandbox::new(true) else { return };
    let message = "Fix \"quotes\" and 'ticks' — café 日本語\n\nBody with $HOME, %PATH%, `back`\n  indented line\n# not a comment";
    sb.write("a.txt", "a\n");
    sb.repo().stage_all().expect("stage");
    let id = sb.repo().commit(message, false).expect("commit");
    assert!(
        id.len() >= 7 && id.chars().all(|c| c.is_ascii_hexdigit()),
        "{id}"
    );
    assert_eq!(sb.repo().last_commit_message().as_deref(), Some(message));
    let head = sb.repo().head_commit().expect("summary");
    assert_eq!(head.id, id);
    assert_eq!(head.subject, "Fix \"quotes\" and 'ticks' — café 日本語");
    assert!(head.time > 1_600_000_000, "{}", head.time);
    assert!(sb.changes().is_empty());

    // Amending with a new message and one more staged file keeps a single commit.
    sb.write("b.txt", "b\n");
    sb.repo().stage_all().expect("stage");
    let amended = sb
        .repo()
        .commit("Reworded\n\nline two", true)
        .expect("amend");
    assert_ne!(amended, id);
    assert_eq!(
        sb.repo().last_commit_message().as_deref(),
        Some("Reworded\n\nline two")
    );
    assert_eq!(sb.git(&["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(sb.git(&["ls-files"]).lines().count(), 2);
}

#[test]
fn amend_can_reword_without_staged_changes() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.repo()
        .commit("only the words change", true)
        .expect("amend");
    assert_eq!(
        sb.repo().last_commit_message().as_deref(),
        Some("only the words change")
    );
}

#[test]
fn commit_failures_are_told_apart() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    assert!(matches!(
        sb.repo().commit("  \n\t", false),
        Err(GitError::EmptyMessage)
    ));
    match sb.repo().commit("nothing staged", false) {
        Err(GitError::NothingToCommit(line)) => {
            assert!(
                line.contains("nothing") || line.contains("no changes"),
                "{line}"
            );
        }
        other => panic!("unexpected {other:?}"),
    }

    let Some(sb) = Sandbox::new(false) else {
        return;
    };
    sb.write("a.txt", "a\n");
    sb.repo().stage_all().expect("stage");
    match sb.repo().commit("who am i", false) {
        Err(GitError::IdentityMissing(text)) => assert!(!text.is_empty()),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn a_failing_hook_is_reported_as_a_command_error() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.write("a.txt", "a\n");
    sb.repo().stage_all().expect("stage");
    let hook = sb.repo().workdir().join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho blocked by hook\nexit 1\n").expect("hook");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    match sb.repo().commit("try", false) {
        Err(GitError::Command { message, .. }) => assert!(message.contains("blocked by hook")),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn diff_shows_unstaged_and_staged_hunks() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.write("a.txt", "alpha\nsecond\n");
    let unstaged = sb.repo().diff(&sb.at("a.txt"), false).expect("diff");
    assert!(unstaged.contains("+second"), "{unstaged}");
    assert!(
        sb.repo()
            .diff(&sb.at("a.txt"), true)
            .expect("diff")
            .is_empty()
    );
    sb.repo().stage(&[sb.at("a.txt")]).expect("stage");
    assert!(
        sb.repo()
            .diff(&sb.at("a.txt"), true)
            .expect("diff")
            .contains("+second")
    );
    assert!(
        sb.repo()
            .diff(&sb.at("a.txt"), false)
            .expect("diff")
            .is_empty()
    );
}

#[test]
fn paths_outside_the_working_tree_are_rejected() {
    let Some(sb) = Sandbox::new(true) else { return };
    let outside = sb
        .repo()
        .workdir()
        .parent()
        .expect("parent")
        .join("elsewhere.txt");
    assert!(matches!(
        sb.repo().stage(std::slice::from_ref(&outside)),
        Err(GitError::OutsideRepository(_))
    ));
    assert!(matches!(
        sb.repo().stage(&[PathBuf::from("../up.txt")]),
        Err(GitError::OutsideRepository(_))
    ));
    assert!(matches!(
        sb.repo().discard(&[outside]),
        Err(GitError::OutsideRepository(_))
    ));
}

#[test]
fn commands_never_inherit_redirecting_variables() {
    let cmd = cli::command(Path::new("."), false);
    let envs: Vec<_> = cmd.get_envs().collect();
    for var in [
        "GIT_DIR",
        "GIT_INDEX_FILE",
        "GIT_WORK_TREE",
        "GIT_OBJECT_DIRECTORY",
    ] {
        assert!(
            envs.iter().any(|(k, v)| *k == var && v.is_none()),
            "{var} must be removed from the child"
        );
    }
    let value = |name: &str| {
        envs.iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.map(std::ffi::OsStr::to_os_string))
    };
    assert_eq!(
        value("GIT_TERMINAL_PROMPT"),
        Some(Some(OsString::from("0")))
    );
    assert_eq!(value("GIT_OPTIONAL_LOCKS"), None, "writes take locks");
    let read = cli::command(Path::new("."), true);
    assert!(
        read.get_envs()
            .any(|(k, v)| k == "GIT_OPTIONAL_LOCKS" && v.is_some_and(|v| v == "0"))
    );
}

#[test]
fn long_path_lists_are_split() {
    let items: Vec<OsString> = (0..2000)
        .map(|i| OsString::from(format!("{i:0>60}")))
        .collect();
    let groups = cli::chunks(&items);
    assert!(groups.len() > 1);
    assert_eq!(groups.iter().map(|g| g.len()).sum::<usize>(), items.len());
    assert!(cli::chunks(&[]).is_empty());
}

#[test]
fn index_text_reads_what_is_staged() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.write("a.txt", "staged\n");
    sb.repo().stage(&[sb.at("a.txt")]).expect("stage");
    sb.write("a.txt", "on disk\n");
    assert_eq!(
        sb.repo()
            .index_text(&sb.at("a.txt"))
            .expect("read")
            .as_deref(),
        Some("staged\n")
    );
    assert_eq!(sb.repo().index_text(&sb.at("new.txt")).expect("read"), None);
}

#[test]
fn a_staged_rename_is_compared_with_the_text_under_its_old_name() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.git(&["mv", "old.txt", "new.txt"]);
    let old = BASE[2].1;
    // HEAD has no `new.txt`, yet the gutter must not see every line as added.
    assert_eq!(sb.repo().head_text(&sb.at("new.txt")).expect("head"), None);
    assert_eq!(
        sb.repo()
            .base_text(&sb.at("new.txt"))
            .expect("base")
            .as_deref(),
        Some(old)
    );
    // The text may change after the rename, staged or not.
    sb.write("new.txt", &format!("{old}line six\n"));
    sb.git(&["add", "new.txt"]);
    sb.write("new.txt", &format!("{old}line six\nline seven\n"));
    assert_eq!(
        sb.repo()
            .base_text(&sb.at("new.txt"))
            .expect("base")
            .as_deref(),
        Some(old)
    );
}

#[test]
fn files_new_to_the_repository_have_no_text_to_be_compared_with() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.write("untracked.txt", "u\n");
    sb.write("added.txt", "added\n");
    sb.git(&["add", "added.txt"]);
    for rela in ["untracked.txt", "added.txt", "missing.txt"] {
        assert_eq!(sb.repo().base_text(&sb.at(rela)).expect("base"), None);
    }
    // A file in HEAD is compared with it, renamed or not.
    assert_eq!(
        sb.repo()
            .base_text(&sb.at("a.txt"))
            .expect("base")
            .as_deref(),
        Some("alpha\n")
    );
}

#[test]
fn init_makes_a_repository_of_a_plain_folder() {
    // The sandbox only guards against a missing git and isolates its configuration.
    let Some(_sb) = Sandbox::new(true) else {
        return;
    };
    let dir = tempfile::tempdir().expect("temp dir");
    let repo = Repository::init(dir.path()).expect("init");
    assert!(repo.head_commit().is_none());
    assert!(repo.changes().expect("changes").is_empty());
    // Initializing again leaves the repository as it is.
    assert!(Repository::init(dir.path()).is_ok());
}
