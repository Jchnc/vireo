//! A throwaway repository built with the `git` executable, for tests of what runs it. Tests skip
//! themselves when the executable is not installed.

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

use crate::Repository;
use crate::cli::{self, tests_env};

pub struct Sandbox {
    root: TempDir,
    work: PathBuf,
}

fn git_available() -> bool {
    Command::new("git").arg("--version").output().is_ok()
}

impl Sandbox {
    /// An empty repository on branch `trunk`, or `None` without git. With `identity` unset,
    /// committing fails for want of a configured name and address.
    pub fn new(identity: bool) -> Option<Self> {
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
            cli::run_checked(cli::Target::local(&work), args, None, false).expect("git setup");
        };
        git(&["init", "-q", "-b", "trunk"]);
        git(&["config", "core.autocrlf", "false"]);
        git(&["config", "commit.gpgsign", "false"]);
        git(&["config", "user.useConfigOnly", "true"]);
        if identity {
            git(&["config", "user.name", "Test"]);
            git(&["config", "user.email", "test@example.com"]);
        }
        Some(Self { root, work })
    }

    /// The repository, opened anew: git config changes made since are only seen by a new handle.
    pub fn repo(&self) -> Repository {
        Repository::discover(&self.work)
            .expect("discover")
            .expect("repository")
    }

    /// A repository with an identity whose `origin` is an empty bare repository next to it.
    pub fn with_remote() -> Option<Self> {
        let sb = Self::new(true)?;
        let remote = sb.remote_dir();
        std::fs::create_dir_all(&remote).expect("remote dir");
        run_in(&remote, &["init", "-q", "--bare", "-b", "trunk"]);
        run_in(
            sb.work.as_path(),
            &["remote", "add", "origin", &remote.to_string_lossy()],
        );
        Some(sb)
    }

    /// The bare repository [`Sandbox::with_remote`] pushes to.
    pub fn remote_dir(&self) -> PathBuf {
        self.root.path().join("remote.git")
    }

    /// Clones the remote into a sibling folder, as another person's checkout, and returns it.
    pub fn clone_of_remote(&self) -> PathBuf {
        let other = self.root.path().join("other");
        let root = self.root.path();
        run_in(
            root,
            &[
                "clone",
                "-q",
                &self.remote_dir().to_string_lossy(),
                &other.to_string_lossy(),
            ],
        );
        run_in(&other, &["config", "commit.gpgsign", "false"]);
        other
    }

    pub fn at(&self, rela: &str) -> PathBuf {
        let mut path = self.work.as_path().to_path_buf();
        path.extend(rela.split('/'));
        path
    }

    pub fn write(&self, rela: &str, content: &str) {
        let path = self.at(rela);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, content).expect("write");
    }

    pub fn read(&self, rela: &str) -> String {
        std::fs::read_to_string(self.at(rela)).expect("read")
    }

    /// Runs git as the tests' author, the way the task's `-c user.*` setup does.
    pub fn git(&self, args: &[&str]) -> String {
        run_in(self.work.as_path(), args)
    }

    /// Writes `files`, stages everything and commits with `message`.
    pub fn commit_as(&self, files: &[(&str, &str)], message: &str) {
        for (rela, content) in files {
            self.write(rela, content);
        }
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    /// Writes `files`, stages everything and commits.
    pub fn commit_files(&self, files: &[(&str, &str)]) {
        self.commit_as(files, "base");
    }
}

/// Runs git in `dir` as the tests' author and returns what it printed.
pub fn run_in(dir: &Path, args: &[&str]) -> String {
    let mut full = vec!["-c", "user.name=Test", "-c", "user.email=test@example.com"];
    full.extend_from_slice(args);
    cli::run_checked(cli::Target::local(dir), &full, None, false)
        .expect("git")
        .stdout_text()
}
