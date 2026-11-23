//! Tests of the operations that run the `git` executable. Each one builds a throwaway repository
//! with that executable and skips itself when it is not installed.

// `is_empty()` reads better than comparing against an empty array in these assertions.
#![allow(clippy::assert_is_empty)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

use crate::cli::{self, tests_env};
use crate::{Change, Changes, FileChange, GitError, Repository};

struct Sandbox {
    _root: TempDir,
    repo: Repository,
}

fn git_available() -> bool {
    Command::new("git").arg("--version").output().is_ok()
}

impl Sandbox {
    /// An empty repository on branch `trunk`, or `None` without git. With `identity` unset,
    /// committing fails for want of a configured name and address.
    fn new(identity: bool) -> Option<Self> {
        if !git_available() {
            eprintln!("git is not installed; skipping");
            return None;
        }
        let root = tempfile::tempdir().expect("temp dir");
        let work = root.path().join("work tree");
        let home = root.path().join("home");
        std::fs::create_dir_all(&work).expect("work");
        std::fs::create_dir_all(&home).expect("home");
        let global = home.join("gitconfig");
        std::fs::write(&global, "").expect("global config");
        let var = |k: &str, v: &Path| (k.to_owned(), v.to_string_lossy().into_owned());
        tests_env::set(vec![
            var("HOME", &home),
            var("USERPROFILE", &home),
            var("XDG_CONFIG_HOME", &home),
            var("GIT_CONFIG_GLOBAL", &global),
            ("GIT_CONFIG_NOSYSTEM".to_owned(), "1".to_owned()),
        ]);
        let git = |args: &[&str]| {
            cli::run_checked(&work, args, None, false).expect("git setup");
        };
        git(&["init", "-q", "-b", "trunk"]);
        git(&["config", "core.autocrlf", "false"]);
        git(&["config", "commit.gpgsign", "false"]);
        git(&["config", "user.useConfigOnly", "true"]);
        if identity {
            git(&["config", "user.name", "Test"]);
            git(&["config", "user.email", "test@example.com"]);
        }
        let repo = Repository::discover(&work)
            .expect("discover")
            .expect("repository");
        Some(Self { _root: root, repo })
    }

    fn at(&self, rela: &str) -> PathBuf {
        let mut path = self.repo.workdir().to_path_buf();
        path.extend(rela.split('/'));
        path
    }

    fn write(&self, rela: &str, content: &str) {
        let path = self.at(rela);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, content).expect("write");
    }

    fn read(&self, rela: &str) -> String {
        std::fs::read_to_string(self.at(rela)).expect("read")
    }

    /// Runs git as the tests' author, the way the task's `-c user.*` setup does.
    fn git(&self, args: &[&str]) -> String {
        let mut full = vec!["-c", "user.name=Test", "-c", "user.email=test@example.com"];
        full.extend_from_slice(args);
        cli::run_checked(self.repo.workdir(), &full, None, false)
            .expect("git")
            .stdout_text()
    }

    /// Writes `files`, stages everything and commits.
    fn commit_files(&self, files: &[(&str, &str)]) {
        for (rela, content) in files {
            self.write(rela, content);
        }
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "base"]);
    }

    fn changes(&self) -> Changes {
        self.repo.changes().expect("changes")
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
    sb.repo.stage(&[sb.at(rela)]).expect("stage");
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
    sb.repo.stage(&[sb.at("star[1].txt")]).expect("stage");
    assert_eq!(
        sb.changes().staged,
        vec![change(&sb, "star[1].txt", FileChange::Added)]
    );
    sb.repo.unstage(&[sb.at("star[1].txt")]).expect("unstage");
    assert!(sb.changes().staged.is_empty());
}

#[test]
fn stage_and_unstage_individual_files() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.write("a.txt", "changed\n");
    std::fs::remove_file(sb.at("b.txt")).expect("remove");
    sb.write("new.txt", "n\n");

    sb.repo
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

    sb.repo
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
    sb.repo.stage(&[]).expect("empty list is a no-op");
}

#[test]
fn stage_all_and_unstage_all() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.write(".gitignore", "*.log\n");
    sb.write("a.txt", "changed\n");
    sb.write("n.txt", "n\n");
    sb.write("noise.log", "ignored\n");

    sb.repo.stage_all().expect("stage_all");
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

    sb.repo.unstage_all().expect("unstage_all");
    let changes = sb.changes();
    assert!(changes.staged.is_empty());
    assert_eq!(changes.unstaged.len(), 3);
}

#[test]
fn staging_works_before_the_first_commit() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.write("a.txt", "a\n");
    sb.write("b.txt", "b\n");
    assert!(sb.repo.head_summary().is_none());
    assert!(sb.repo.last_commit_message().is_none());

    sb.repo.stage(&[sb.at("a.txt")]).expect("stage");
    assert_eq!(
        sb.changes().staged,
        vec![change(&sb, "a.txt", FileChange::Added)]
    );
    sb.repo.unstage(&[sb.at("a.txt")]).expect("unstage");
    assert!(sb.changes().staged.is_empty());

    sb.repo.stage_all().expect("stage_all");
    assert_eq!(sb.changes().staged.len(), 2);
    sb.repo.unstage_all().expect("unstage_all");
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

    sb.repo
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

    sb.repo.discard(&[sb.at("sub")]).expect("discard a folder");
    assert!(!sb.at("sub/other.txt").exists());
}

#[test]
fn commit_and_amend_keep_the_message_verbatim() {
    let Some(sb) = Sandbox::new(true) else { return };
    let message = "Fix \"quotes\" and 'ticks' — café 日本語\n\nBody with $HOME, %PATH%, `back`\n  indented line\n# not a comment";
    sb.write("a.txt", "a\n");
    sb.repo.stage_all().expect("stage");
    let id = sb.repo.commit(message, false).expect("commit");
    assert!(
        id.len() >= 7 && id.chars().all(|c| c.is_ascii_hexdigit()),
        "{id}"
    );
    assert_eq!(sb.repo.last_commit_message().as_deref(), Some(message));
    let (head, subject) = sb.repo.head_summary().expect("summary");
    assert_eq!(head, id);
    assert_eq!(subject, "Fix \"quotes\" and 'ticks' — café 日本語");
    assert!(sb.changes().is_empty());

    // Amending with a new message and one more staged file keeps a single commit.
    sb.write("b.txt", "b\n");
    sb.repo.stage_all().expect("stage");
    let amended = sb.repo.commit("Reworded\n\nline two", true).expect("amend");
    assert_ne!(amended, id);
    assert_eq!(
        sb.repo.last_commit_message().as_deref(),
        Some("Reworded\n\nline two")
    );
    assert_eq!(sb.git(&["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(sb.git(&["ls-files"]).lines().count(), 2);
}

#[test]
fn amend_can_reword_without_staged_changes() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.repo
        .commit("only the words change", true)
        .expect("amend");
    assert_eq!(
        sb.repo.last_commit_message().as_deref(),
        Some("only the words change")
    );
}

#[test]
fn commit_failures_are_told_apart() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    assert!(matches!(
        sb.repo.commit("  \n\t", false),
        Err(GitError::EmptyMessage)
    ));
    match sb.repo.commit("nothing staged", false) {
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
    sb.repo.stage_all().expect("stage");
    match sb.repo.commit("who am i", false) {
        Err(GitError::IdentityMissing(text)) => assert!(!text.is_empty()),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn a_failing_hook_is_reported_as_a_command_error() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.write("a.txt", "a\n");
    sb.repo.stage_all().expect("stage");
    let hook = sb.repo.workdir().join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho blocked by hook\nexit 1\n").expect("hook");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    match sb.repo.commit("try", false) {
        Err(GitError::Command { message, .. }) => assert!(message.contains("blocked by hook")),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn diff_shows_unstaged_and_staged_hunks() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_files(BASE);
    sb.write("a.txt", "alpha\nsecond\n");
    let unstaged = sb.repo.diff(&sb.at("a.txt"), false).expect("diff");
    assert!(unstaged.contains("+second"), "{unstaged}");
    assert!(
        sb.repo
            .diff(&sb.at("a.txt"), true)
            .expect("diff")
            .is_empty()
    );
    sb.repo.stage(&[sb.at("a.txt")]).expect("stage");
    assert!(
        sb.repo
            .diff(&sb.at("a.txt"), true)
            .expect("diff")
            .contains("+second")
    );
    assert!(
        sb.repo
            .diff(&sb.at("a.txt"), false)
            .expect("diff")
            .is_empty()
    );
}

#[test]
fn paths_outside_the_working_tree_are_rejected() {
    let Some(sb) = Sandbox::new(true) else { return };
    let outside = sb
        .repo
        .workdir()
        .parent()
        .expect("parent")
        .join("elsewhere.txt");
    assert!(matches!(
        sb.repo.stage(std::slice::from_ref(&outside)),
        Err(GitError::OutsideRepository(_))
    ));
    assert!(matches!(
        sb.repo.stage(&[PathBuf::from("../up.txt")]),
        Err(GitError::OutsideRepository(_))
    ));
    assert!(matches!(
        sb.repo.discard(&[outside]),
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
    sb.repo.stage(&[sb.at("a.txt")]).expect("stage");
    sb.write("a.txt", "on disk\n");
    assert_eq!(
        sb.repo
            .index_text(&sb.at("a.txt"))
            .expect("read")
            .as_deref(),
        Some("staged\n")
    );
    assert_eq!(sb.repo.index_text(&sb.at("new.txt")).expect("read"), None);
}
