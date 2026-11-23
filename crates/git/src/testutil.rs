//! Builds throwaway repositories with `gix` only, so tests never touch the user's Git setup.

use std::path::{Path, PathBuf};

use tempfile::TempDir;

pub struct TestRepo {
    dir: TempDir,
    repo: gix::Repository,
}

impl TestRepo {
    /// Initialises an empty repository whose `HEAD` names the branch `trunk`.
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        // Isolated options keep the user's and the system's Git config out of the tests.
        let repo = gix::ThreadSafeRepository::init_opts(
            dir.path(),
            gix::create::Kind::WithWorktree,
            gix::create::Options::default(),
            gix::open::Options::isolated(),
        )
        .expect("init")
        .to_thread_local();
        std::fs::write(repo.git_dir().join("HEAD"), "ref: refs/heads/trunk\n").expect("HEAD");
        Self { dir, repo }
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn abs(&self, rela: &str) -> PathBuf {
        let mut path = self.path().to_path_buf();
        path.extend(rela.split('/'));
        path
    }

    pub fn write(&self, rela: &str, content: &[u8]) {
        let path = self.abs(rela);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, content).expect("write");
    }

    pub fn remove(&self, rela: &str) {
        std::fs::remove_file(self.abs(rela)).expect("remove");
    }

    /// Writes `files` to disk, commits them on `HEAD` and resets the index to that commit.
    pub fn commit(&self, files: &[(&str, &[u8])]) -> gix::ObjectId {
        for (rela, content) in files {
            self.write(rela, content);
        }
        let tree = self.tree_of(files);
        let parents: Vec<gix::ObjectId> = self
            .repo
            .head_id()
            .ok()
            .map(gix::Id::detach)
            .into_iter()
            .collect();
        let sig = gix::actor::SignatureRef {
            name: "Test".into(),
            email: "test@example.com".into(),
            time: "1700000000 +0000",
        };
        let id = self
            .repo
            .commit_as(sig, sig, "HEAD", "commit", tree, parents)
            .expect("commit")
            .detach();
        self.set_index(tree);
        id
    }

    /// Replaces the index with exactly `files`, as `git add`/`git rm` would leave it.
    pub fn stage(&self, files: &[(&str, &[u8])]) {
        self.set_index(self.tree_of(files));
    }

    fn tree_of(&self, files: &[(&str, &[u8])]) -> gix::ObjectId {
        let mut editor = self.repo.empty_tree().edit().expect("editor");
        for (rela, content) in files {
            let blob = self.repo.write_blob(content).expect("blob").detach();
            editor
                .upsert(*rela, gix::object::tree::EntryKind::Blob, blob)
                .expect("upsert");
        }
        editor.write().expect("tree").detach()
    }

    fn set_index(&self, tree: gix::ObjectId) {
        let file = self.repo.index_from_tree(&tree).expect("index");
        let out = std::fs::File::create(file.path()).expect("index file");
        file.write_to(out, gix::index::write::Options::default())
            .expect("write index");
    }

    /// Points `HEAD` straight at the current commit.
    pub fn detach_head(&self) {
        let id = self.repo.head_id().expect("head id");
        std::fs::write(self.repo.git_dir().join("HEAD"), format!("{id}\n")).expect("HEAD");
    }

    /// Configures `trunk` to track `origin/trunk` and points that remote branch at `tip`.
    pub fn set_upstream(&self, tip: gix::ObjectId) {
        let git_dir = self.repo.git_dir();
        let config = "[remote \"origin\"]
	url = .
	fetch = +refs/heads/*:refs/remotes/origin/*
                      [branch \"trunk\"]
	remote = origin
	merge = refs/heads/trunk
";
        let mut current = std::fs::read_to_string(git_dir.join("config")).expect("config");
        current.push_str(config);
        std::fs::write(git_dir.join("config"), current).expect("config");
        let refs = git_dir.join("refs/remotes/origin");
        std::fs::create_dir_all(&refs).expect("refs dir");
        std::fs::write(
            refs.join("trunk"),
            format!(
                "{tip}
"
            ),
        )
        .expect("ref");
    }

    pub fn open(&self) -> crate::Repository {
        crate::Repository::discover(self.path())
            .expect("discover")
            .expect("repository")
    }
}
