//! The git branch a block ran on, read away from the interface.
//!
//! A block keeps the branch its folder was on when its prompt appeared, so that a block of
//! before a checkout does not change with it. The folder's repository is remembered, and the
//! reading, two small files, is done on a thread of its own.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use vireo_terminal::Block;

/// How many of the newest blocks are asked for at a time: a terminal that shows many at once
/// has them for what they are, and not for a branch of their own.
const NEWEST: usize = 8;

/// A reading to make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Request {
    pub id: u64,
    pub folder: String,
    known: Lookup,
}

/// Whether the repository of a folder is known already.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Lookup {
    /// It has to be looked for.
    Needed,
    /// It was looked for: the folder of the repository, or none when there is not one.
    Done(Option<PathBuf>),
}

/// What a reading found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Found {
    root: Option<PathBuf>,
    branch: Option<String>,
}

#[derive(Default)]
pub(super) struct Branches {
    roots: HashMap<String, Option<PathBuf>>,
    found: HashMap<u64, Option<String>>,
    asked: HashSet<u64>,
}

impl Branches {
    /// The branch block `id` was on.
    pub(super) fn get(&self, id: u64) -> Option<&str> {
        self.found.get(&id)?.as_deref()
    }

    /// The readings the newest of `blocks` need, which are then taken as asked for.
    pub(super) fn requests(&mut self, blocks: &[Block]) -> Vec<Request> {
        let mut requests = Vec::new();
        for block in blocks.iter().rev().take(NEWEST) {
            let Some(folder) = &block.cwd else {
                continue;
            };
            if !self.asked.insert(block.id) {
                continue;
            }
            requests.push(Request {
                id: block.id,
                folder: folder.clone(),
                known: self
                    .roots
                    .get(folder)
                    .cloned()
                    .map_or(Lookup::Needed, Lookup::Done),
            });
        }
        requests
    }

    /// Keeps what a reading of `request` found.
    pub(super) fn store(&mut self, request: &Request, found: Found) {
        self.roots.insert(request.folder.clone(), found.root);
        self.found.insert(request.id, found.branch);
    }

    /// Forgets the blocks before `id`, which are gone.
    pub(super) fn forget_before(&mut self, id: u64) {
        self.found.retain(|key, _| *key >= id);
        self.asked.retain(|key| *key >= id);
    }
}

/// Reads the branch the folder of `request` is on.
pub(super) fn read(request: &Request) -> Found {
    let root = match &request.known {
        Lookup::Done(root) => root.clone(),
        Lookup::Needed => repository_of(Path::new(&request.folder)),
    };
    let branch = root.as_deref().and_then(vireo_git::current_branch);
    Found { root, branch }
}

/// Whether `folder` is on this computer. A share on another machine (`\\host\share`) or a device
/// name is not: Windows connects to the host to find out whether anything is there, and offers it
/// the user's credentials, and the folder is only what a program printed.
fn is_local(folder: &Path) -> bool {
    use std::path::{Component, Prefix};
    folder.is_absolute()
        && !matches!(
            folder.components().next(),
            Some(Component::Prefix(prefix))
                if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        )
}

/// The folder above `folder`, or it, that has a `.git`.
fn repository_of(folder: &Path) -> Option<PathBuf> {
    if !is_local(folder) {
        return None;
    }
    folder
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use vireo_terminal::BlockState;

    use super::*;

    fn block(id: u64, cwd: Option<&str>) -> Block {
        Block {
            id,
            state: BlockState::Prompt,
            cwd: cwd.map(str::to_owned),
            command: None,
            start: 0,
            output_start: 0,
            end: 1,
            input: None,
        }
    }

    #[test]
    fn the_branch_is_read_from_the_repository_above_the_folder() {
        let dir = tempfile::tempdir().expect("temporary folder");
        let git = dir.path().join(".git");
        fs::create_dir_all(&git).expect("git folder");
        fs::write(git.join("HEAD"), "ref: refs/heads/feature/blocks\n").expect("head");
        let inner = dir.path().join("src").join("deep");
        fs::create_dir_all(&inner).expect("inner folder");

        let found = read(&Request {
            id: 1,
            folder: inner.to_string_lossy().into_owned(),
            known: Lookup::Needed,
        });
        assert_eq!(found.branch.as_deref(), Some("feature/blocks"));
        assert_eq!(found.root.as_deref(), Some(dir.path()));
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_on_another_machine_is_not_looked_at() {
        for folder in [
            r"\\host\share\work",
            r"//host/share/work",
            r"\\?\UNC\host\share\work",
            r"\\.\pipe\work",
        ] {
            assert!(!is_local(Path::new(folder)), "{folder}");
            assert_eq!(repository_of(Path::new(folder)), None, "{folder}");
        }
        assert!(is_local(Path::new(r"C:\work")));
        assert!(is_local(Path::new(r"\\?\C:\work")));
    }

    #[test]
    fn a_folder_that_is_not_absolute_is_not_looked_at() {
        assert!(!is_local(Path::new("work/src")));
        assert_eq!(repository_of(Path::new("work/src")), None);
    }

    #[test]
    fn a_folder_outside_any_repository_has_no_branch() {
        let dir = tempfile::tempdir().expect("temporary folder");
        let found = read(&Request {
            id: 1,
            folder: dir.path().to_string_lossy().into_owned(),
            known: Lookup::Done(None),
        });
        assert_eq!(found.branch, None);
        assert_eq!(found.root, None);
    }

    #[test]
    fn each_block_is_asked_for_once_and_remembers_the_repository_of_its_folder() {
        let mut branches = Branches::default();
        let blocks = [block(1, Some("/a")), block(2, None), block(3, Some("/a"))];
        let first = branches.requests(&blocks);
        assert_eq!(first.iter().map(|r| r.id).collect::<Vec<_>>(), [3, 1]);
        assert!(first.iter().all(|request| request.known == Lookup::Needed));
        assert_eq!(branches.requests(&blocks), []);

        branches.store(
            &first[0],
            Found {
                root: Some(PathBuf::from("/a")),
                branch: Some("main".to_owned()),
            },
        );
        assert_eq!(branches.get(3), Some("main"));
        assert_eq!(branches.get(1), None);

        let next = branches.requests(&[block(4, Some("/a"))]);
        assert_eq!(next[0].known, Lookup::Done(Some(PathBuf::from("/a"))));
    }

    #[test]
    fn blocks_that_are_gone_are_forgotten() {
        let mut branches = Branches::default();
        let blocks = [block(1, Some("/a")), block(2, Some("/a"))];
        let requests = branches.requests(&blocks);
        for request in &requests {
            branches.store(
                request,
                Found {
                    root: None,
                    branch: Some("main".to_owned()),
                },
            );
        }
        branches.forget_before(2);
        assert_eq!(branches.get(1), None);
        assert_eq!(branches.get(2), Some("main"));
        assert_eq!(branches.requests(&blocks[1..]), []);
    }
}
