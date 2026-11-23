use std::path::{Path, PathBuf};

use crate::testutil::TestRepo;
use crate::{FileStatus, Repository};

fn at(repo: &Repository, rela: &str) -> PathBuf {
    let mut path = repo.workdir().to_path_buf();
    path.extend(rela.split('/'));
    path
}

const BASE: &[(&str, &[u8])] = &[
    (".gitignore", b"target/\n*.log\n"),
    ("src/main.rs", b"fn main() {}\n"),
    ("src/lib.rs", b"pub fn f() {}\n"),
    ("src/deep/mod.rs", b"// mod\n"),
    ("README.md", b"# readme\n"),
];

fn committed() -> TestRepo {
    let t = TestRepo::new();
    t.commit(BASE);
    t
}

#[test]
fn discover_returns_none_outside_a_repository() {
    let dir = tempfile::tempdir().expect("temp dir");
    assert!(
        Repository::discover(dir.path())
            .expect("discover")
            .is_none()
    );
}

#[test]
fn discover_finds_the_repository_from_a_subdirectory() {
    let t = committed();
    let repo = Repository::discover(&t.abs("src/deep"))
        .expect("discover")
        .expect("repository");
    assert!(repo.workdir().join("README.md").is_file());
}

#[test]
fn branch_name_and_detached_head() {
    let t = committed();
    let repo = t.open();
    assert_eq!(repo.branch().as_deref(), Some("trunk"));
    assert!(!repo.is_detached());
    assert_eq!(repo.ahead_behind(), None);

    t.detach_head();
    let repo = t.open();
    assert!(repo.is_detached());
    let name = repo.branch().expect("short id");
    assert!(
        name.len() >= 7 && name.chars().all(|c| c.is_ascii_hexdigit()),
        "{name}"
    );
}

#[test]
fn unborn_branch_has_a_name_and_no_head_text() {
    let t = TestRepo::new();
    t.write("a.txt", b"a\n");
    let repo = t.open();
    assert_eq!(repo.branch().as_deref(), Some("trunk"));
    assert_eq!(repo.head_text(Path::new("a.txt")).expect("head_text"), None);
    assert_eq!(
        repo.status()
            .expect("status")
            .file_status(&at(&repo, "a.txt")),
        Some(FileStatus::Untracked)
    );
}

#[test]
fn clean_repository_has_empty_status() {
    let t = committed();
    let status = t.open().status().expect("status");
    assert!(status.is_empty(), "{:?}", status.files());
}

#[test]
fn reports_each_kind_of_change() {
    let t = committed();
    t.write("src/main.rs", b"fn main() { changed(); }\n");
    t.remove("README.md");
    t.write("src/new.rs", b"// untracked\n");
    t.write("target/out.txt", b"ignored\n");
    t.write("debug.log", b"ignored\n");
    // `src/lib.rs` is new in the index only.
    t.write("src/staged.rs", b"// staged\n");
    let mut staged: Vec<(&str, &[u8])> = BASE.to_vec();
    staged.push(("src/staged.rs", b"// staged\n"));
    t.stage(&staged);

    let repo = t.open();
    let status = repo.status().expect("status");
    let get = |rela: &str| status.file_status(&at(&repo, rela));

    assert_eq!(get("src/main.rs"), Some(FileStatus::Modified));
    assert_eq!(get("README.md"), Some(FileStatus::Deleted));
    assert_eq!(get("src/new.rs"), Some(FileStatus::Untracked));
    assert_eq!(get("src/staged.rs"), Some(FileStatus::Added));
    assert_eq!(get("src/lib.rs"), None);
    assert_eq!(get("target/out.txt"), None, "ignored directory");
    assert_eq!(get("debug.log"), None, "ignored pattern");
    assert_eq!(status.files().len(), 4, "{:?}", status.files());
}

#[test]
fn staged_changes_are_reported_and_worktree_changes_win() {
    let t = committed();
    // Staged edit of lib.rs, and a staged edit of main.rs that is edited again afterwards.
    let staged: Vec<(&str, &[u8])> = vec![
        (".gitignore", b"target/\n*.log\n"),
        ("src/main.rs", b"fn main() { staged(); }\n"),
        ("src/lib.rs", b"pub fn g() {}\n"),
        ("src/deep/mod.rs", b"// mod\n"),
        // README.md is staged for removal.
    ];
    t.write("src/lib.rs", b"pub fn g() {}\n");
    t.write("src/main.rs", b"fn main() { again(); }\n");
    t.stage(&staged);

    let repo = t.open();
    let status = repo.status().expect("status");
    let get = |rela: &str| status.file_status(&at(&repo, rela));
    assert_eq!(get("src/lib.rs"), Some(FileStatus::Modified), "staged edit");
    assert_eq!(get("src/main.rs"), Some(FileStatus::Modified));
    // Removed from the index but still on disk: staged deletion plus an untracked file.
    assert_eq!(get("README.md"), Some(FileStatus::Deleted));
}

#[test]
fn staged_rename_is_reported_as_renamed() {
    let t = committed();
    let moved: Vec<(&str, &[u8])> = vec![
        (".gitignore", b"target/\n*.log\n"),
        ("src/main.rs", b"fn main() {}\n"),
        ("src/lib.rs", b"pub fn f() {}\n"),
        ("src/deep/mod.rs", b"// mod\n"),
        ("docs/README.md", b"# readme\n"),
    ];
    t.remove("README.md");
    t.write("docs/README.md", b"# readme\n");
    t.stage(&moved);

    let repo = t.open();
    let status = repo.status().expect("status");
    assert_eq!(
        status.file_status(&at(&repo, "docs/README.md")),
        Some(FileStatus::Renamed)
    );
}

#[test]
fn directories_aggregate_the_strongest_child_status() {
    let t = committed();
    t.write("src/deep/extra.rs", b"// untracked\n");
    t.write("docs/new.md", b"new\n");
    let repo = t.open();

    let status = repo.status().expect("status");
    assert_eq!(
        status.dir_status(&at(&repo, "src/deep")),
        Some(FileStatus::Untracked)
    );
    assert_eq!(
        status.dir_status(&at(&repo, "src")),
        Some(FileStatus::Untracked)
    );
    assert_eq!(
        status.dir_status(&at(&repo, "docs")),
        Some(FileStatus::Untracked)
    );
    assert_eq!(
        status.dir_status(repo.workdir()),
        Some(FileStatus::Untracked)
    );

    t.write("src/main.rs", b"fn main() { x(); }\n");
    let status = repo.status().expect("status");
    assert_eq!(
        status.dir_status(&at(&repo, "src")),
        Some(FileStatus::Modified)
    );
    assert_eq!(
        status.dir_status(&at(&repo, "src/deep")),
        Some(FileStatus::Untracked)
    );
    assert_eq!(
        status.dir_status(&at(&repo, "docs")),
        Some(FileStatus::Untracked)
    );
    assert_eq!(
        status.dir_status(repo.workdir()),
        Some(FileStatus::Modified)
    );
    assert_eq!(status.dir_status(&at(&repo, "no/such")), None);
}

#[test]
fn ignored_directories_do_not_affect_folders() {
    let t = committed();
    t.write("target/debug/out.bin", b"x");
    let repo = t.open();
    let status = repo.status().expect("status");
    assert!(status.is_empty());
    assert_eq!(status.dir_status(&at(&repo, "target")), None);
}

#[test]
fn head_text_normalises_crlf() {
    let t = TestRepo::new();
    t.commit(&[("win.txt", b"one\r\ntwo\r\nthree"), ("unix.txt", b"a\nb\n")]);
    // The working copy diverges; head_text must keep reading the committed blob.
    t.write("win.txt", b"changed\n");
    let repo = t.open();

    assert_eq!(
        repo.head_text(Path::new("win.txt"))
            .expect("head_text")
            .as_deref(),
        Some("one\ntwo\nthree")
    );
    assert_eq!(
        repo.head_text(&at(&repo, "unix.txt"))
            .expect("head_text")
            .as_deref(),
        Some("a\nb\n"),
        "absolute paths are accepted"
    );
}

#[test]
fn head_text_is_none_for_untracked_binary_and_foreign_files() {
    let t = TestRepo::new();
    t.commit(&[
        ("bin.dat", b"\x00\x01\x02binary"),
        ("latin1.txt", b"caf\xe9\n"),
        ("dir/tracked.txt", b"x\n"),
    ]);
    t.write("untracked.txt", b"u\n");
    let repo = t.open();

    for rela in [
        "bin.dat",
        "latin1.txt",
        "untracked.txt",
        "missing.txt",
        "dir",
    ] {
        assert_eq!(
            repo.head_text(Path::new(rela)).expect("head_text"),
            None,
            "{rela}"
        );
    }
    let outside = std::env::temp_dir().join("elsewhere.txt");
    assert_eq!(repo.head_text(&outside).expect("head_text"), None);
    assert_eq!(
        repo.head_text(Path::new("dir/tracked.txt"))
            .expect("head_text")
            .as_deref(),
        Some("x\n")
    );
}

#[test]
fn status_of_a_deleted_directory_marks_every_file() {
    let t = committed();
    t.remove("src/main.rs");
    t.remove("src/lib.rs");
    t.remove("src/deep/mod.rs");
    let repo = t.open();
    let status = repo.status().expect("status");
    assert_eq!(
        status.file_status(&at(&repo, "src/main.rs")),
        Some(FileStatus::Deleted)
    );
    assert_eq!(
        status.file_status(&at(&repo, "src/deep/mod.rs")),
        Some(FileStatus::Deleted)
    );
    assert_eq!(
        status.dir_status(&at(&repo, "src")),
        Some(FileStatus::Deleted)
    );
}

#[test]
fn ahead_behind_counts_commits_against_the_upstream() {
    let t = TestRepo::new();
    let first = t.commit(&[("a.txt", b"1\n")]);
    t.commit(&[("a.txt", b"2\n")]);
    t.commit(&[("a.txt", b"3\n")]);
    t.set_upstream(first);
    assert_eq!(t.open().ahead_behind(), Some((2, 0)));
}
