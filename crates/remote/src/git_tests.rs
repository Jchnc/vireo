//! Git on the host, run through the in-process SSH server, which starts real `sh` processes and
//! so the real `git` of the machine the tests run on. What is tested is what crosses the
//! connection: the commands, their output and the paths. No host is involved, so git's own network
//! behaviour (credentials, remotes that are other machines) is not: the remote used is a folder.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use vireo_git::{FileChange, GraphQuery, GraphScope, Registration, Repository, register};

use crate::testing::{KeyLogin, LocalShell, ServerOptions, shell};
use crate::{RemoteFs, RemoteGit};

/// Counts the hosts of the tests, to name them apart.
static HOSTS: AtomicUsize = AtomicUsize::new(0);

struct Host {
    login: KeyLogin,
    fs: RemoteFs,
    /// Keeps the folder registered for the length of a test.
    _registration: Registration,
}

impl Host {
    fn new() -> Option<Self> {
        if !LocalShell::available() || !git_present() {
            eprintln!("skipped: needs sh and git");
            return None;
        }
        let mut login = KeyLogin::with(ServerOptions {
            run_shell: true,
            ..ServerOptions::default()
        });
        // Runners are registered by the name of the host, which the tests that run side by side
        // must not share.
        login.host.alias = format!("git-test-{}", HOSTS.fetch_add(1, Ordering::SeqCst));
        let fs = RemoteFs::new(login.connect());
        let git = RemoteGit::new(fs.session().clone());
        let registration = register(git.root().to_path_buf(), Arc::new(git));
        Some(Self {
            login,
            fs,
            _registration: registration,
        })
    }

    /// Where `remote` is on the disk of the machine the tests run on.
    fn disk(&self, remote: &str) -> PathBuf {
        self.login.server.on_disk(remote)
    }

    fn write(&self, remote: &str, text: &str) {
        let path = self.disk(remote);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Runs `script` on the host in the folder `remote`, as the user of the host would.
    fn on_host(&self, remote: &str, script: &str) -> String {
        let folder = self.disk(remote).to_string_lossy().replace('\\', "/");
        let output = shell(&format!("cd '{folder}' && {script}"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// A repository `proj` with one commit and changes of every kind.
    fn project(&self) -> PathBuf {
        self.write("/home/tester/proj/src/a.rs", "fn a() {}\n");
        self.write("/home/tester/proj/README.md", "# proj\n");
        self.on_host(
            "/home/tester/proj",
            "git init -q -b main && git config user.email me@example.com && \
             git config user.name Me && git config core.autocrlf false && \
             git add -A && git commit -qm 'first commit'",
        );
        self.fs.to_local("/home/tester/proj")
    }

    fn open(&self, remote: &str) -> Repository {
        Repository::discover(&self.fs.to_local(remote))
            .expect("git runs")
            .expect("a repository")
    }
}

fn git_present() -> bool {
    shell("git --version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn names(changes: &[vireo_git::Change], root: &Path) -> Vec<String> {
    let mut names: Vec<String> = changes
        .iter()
        .map(|change| {
            change
                .path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    names.sort();
    names
}

#[test]
fn a_repository_on_the_host_is_found_from_a_folder_inside_it() {
    let Some(host) = Host::new() else { return };
    let root = host.project();

    let repo = host.open("/home/tester/proj/src");
    assert!(repo.is_remote());
    assert_eq!(repo.workdir(), root);

    host.write("/home/tester/plain/x.txt", "no repository here\n");
    assert!(
        Repository::discover(&host.fs.to_local("/home/tester/plain"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn what_git_reports_of_the_working_tree_comes_with_our_paths() {
    let Some(host) = Host::new() else { return };
    let root = host.project();
    host.write("/home/tester/proj/src/a.rs", "fn a() { changed(); }\n");
    host.write("/home/tester/proj/src/new file.rs", "fn n() {}\n");
    host.write("/home/tester/proj/staged.txt", "staged\n");
    host.on_host("/home/tester/proj", "git add staged.txt");

    let repo = host.open("/home/tester/proj");
    let changes = repo.changes().unwrap();
    assert_eq!(names(&changes.staged, &root), ["staged.txt"]);
    assert_eq!(
        names(&changes.unstaged, &root),
        ["src/a.rs", "src/new file.rs"]
    );
    assert!(
        changes
            .unstaged
            .iter()
            .any(|change| change.kind == FileChange::Untracked)
    );
    assert!(changes.unstaged[0].path.starts_with(&root));

    // The file tree's colours are the same facts, from the same command.
    let status = repo.status().unwrap();
    assert_eq!(status.files().len(), 3);
    assert!(status.file_status(&root.join("src").join("a.rs")).is_some());
    assert!(status.dir_status(&root.join("src")).is_some());
}

#[test]
fn the_branch_the_head_and_the_committed_text_are_read_with_git() {
    let Some(host) = Host::new() else { return };
    host.project();
    let repo = host.open("/home/tester/proj");

    assert_eq!(repo.branch().as_deref(), Some("main"));
    assert!(!repo.is_detached());
    assert_eq!(
        repo.head_id().as_deref(),
        Some(
            host.on_host("/home/tester/proj", "git rev-parse HEAD")
                .as_str()
        )
    );
    assert_eq!(
        repo.head_text(&repo.workdir().join("src").join("a.rs"))
            .unwrap()
            .as_deref(),
        Some("fn a() {}\n")
    );
    assert_eq!(
        repo.head_text(&repo.workdir().join("nope.rs")).unwrap(),
        None
    );
    let commit = repo.head_commit().expect("a commit");
    assert_eq!(commit.subject, "first commit");

    host.on_host("/home/tester/proj", "git checkout -q --detach");
    assert!(repo.is_detached());
    assert_eq!(
        repo.branch().as_deref(),
        Some(repo.head_id().unwrap()[..7].to_owned().as_str())
    );
}

#[test]
fn the_overview_is_one_reading_that_agrees_with_the_parts() {
    let Some(host) = Host::new() else { return };
    let root = host.project();
    host.write("/home/tester/proj/src/a.rs", "fn a() { changed(); }\n");
    let repo = host.open("/home/tester/proj");

    let overview = repo.overview();
    assert_eq!(overview.branch.as_deref(), Some("main"));
    assert_eq!(overview.sync.branch.as_deref(), Some("main"));
    assert_eq!(overview.head, repo.head_id());
    assert!(!overview.sync.has_remote);
    let status = overview.status.expect("the status was read");
    assert!(status.file_status(&root.join("src").join("a.rs")).is_some());

    // With a remote that was pushed to, how far the branch is from it is known.
    host.on_host(
        "/home/tester",
        "git init -q --bare origin.git && cd proj && git remote add origin ../origin.git && \
         git push -q -u origin main && git commit -q --allow-empty -m ahead",
    );
    let overview = repo.overview();
    assert_eq!(overview.sync.upstream.as_deref(), Some("origin/main"));
    assert_eq!((overview.sync.ahead, overview.sync.behind), (1, 0));
    assert!(overview.sync.has_remote);
    assert_eq!(repo.sync_status(), overview.sync);
    assert_eq!(repo.upstream().as_deref(), Some("origin/main"));
    assert_eq!(repo.remotes(), ["origin"]);
}

#[test]
fn blame_history_and_the_commit_graph_come_from_the_host() {
    let Some(host) = Host::new() else { return };
    host.project();
    host.write("/home/tester/proj/src/a.rs", "fn a() {}\nfn b() {}\n");
    host.on_host(
        "/home/tester/proj",
        "git commit -qam 'second commit' && git tag v1",
    );
    let repo = host.open("/home/tester/proj");
    let a = repo.workdir().join("src").join("a.rs");

    let blame = repo.blame(&a, None).unwrap();
    assert_eq!(blame.commit_of(0).unwrap().summary, "first commit");
    assert_eq!(blame.commit_of(1).unwrap().summary, "second commit");
    assert!(
        blame.commit_of(1).unwrap().by_user,
        "git config gave the user"
    );

    let history = repo.file_history(&a, 10).unwrap();
    assert_eq!(history.len(), 2);

    let mut walk = repo
        .graph_walk(&GraphQuery {
            scope: GraphScope::AllBranches,
            ..GraphQuery::default()
        })
        .unwrap();
    let page = walk.next_page(10).unwrap();
    let subjects: Vec<&str> = page
        .commits
        .iter()
        .map(|commit| commit.subject.as_str())
        .collect();
    assert_eq!(subjects, ["second commit", "first commit"]);
    assert!(!page.more);
    assert!(
        page.commits[0]
            .refs
            .iter()
            .any(|reference| reference.name == "v1")
    );
}

#[test]
fn staging_committing_discarding_and_pushing_run_on_the_host() {
    let Some(host) = Host::new() else { return };
    let root = host.project();
    host.on_host(
        "/home/tester",
        "git init -q --bare origin.git && cd proj && git remote add origin ../origin.git",
    );
    host.write("/home/tester/proj/src/a.rs", "fn a() { more(); }\n");
    host.write("/home/tester/proj/scratch.txt", "throw away\n");
    host.write("/home/tester/proj/added.rs", "fn added() {}\n");
    let repo = host.open("/home/tester/proj");

    repo.stage(&[root.join("added.rs"), root.join("src").join("a.rs")])
        .unwrap();
    assert_eq!(
        names(&repo.changes().unwrap().staged, &root),
        ["added.rs", "src/a.rs"]
    );
    repo.unstage(&[root.join("added.rs")]).unwrap();
    assert_eq!(names(&repo.changes().unwrap().staged, &root), ["src/a.rs"]);

    let id = repo.commit("Change a\n\nWith a body.", false).unwrap();
    assert_eq!(
        id,
        host.on_host("/home/tester/proj", "git rev-parse --short HEAD")
    );
    assert_eq!(
        host.on_host("/home/tester/proj", "git log -1 --format=%B"),
        "Change a\n\nWith a body."
    );

    // Discarding throws away changes and deletes untracked files on the host.
    repo.discard(&[root.join("scratch.txt")]).unwrap();
    assert!(!host.disk("/home/tester/proj/scratch.txt").exists());
    assert!(host.disk("/home/tester/proj/added.rs").exists());

    assert_eq!(repo.publish().unwrap(), "origin");
    assert_eq!(
        host.on_host("/home/tester/origin.git", "git log -1 --format=%s main"),
        "Change a"
    );
    assert_eq!(repo.sync_status().ahead, 0);

    // Failures come with git's own words.
    let again = repo.commit("Nothing staged", false).unwrap_err();
    assert!(
        matches!(again, vireo_git::GitError::NothingToCommit(_)),
        "{again:?}"
    );
}

#[test]
fn files_with_odd_names_and_stdin_cross_the_connection_intact() {
    let Some(host) = Host::new() else { return };
    let root = host.project();
    host.write("/home/tester/proj/it's [odd] $name.txt", "x\n");
    let repo = host.open("/home/tester/proj");
    let odd = root.join("it's [odd] $name.txt");

    repo.stage(std::slice::from_ref(&odd)).unwrap();
    assert_eq!(
        names(&repo.changes().unwrap().staged, &root),
        ["it's [odd] $name.txt"]
    );
    // Messages travel on stdin, whatever they hold.
    let message = "Quote ' and \" and $HOME and `tick`\n\n日本語";
    repo.commit(message, false).unwrap();
    assert_eq!(
        host.on_host("/home/tester/proj", "git log -1 --format=%B"),
        message
    );
}

#[test]
fn a_folder_that_is_not_trusted_on_the_host_runs_no_program_its_repository_names() {
    let Some(host) = Host::new() else { return };
    let root = host.project();
    host.on_host(
        "/home/tester/proj",
        "git config filter.mark.clean 'touch filter-ran && cat'",
    );
    host.write("/home/tester/proj/.gitattributes", "plain.rs filter=mark\n");
    host.write("/home/tester/proj/plain.rs", "fn plain() {}\n");
    let repo = host.open("/home/tester/proj");

    let folder = host.fs.to_local("/home/tester");
    let _trust = crate::testing::TRUST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    vireo_git::restrict_where(move |asked| asked.starts_with(&folder));
    let staged = repo.stage(&[root.join("plain.rs")]);
    assert!(staged.is_ok(), "{staged:?}");
    assert!(
        !host.disk("/home/tester/proj/filter-ran").exists(),
        "the filter ran in a folder that is not trusted"
    );

    // A filter whose name cannot be written on the command line is not taken back, so git is
    // not run.
    host.on_host(
        "/home/tester/proj",
        "git config 'filter.a=b.clean' 'touch odd-ran && cat'",
    );
    host.write(
        "/home/tester/proj/.gitattributes",
        "plain.rs filter=mark\nodd.rs filter=a=b\n",
    );
    host.write("/home/tester/proj/odd.rs", "fn odd() {}\n");
    let refused = repo.stage(&[root.join("odd.rs")]);
    assert!(
        matches!(refused, Err(vireo_git::GitError::Untrusted(_))),
        "{refused:?}"
    );
    assert!(!host.disk("/home/tester/proj/odd-ran").exists());

    vireo_git::restrict_where(|_| false);
    host.write("/home/tester/proj/plain.rs", "fn plain() { changed(); }\n");
    repo.stage(&[root.join("plain.rs")]).unwrap();
    assert!(
        host.disk("/home/tester/proj/filter-ran").exists(),
        "the filter is a working one"
    );
}
