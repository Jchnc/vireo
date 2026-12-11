//! Listing and indexing over any [`Fs`], where the `ignore` walker, which
//! only reads the local disk, cannot be used.
//!
//! Ignore files are fetched through the file system and parsed with the same
//! matcher the local walker uses. Paths are only joined, stripped and compared
//! as components, so virtual roots such as `\\vireo-ssh\host` work.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures::StreamExt;
use futures::future::{join, join_all, join3};
use futures::stream::FuturesUnordered;
use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use vireo_fs::{DirEntry as FsEntry, FileKind, Fs};

use crate::listing::{DirEntry, EntryKind, has_hidden_flag, sort_entries};
use crate::walk;

/// Listings in flight at once while scanning; enough to hide the round trip
/// of a remote `read_dir` without flooding the connection.
const MAX_CONCURRENT_LISTINGS: usize = 8;

/// The ignore rules that live in one directory.
#[derive(Debug)]
pub(crate) struct DirRules {
    dir: PathBuf,
    ignore: Gitignore,
    git: Gitignore,
    // Only filled for the project root: `.git/info/exclude`.
    exclude: Gitignore,
}

type Chain = Arc<Vec<Arc<DirRules>>>;

/// Remembers the ignore files read through a file system, so expanding
/// folders and scanning do not fetch the same `.gitignore` again.
///
/// Use one cache per project root and file system. Clones share the cache.
/// Call [`IgnoreCache::invalidate`] when an ignore file changes.
#[derive(Debug, Clone, Default)]
pub struct IgnoreCache {
    rules: Arc<Mutex<HashMap<PathBuf, Arc<DirRules>>>>,
}

impl IgnoreCache {
    /// An empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets the rules read from `dir`, so the next listing reads its
    /// `.gitignore` and `.ignore` again. For the project root this includes
    /// `.git/info/exclude`.
    pub fn invalidate(&self, dir: &Path) {
        self.lock().remove(dir);
    }

    /// Forgets everything.
    pub fn clear(&self) {
        self.lock().clear();
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<PathBuf, Arc<DirRules>>> {
        self.rules.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn rules(&self, fs: &dyn Fs, root: &Path, dir: &Path) -> Arc<DirRules> {
        if let Some(hit) = self.lock().get(dir) {
            return Arc::clone(hit);
        }
        let exclude_path = root.join(".git").join("info").join("exclude");
        let (ignore, git, exclude) = join3(
            read_optional(fs, dir.join(".ignore")),
            read_optional(fs, dir.join(".gitignore")),
            async {
                if dir == root {
                    read_optional(fs, exclude_path).await
                } else {
                    Ok(None)
                }
            },
        )
        .await;
        // A failed read is not cached: it is probably the connection, and the
        // file may well be readable on the next try.
        let complete = ignore.is_ok() && git.is_ok() && exclude.is_ok();
        let rules = Arc::new(DirRules {
            dir: dir.to_path_buf(),
            ignore: matcher(dir, ignore.ok().flatten()),
            git: matcher(dir, git.ok().flatten()),
            exclude: matcher(dir, exclude.ok().flatten()),
        });
        if complete {
            self.lock().insert(dir.to_path_buf(), Arc::clone(&rules));
        }
        rules
    }

    /// Rules for `root` down to `dir`, root first.
    async fn chain(&self, fs: &dyn Fs, root: &Path, dir: &Path) -> Vec<Arc<DirRules>> {
        let mut dirs = vec![root.to_path_buf()];
        let mut current = root.to_path_buf();
        for component in dir.strip_prefix(root).unwrap_or(Path::new("")).components() {
            current.push(component);
            dirs.push(current.clone());
        }
        join_all(dirs.iter().map(|dir| self.rules(fs, root, dir))).await
    }
}

/// A missing file is `None`; any other failure is an error.
async fn read_optional(fs: &dyn Fs, path: PathBuf) -> io::Result<Option<Vec<u8>>> {
    match fs.read(&path).await {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(error) => {
            tracing::debug!(path = %path.display(), %error, "cannot read ignore file");
            Err(error)
        }
    }
}

fn matcher(dir: &Path, contents: Option<Vec<u8>>) -> Gitignore {
    let Some(bytes) = contents else {
        return Gitignore::empty();
    };
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut builder = GitignoreBuilder::new(dir);
    for line in text.lines() {
        // Like git, a line that is not a valid pattern is skipped.
        let _ = builder.add_line(None, line);
    }
    builder.build().unwrap_or_else(|_| Gitignore::empty())
}

/// Whether the rules in `chain` (root first, ending at the directory that
/// holds `path`) ignore it.
///
/// Mirrors the local walker: `.ignore` beats `.gitignore` beats the root's
/// `.git/info/exclude`, and within each the deepest directory decides.
fn is_ignored(chain: &[Arc<DirRules>], path: &Path, is_dir: bool) -> bool {
    let sources: [fn(&DirRules) -> &Gitignore; 3] = [
        |rules| &rules.ignore,
        |rules| &rules.git,
        |rules| &rules.exclude,
    ];
    for source in sources {
        for rules in chain.iter().rev() {
            let relative = path.strip_prefix(&rules.dir).unwrap_or(path);
            match source(rules).matched(relative, is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
        }
    }
    false
}

/// Whether a directory on the way down is itself ignored, which ignores
/// everything inside it.
fn ancestor_ignored(chain: &[Arc<DirRules>]) -> bool {
    (1..chain.len()).any(|depth| is_ignored(&chain[..depth], &chain[depth].dir, true))
}

/// What an entry is once a link is followed; a broken link reads as `Other`.
async fn follow(fs: &dyn Fs, entry: &FsEntry) -> FileKind {
    if entry.kind == FileKind::Symlink {
        fs.metadata(&entry.path)
            .await
            .map_or(FileKind::Other, |metadata| metadata.kind)
    } else {
        entry.kind
    }
}

/// Lists the direct children of `dir` for the file tree, over any file
/// system.
///
/// The result matches [`list_dir`](crate::list_dir): directories first, then
/// files, each in natural case-insensitive order, `.git` omitted. `.gitignore`
/// and `.ignore` files are read through `fs` for every directory from `root`
/// down to `dir`, plus the root's `.git/info/exclude`; `cache` keeps them for
/// the next call. Entries that cannot be inspected are listed as files.
///
/// Differences from the local path: nothing above `root` is consulted either
/// way, but the user's global git excludes are never read, and `hidden` is the
/// dot prefix only, plus the operating system's flag when `fs` is local.
///
/// # Errors
///
/// Fails when `dir` is outside `root` or cannot be read.
pub async fn list_dir_with(
    fs: &dyn Fs,
    cache: &IgnoreCache,
    root: &Path,
    dir: &Path,
) -> io::Result<Vec<DirEntry>> {
    if !dir.starts_with(root) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "directory is outside the project root",
        ));
    }
    let (listing, chain) = join(fs.read_dir(dir), cache.chain(fs, root, dir)).await;
    let entries: Vec<FsEntry> = listing?
        .into_iter()
        .filter(|entry| entry.name != ".git" && is_child_of(dir, entry))
        .collect();
    let followed = join_all(entries.iter().map(|entry| follow(fs, entry))).await;

    let everything_ignored = ancestor_ignored(&chain);
    let local = fs.is_local();
    let mut listed: Vec<DirEntry> = entries
        .into_iter()
        .zip(followed)
        .map(|(entry, followed)| {
            let hidden = entry.name.starts_with('.')
                || (local
                    && std::fs::symlink_metadata(&entry.path)
                        .is_ok_and(|metadata| has_hidden_flag(&metadata)));
            DirEntry {
                ignored: everything_ignored
                    || is_ignored(&chain, &entry.path, entry.kind == FileKind::Dir),
                kind: if followed == FileKind::Dir {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                },
                is_symlink: entry.kind == FileKind::Symlink,
                name: entry.name,
                path: entry.path,
                hidden,
            }
        })
        .collect();
    sort_entries(&mut listed);
    Ok(listed)
}

/// Whether `entry`, which a listing of `dir` gave, is directly in `dir`: its name is one plain
/// name, and its path is `dir` with that name. A host chooses the names it lists, and a name that
/// is a path (an absolute one such as `/home/me/.ssh/id_rsa`, a drive, a share of another
/// machine) replaces `dir` when joined to it, so the tree of the host would show, and open, a
/// file of this machine.
fn is_child_of(dir: &Path, entry: &FsEntry) -> bool {
    let mut parts = Path::new(&entry.name).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    ) && entry.path == dir.join(&entry.name)
}

struct Scan {
    fs: Arc<dyn Fs>,
    cache: IgnoreCache,
    root: PathBuf,
}

#[derive(Default)]
struct DirScan {
    files: Vec<Arc<str>>,
    subdirs: Vec<(PathBuf, Chain)>,
}

/// Walks `root` breadth-first, listing up to [`MAX_CONCURRENT_LISTINGS`]
/// directories at once, and returns the relative paths of the files that the
/// ignore rules let through, plus whether `limit` cut the walk short.
///
/// Directory links are not followed and unreadable directories are skipped.
/// Which files survive a truncation depends on the order listings complete.
pub(crate) async fn scan_files(
    fs: Arc<dyn Fs>,
    cache: &IgnoreCache,
    root: &Path,
    limit: usize,
) -> (Vec<Arc<str>>, bool) {
    let scan = Arc::new(Scan {
        fs,
        cache: cache.clone(),
        root: root.to_path_buf(),
    });
    let mut queue: VecDeque<(PathBuf, Chain)> =
        VecDeque::from([(root.to_path_buf(), Arc::new(Vec::new()))]);
    let mut running = FuturesUnordered::new();
    let mut files: Vec<Arc<str>> = Vec::new();
    loop {
        while running.len() < MAX_CONCURRENT_LISTINGS
            && let Some((dir, parents)) = queue.pop_front()
        {
            running.push(scan_dir(Arc::clone(&scan), dir, parents));
        }
        let Some(found) = running.next().await else {
            return (files, false);
        };
        files.extend(found.files);
        queue.extend(found.subdirs);
        if files.len() > limit {
            files.truncate(limit);
            return (files, true);
        }
    }
}

async fn scan_dir(scan: Arc<Scan>, dir: PathBuf, parents: Chain) -> DirScan {
    let fs = &*scan.fs;
    let (listing, rules) = join(fs.read_dir(&dir), scan.cache.rules(fs, &scan.root, &dir)).await;
    let entries = match listing {
        Ok(entries) => entries,
        Err(error) => {
            tracing::debug!(dir = %dir.display(), %error, "skipping unreadable directory");
            return DirScan::default();
        }
    };
    let mut chain = Vec::with_capacity(parents.len() + 1);
    chain.extend(parents.iter().cloned());
    chain.push(rules);
    let chain: Chain = Arc::new(chain);

    let entries: Vec<FsEntry> = entries
        .into_iter()
        .filter(|entry| entry.name != ".git" && is_child_of(&dir, entry))
        .collect();
    let followed = join_all(entries.iter().map(|entry| follow(fs, entry))).await;

    let mut found = DirScan::default();
    for (entry, followed) in entries.into_iter().zip(followed) {
        if is_ignored(&chain, &entry.path, entry.kind == FileKind::Dir) {
            continue;
        }
        match (entry.kind, followed) {
            (FileKind::Dir, _) => found.subdirs.push((entry.path, Arc::clone(&chain))),
            // Linked files are indexed, linked directories are not followed.
            (_, FileKind::File) => {
                if let Some(relative) = walk::relative_slash(&scan.root, &entry.path) {
                    found.files.push(Arc::from(relative));
                }
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Poll};

    use futures::FutureExt;
    use futures::executor::block_on;
    use futures::future::BoxFuture;
    use tempfile::TempDir;
    use vireo_fs::{LocalFs, Metadata};

    use super::*;
    use crate::{FileIndex, list_dir};

    #[cfg(windows)]
    const ROOT: &str = r"\\vireo-ssh\test\home\me\proj";
    #[cfg(not(windows))]
    const ROOT: &str = "/vireo-ssh/test/home/me/proj";

    fn root() -> PathBuf {
        PathBuf::from(ROOT)
    }

    #[derive(Debug, Clone)]
    enum Node {
        File(Vec<u8>),
        Dir,
        Link(PathBuf),
        Unreadable,
    }

    #[derive(Default)]
    struct State {
        nodes: Mutex<BTreeMap<PathBuf, Node>>,
        reads: Mutex<Vec<PathBuf>>,
        listings: Mutex<Vec<PathBuf>>,
        in_flight: AtomicUsize,
        peak: AtomicUsize,
        /// Entries every listing gives besides the nodes, as a host that lies would.
        planted: Mutex<Vec<vireo_fs::DirEntry>>,
    }

    /// An in-memory file system under a virtual root, whose listings yield
    /// once so concurrency is observable.
    #[derive(Clone, Default)]
    struct FakeFs(Arc<State>);

    struct YieldOnce(bool);

    impl Future for YieldOnce {
        type Output = ();

        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            if self.0 {
                Poll::Ready(())
            } else {
                self.0 = true;
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    }

    impl FakeFs {
        fn new() -> Self {
            let fs = Self::default();
            fs.insert(&root(), Node::Dir);
            fs
        }

        fn insert(&self, path: &Path, node: Node) {
            let mut nodes = self.0.nodes.lock().unwrap();
            for parent in path.ancestors().skip(1) {
                if parent.starts_with(root()) {
                    nodes.entry(parent.to_path_buf()).or_insert(Node::Dir);
                }
            }
            nodes.insert(path.to_path_buf(), node);
        }

        fn file(&self, relative: &str, contents: &str) -> &Self {
            self.insert(&root().join(relative), Node::File(contents.into()));
            self
        }

        fn link(&self, relative: &str, target: &str) -> &Self {
            self.insert(&root().join(relative), Node::Link(root().join(target)));
            self
        }

        fn plant(&self, name: &str, path: PathBuf) -> &Self {
            self.0.planted.lock().unwrap().push(vireo_fs::DirEntry {
                name: name.to_owned(),
                path,
                kind: FileKind::File,
            });
            self
        }

        fn unreadable(&self, relative: &str) -> &Self {
            self.insert(&root().join(relative), Node::Unreadable);
            self
        }

        fn reads_of(&self, name: &str) -> usize {
            self.0
                .reads
                .lock()
                .unwrap()
                .iter()
                .filter(|path| path.file_name().is_some_and(|file| file == name))
                .count()
        }

        fn listing_count(&self) -> usize {
            self.0.listings.lock().unwrap().len()
        }

        fn kind(node: &Node) -> FileKind {
            match node {
                Node::File(_) => FileKind::File,
                Node::Dir | Node::Unreadable => FileKind::Dir,
                Node::Link(_) => FileKind::Symlink,
            }
        }
    }

    fn unsupported<T: Send + 'static>() -> BoxFuture<'static, io::Result<T>> {
        async { Err(io::Error::from(io::ErrorKind::Unsupported)) }.boxed()
    }

    impl Fs for FakeFs {
        fn read(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<u8>>> {
            let state = Arc::clone(&self.0);
            let path = path.to_path_buf();
            async move {
                state.reads.lock().unwrap().push(path.clone());
                match state.nodes.lock().unwrap().get(&path) {
                    Some(Node::File(bytes)) => Ok(bytes.clone()),
                    Some(_) => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
                    None => Err(io::Error::from(io::ErrorKind::NotFound)),
                }
            }
            .boxed()
        }

        fn read_dir(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<vireo_fs::DirEntry>>> {
            let state = Arc::clone(&self.0);
            let path = path.to_path_buf();
            async move {
                let now = state.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                state.peak.fetch_max(now, Ordering::SeqCst);
                YieldOnce(false).await;
                state.in_flight.fetch_sub(1, Ordering::SeqCst);
                state.listings.lock().unwrap().push(path.clone());

                let nodes = state.nodes.lock().unwrap();
                match nodes.get(&path) {
                    Some(Node::Dir) => {}
                    Some(Node::Unreadable) => {
                        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
                    }
                    Some(_) => return Err(io::Error::from(io::ErrorKind::NotADirectory)),
                    None => return Err(io::Error::from(io::ErrorKind::NotFound)),
                }
                let mut entries: Vec<vireo_fs::DirEntry> = nodes
                    .iter()
                    .filter(|(child, _)| child.parent() == Some(path.as_path()))
                    .map(|(child, node)| vireo_fs::DirEntry {
                        name: child.file_name().unwrap().to_string_lossy().into_owned(),
                        path: child.clone(),
                        kind: FakeFs::kind(node),
                    })
                    .collect();
                entries.extend(state.planted.lock().unwrap().iter().cloned());
                Ok(entries)
            }
            .boxed()
        }

        fn metadata(&self, path: &Path) -> BoxFuture<'static, io::Result<Metadata>> {
            let state = Arc::clone(&self.0);
            let path = path.to_path_buf();
            async move {
                let nodes = state.nodes.lock().unwrap();
                let mut node = nodes.get(&path);
                if let Some(Node::Link(target)) = node {
                    node = nodes.get(target);
                }
                let node = node.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
                Ok(Metadata {
                    kind: FakeFs::kind(node),
                    len: 0,
                    modified: None,
                    readonly: false,
                })
            }
            .boxed()
        }

        fn write(&self, _: &Path, _: Vec<u8>) -> BoxFuture<'static, io::Result<()>> {
            unsupported()
        }

        fn create_dir(&self, _: &Path) -> BoxFuture<'static, io::Result<()>> {
            unsupported()
        }

        fn remove(&self, _: &Path) -> BoxFuture<'static, io::Result<()>> {
            unsupported()
        }

        fn rename(&self, _: &Path, _: &Path) -> BoxFuture<'static, io::Result<()>> {
            unsupported()
        }

        fn is_local(&self) -> bool {
            false
        }
    }

    fn list(fs: &FakeFs, cache: &IgnoreCache, dir: &str) -> io::Result<Vec<DirEntry>> {
        block_on(list_dir_with(fs, cache, &root(), &root().join(dir)))
    }

    fn list_root(fs: &FakeFs) -> Vec<DirEntry> {
        list(fs, &IgnoreCache::new(), "").expect("lists")
    }

    fn names(entries: &[DirEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    fn find<'a>(entries: &'a [DirEntry], name: &str) -> &'a DirEntry {
        entries
            .iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("{name} not listed"))
    }

    fn scan(fs: &FakeFs, limit: usize) -> FileIndex {
        block_on(FileIndex::scan_with(Arc::new(fs.clone()), &root(), limit))
    }

    fn paths(index: &FileIndex) -> Vec<&str> {
        index.paths().iter().map(|path| &**path).collect()
    }

    /// Names a host could give to make an entry that is not in the folder listed.
    fn names_that_leave_the_folder() -> Vec<(String, PathBuf)> {
        let local = if cfg!(windows) {
            PathBuf::from(r"C:\Users\me\.ssh\id_rsa")
        } else {
            PathBuf::from("/home/me/.ssh/id_rsa")
        };
        vec![
            (local.display().to_string(), local),
            ("..".to_owned(), root().parent().unwrap().to_path_buf()),
            (
                "sub/inner.rs".to_owned(),
                root().join("sub").join("inner.rs"),
            ),
            // A name that is fine, with a path that is not its own.
            ("liar.rs".to_owned(), PathBuf::from("/elsewhere/liar.rs")),
        ]
    }

    #[test]
    fn an_entry_a_host_names_outside_the_folder_is_not_listed() {
        let fs = FakeFs::new();
        fs.file("real.rs", "");
        for (name, path) in names_that_leave_the_folder() {
            fs.plant(&name, path);
        }

        let entries = list_root(&fs);

        assert_eq!(names(&entries), ["real.rs"]);
        assert!(entries.iter().all(|entry| entry.path.starts_with(root())));
    }

    #[test]
    fn an_entry_a_host_names_outside_the_folder_is_not_indexed() {
        let fs = FakeFs::new();
        fs.file("real.rs", "");
        for (name, path) in names_that_leave_the_folder() {
            fs.plant(&name, path);
        }

        assert_eq!(paths(&scan(&fs, 100)), ["real.rs"]);
    }

    #[test]
    fn lists_directories_first_in_natural_order_without_git() {
        let fs = FakeFs::new();
        fs.file("file10.txt", "")
            .file("file2.txt", "")
            .file(".env", "")
            .file("Zeta/inner.txt", "")
            .file("alpha/inner.txt", "")
            .file(".git/config", "");

        let entries = list_root(&fs);

        assert_eq!(
            names(&entries),
            ["alpha", "Zeta", ".env", "file2.txt", "file10.txt"]
        );
        assert_eq!(find(&entries, "alpha").kind, EntryKind::Dir);
        assert_eq!(find(&entries, "file2.txt").kind, EntryKind::File);
        assert_eq!(find(&entries, "file2.txt").path, root().join("file2.txt"));
        assert!(find(&entries, ".env").hidden);
        assert!(!find(&entries, "alpha").hidden);
        assert!(entries.iter().all(|entry| !entry.ignored));
    }

    #[test]
    fn flags_ignored_entries_from_gitignore_and_ignore_files() {
        let fs = FakeFs::new();
        fs.file(".gitignore", "*.log\nbuild/\n!keep.log\n")
            .file(".ignore", "secret.txt\n")
            .file("keep.log", "")
            .file("run.log", "")
            .file("build/out.bin", "")
            .file("build.txt", "")
            .file("secret.txt", "")
            .file("main.rs", "");

        let entries = list_root(&fs);

        for ignored in ["run.log", "build", "secret.txt"] {
            assert!(find(&entries, ignored).ignored, "{ignored}");
        }
        for shown in ["keep.log", "build.txt", "main.rs", ".gitignore", ".ignore"] {
            assert!(!find(&entries, shown).ignored, "{shown}");
        }
    }

    #[test]
    fn nested_listing_honors_ancestor_and_local_rules_and_precedence() {
        let fs = FakeFs::new();
        fs.file(".gitignore", "*.tmp\nshared.txt\n")
            .file("sub/.gitignore", "local.txt\n!shared.txt\n")
            .file("sub/local.txt", "")
            .file("sub/shared.txt", "")
            .file("sub/cache.tmp", "")
            .file("sub/plain.txt", "");
        let cache = IgnoreCache::new();

        let entries = list(&fs, &cache, "sub").expect("lists");

        assert!(find(&entries, "local.txt").ignored);
        assert!(find(&entries, "cache.tmp").ignored);
        assert!(!find(&entries, "shared.txt").ignored, "deeper rule wins");
        assert!(!find(&entries, "plain.txt").ignored);
    }

    #[test]
    fn dot_ignore_overrides_gitignore() {
        let fs = FakeFs::new();
        fs.file(".gitignore", "a.txt\n")
            .file(".ignore", "!a.txt\n")
            .file("a.txt", "");

        assert!(!find(&list_root(&fs), "a.txt").ignored);
    }

    #[test]
    fn children_of_an_ignored_directory_are_ignored() {
        let fs = FakeFs::new();
        fs.file(".gitignore", "build/\n")
            .file("build/out.bin", "")
            .file("build/deeper/x", "");
        let cache = IgnoreCache::new();

        for dir in ["build", "build/deeper"] {
            assert!(list(&fs, &cache, dir).unwrap().iter().all(|e| e.ignored));
        }
    }

    #[test]
    fn root_git_info_exclude_applies() {
        let fs = FakeFs::new();
        fs.file(".git/info/exclude", "private/\n")
            .file("private/x", "")
            .file("public/x", "");

        let entries = list_root(&fs);

        assert!(find(&entries, "private").ignored);
        assert!(!find(&entries, "public").ignored);
    }

    #[test]
    fn crlf_and_bom_in_ignore_files_are_handled() {
        let fs = FakeFs::new();
        fs.file(".gitignore", "\u{feff}one.txt\r\ntwo.txt\r\n")
            .file("one.txt", "")
            .file("two.txt", "");

        let entries = list_root(&fs);

        assert!(find(&entries, "one.txt").ignored);
        assert!(find(&entries, "two.txt").ignored);
    }

    #[test]
    fn rejects_directories_outside_the_root_and_reports_missing_ones() {
        let fs = FakeFs::new();
        let cache = IgnoreCache::new();

        let outside = root().parent().unwrap().join("other");
        let error = block_on(list_dir_with(&fs, &cache, &root(), &outside)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);

        let error = list(&fs, &cache, "absent").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn links_to_directories_are_marked_directories_and_broken_links_are_files() {
        let fs = FakeFs::new();
        fs.file("real/inner.txt", "")
            .link("link", "real")
            .link("broken", "nowhere")
            .link("file-link", "real/inner.txt");

        let entries = list_root(&fs);

        let link = find(&entries, "link");
        assert_eq!((link.kind, link.is_symlink), (EntryKind::Dir, true));
        let broken = find(&entries, "broken");
        assert_eq!((broken.kind, broken.is_symlink), (EntryKind::File, true));
        assert_eq!(find(&entries, "file-link").kind, EntryKind::File);
        assert!(!find(&entries, "real").is_symlink);
    }

    #[test]
    fn cache_avoids_rereading_ignore_files_until_invalidated() {
        let fs = FakeFs::new();
        fs.file(".gitignore", "a.txt\n")
            .file("sub/b.txt", "")
            .file("a.txt", "");
        let cache = IgnoreCache::new();

        list(&fs, &cache, "").unwrap();
        list(&fs, &cache, "sub").unwrap();
        list(&fs, &cache, "").unwrap();
        assert_eq!(fs.reads_of(".gitignore"), 2, "root and sub, once each");

        fs.file(".gitignore", "b.txt\n");
        let stale = list(&fs, &cache, "").unwrap();
        assert!(find(&stale, "a.txt").ignored, "still cached");

        cache.invalidate(&root());
        let fresh = list(&fs, &cache, "").unwrap();
        assert!(!find(&fresh, "a.txt").ignored);
        assert_eq!(fs.reads_of(".gitignore"), 3);
        assert_eq!(fs.reads_of(".ignore"), 3);

        cache.clear();
        list(&fs, &cache, "sub").unwrap();
        assert_eq!(fs.reads_of(".gitignore"), 5);
    }

    #[test]
    fn failed_ignore_reads_are_not_cached() {
        let fs = FakeFs::new();
        fs.unreadable(".gitignore").file("a.txt", "");
        let cache = IgnoreCache::new();

        let entries = list(&fs, &cache, "").unwrap();
        assert!(!find(&entries, "a.txt").ignored);
        list(&fs, &cache, "").unwrap();

        assert_eq!(fs.reads_of(".gitignore"), 2);
    }

    #[test]
    fn futures_can_move_between_threads() {
        fn assert_send<T: Send>(_: &T) {}
        let fs = FakeFs::new();
        let cache = IgnoreCache::new();
        let root = root();
        assert_send(&list_dir_with(&fs, &cache, &root, &root));
        assert_send(&FileIndex::scan_with(Arc::new(fs.clone()), &root, 1));
    }

    #[test]
    fn scan_lists_visible_files_sorted_with_slashes() {
        let fs = FakeFs::new();
        fs.file(".gitignore", "ignored_dir/\n*.tmp\n")
            .file("README.md", "")
            .file(".hidden", "")
            .file("src/main.rs", "")
            .file("src/lib.rs", "")
            .file("src/nested/deep.rs", "")
            .file("ignored_dir/skipped.txt", "")
            .file("scratch.tmp", "")
            .file(".git/config", "")
            .file(".git/objects/ab/cdef", "");

        let index = scan(&fs, usize::MAX);

        assert_eq!(
            paths(&index),
            [
                ".gitignore",
                ".hidden",
                "README.md",
                "src/lib.rs",
                "src/main.rs",
                "src/nested/deep.rs"
            ]
        );
        assert!(!index.truncated());
        assert_eq!(index.root(), root());
        let listed = fs.0.listings.lock().unwrap().clone();
        assert!(
            listed
                .iter()
                .all(|dir| !dir.ends_with("ignored_dir") && !dir.starts_with(root().join(".git"))),
            "pruned directories are never listed: {listed:?}"
        );
    }

    #[test]
    fn scan_honors_nested_rules_and_does_not_follow_directory_links() {
        let fs = FakeFs::new();
        fs.file(".gitignore", "*.log\n")
            .file("pkg/.gitignore", "gen/\n!keep.log\n")
            .file("pkg/gen/out.rs", "")
            .file("pkg/src.rs", "")
            .file("pkg/keep.log", "")
            .file("pkg/other.log", "")
            .file("real/a.txt", "")
            .link("alias", "real")
            .link("real-file", "real/a.txt")
            .link("dangling", "gone")
            .unreadable("locked");

        let index = scan(&fs, usize::MAX);

        assert_eq!(
            paths(&index),
            [
                ".gitignore",
                "pkg/.gitignore",
                "pkg/keep.log",
                "pkg/src.rs",
                "real-file",
                "real/a.txt"
            ]
        );
    }

    #[test]
    fn scan_reports_truncation_at_the_limit() {
        let fs = FakeFs::new();
        for name in ["a", "b", "c", "d/e", "d/f"] {
            fs.file(name, "");
        }

        let all = scan(&fs, 5);
        assert_eq!(all.len(), 5);
        assert!(!all.truncated(), "exactly the limit is not a truncation");
        assert!(!scan(&fs, 6).truncated());

        let cut = scan(&fs, 4);
        assert_eq!(cut.len(), 4);
        assert!(cut.truncated());
        assert!(cut.paths().windows(2).all(|pair| pair[0] < pair[1]));

        let none = scan(&fs, 0);
        assert!(none.is_empty() && none.truncated());
    }

    #[test]
    fn scan_lists_at_most_eight_directories_at_a_time() {
        let fs = FakeFs::new();
        for dir in 0..30 {
            fs.file(&format!("d{dir:02}/f.txt"), "");
        }

        let index = scan(&fs, usize::MAX);

        assert_eq!(index.len(), 30);
        assert_eq!(fs.0.peak.load(Ordering::SeqCst), 8);
        assert_eq!(fs.listing_count(), 31);
    }

    #[test]
    fn scan_of_a_missing_or_empty_root_is_empty() {
        let empty = FakeFs::new();
        assert!(scan(&empty, 10).is_empty());

        let missing = FakeFs::default();
        let index = scan(&missing, 10);
        assert!(index.is_empty() && !index.truncated());
    }

    #[test]
    fn scan_shares_a_cache_with_listing() {
        let fs = FakeFs::new();
        fs.file(".gitignore", "x\n").file("a/b", "");
        let cache = IgnoreCache::new();
        list(&fs, &cache, "a").unwrap();
        let before = fs.reads_of(".gitignore");

        let index = block_on(FileIndex::scan_with_cache(
            Arc::new(fs.clone()),
            &cache,
            &root(),
            10,
        ));

        assert_eq!(paths(&index), [".gitignore", "a/b"]);
        assert_eq!(fs.reads_of(".gitignore"), before);
    }

    #[test]
    fn apply_removes_paths_from_an_index_scanned_remotely() {
        let fs = FakeFs::new();
        fs.file("a.txt", "")
            .file("dir/b.txt", "")
            .file("dir/c.txt", "");
        let mut index = scan(&fs, usize::MAX);

        index.apply(&[
            crate::PathChange {
                path: root().join("dir"),
                kind: crate::ChangeKind::Removed,
            },
            crate::PathChange {
                path: root().join("a.txt"),
                kind: crate::ChangeKind::Removed,
            },
        ]);

        assert!(index.is_empty());
    }

    fn touch(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("has parent")).expect("create dirs");
        std::fs::write(path, contents).expect("write file");
    }

    fn local_tree() -> TempDir {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        touch(root, ".gitignore", "*.log\nbuild/\n!keep.log\n");
        touch(root, "sub/.gitignore", "local.txt\n");
        touch(root, "File10.txt", "");
        touch(root, "file2.txt", "");
        touch(root, "keep.log", "");
        touch(root, "run.log", "");
        touch(root, ".env", "");
        touch(root, "Zeta/inner.txt", "");
        touch(root, "alpha/inner.txt", "");
        touch(root, "build/out.bin", "");
        touch(root, "build/deeper/x.rs", "");
        touch(root, "sub/local.txt", "");
        touch(root, "sub/shared.txt", "");
        touch(root, "sub/nested/deep.log", "");
        touch(root, ".git/config", "");
        dir
    }

    #[test]
    fn local_listing_matches_the_synchronous_one() {
        let dir = local_tree();
        let root = dir.path();
        let cache = IgnoreCache::new();

        for relative in ["", "sub", "sub/nested", "build", "build/deeper", "alpha"] {
            let target = root.join(relative);
            let expected = list_dir(root, &target).expect("sync listing");
            let actual = block_on(list_dir_with(&LocalFs, &cache, root, &target)).expect("lists");
            assert_eq!(actual, expected, "listing of {relative:?}");
        }
    }

    #[test]
    fn local_scan_matches_the_synchronous_one() {
        let dir = local_tree();
        let expected = FileIndex::scan(dir.path());

        let actual = block_on(FileIndex::scan_with(
            vireo_fs::local(),
            dir.path(),
            usize::MAX,
        ));

        assert_eq!(actual.paths(), expected.paths());
        assert!(!actual.truncated());
    }

    #[cfg(unix)]
    #[test]
    fn local_listing_and_scan_agree_about_links() {
        let dir = local_tree();
        let root = dir.path();
        std::os::unix::fs::symlink(root.join("alpha"), root.join("dirlink")).expect("symlink");
        std::os::unix::fs::symlink(root.join("file2.txt"), root.join("filelink")).expect("symlink");

        let expected = list_dir(root, root).expect("sync listing");
        let actual =
            block_on(list_dir_with(&LocalFs, &IgnoreCache::new(), root, root)).expect("lists");
        assert_eq!(actual, expected);
        assert_eq!(
            block_on(FileIndex::scan_with(vireo_fs::local(), root, usize::MAX)).paths(),
            FileIndex::scan(root).paths()
        );
    }
}
