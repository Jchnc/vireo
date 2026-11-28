//! Opening many folders of the tree at once.
//!
//! Expanding everything under a folder must stay cheap on a project the size
//! of a monorepo, so the walk skips what [`is_noise`] names, stops at a depth
//! and at a count of folders and entries, and says when it stopped short.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use futures::future::join_all;
use vireo_fs::{FileKind, Fs};
use vireo_project::{DirEntry, EntryKind};

use super::tree::{NOISE, is_noise};

/// How far a walk goes before it leaves the rest closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Limits {
    /// Deepest folder opened, the one the walk starts in being level zero.
    pub depth: usize,
    /// Most folders opened.
    pub folders: usize,
    /// Most entries listed in all of them.
    pub entries: usize,
}

impl Limits {
    /// A few levels of a large project, opened in a blink.
    pub(super) const DEFAULT: Self = Self {
        depth: 8,
        folders: 400,
        entries: 20_000,
    };
}

/// The folders a walk opened, shallowest first, with what each holds.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Opened {
    pub folders: Vec<(PathBuf, Vec<DirEntry>)>,
    /// Some folder that would have been opened was left closed by a limit.
    pub stopped_short: bool,
}

/// Lists `start` and the folders below it, level by level.
///
/// Folders that are [`is_noise`] stay closed, and so do links to folders,
/// which may lead back up. When `start` is itself ignored, everything in it
/// reads as ignored, so only the folders named in [`NOISE`] stay closed:
/// whoever opens an ignored folder wants to see inside it.
pub(super) fn open_subtree(
    start: &Path,
    start_ignored: bool,
    list: &mut dyn FnMut(&Path) -> Vec<DirEntry>,
    limits: Limits,
) -> Opened {
    let mut opened = Opened::default();
    let mut entries = 0;
    let mut queue = VecDeque::from([(start.to_path_buf(), 0_usize)]);
    while let Some((dir, depth)) = queue.pop_front() {
        if opened.folders.len() >= limits.folders || entries >= limits.entries {
            opened.stopped_short = true;
            break;
        }
        let listing = list(&dir);
        entries += listing.len();
        for child in &listing {
            let passed_over = if start_ignored {
                NOISE.contains(&child.name.as_str())
            } else {
                is_noise(child)
            };
            if child.kind != EntryKind::Dir || child.is_symlink || passed_over {
                continue;
            }
            if depth < limits.depth {
                queue.push_back((child.path.clone(), depth + 1));
            } else {
                opened.stopped_short = true;
            }
        }
        opened.folders.push((dir, listing));
    }
    opened
}

/// The folders among `dirs` that `fs` says are there, in the order they came: the ones a layout
/// remembered as open, which may be gone since. They are asked together, as on a host each is a
/// round trip; a path that cannot be told to be a folder, for want of an answer too, is left out.
pub(super) async fn present_dirs(fs: &dyn Fs, dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    let answers = join_all(dirs.iter().map(|dir| fs.metadata(dir))).await;
    dirs.into_iter()
        .zip(answers)
        .filter(|(_, answer)| answer.as_ref().is_ok_and(|meta| meta.kind == FileKind::Dir))
        .map(|(dir, _)| dir)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::disk::Disk;
    use super::*;

    const ROOMY: Limits = Limits {
        depth: 10,
        folders: 100,
        entries: 1_000,
    };

    fn open(disk: &Disk, start: &str, start_ignored: bool, limits: Limits) -> Opened {
        open_subtree(
            Path::new(start),
            start_ignored,
            &mut |dir| disk.list(dir),
            limits,
        )
    }

    fn names(opened: &Opened) -> Vec<String> {
        opened
            .folders
            .iter()
            .map(|(dir, _)| dir.display().to_string().replace('\\', "/"))
            .collect()
    }

    fn project() -> Disk {
        let mut disk = Disk::default();
        disk.dir("app", "src");
        disk.dir("app", "docs");
        disk.dir("app", "target");
        disk.dir("app", "build").ignored = true;
        disk.file("app", "main.rs");
        disk.dir("app/src", "ui");
        disk.file("app/src", "lib.rs");
        disk.file("app/src/ui", "button.rs");
        disk.dir("app/target", "debug");
        disk.dir("app/build", "out");
        disk
    }

    #[test]
    fn folders_open_level_by_level_and_noise_stays_closed() {
        let opened = open(&project(), "app", false, ROOMY);

        assert_eq!(names(&opened), ["app", "app/src", "app/docs", "app/src/ui"]);
        assert!(!opened.stopped_short);
        // Every opened folder comes with its listing, files included.
        assert_eq!(opened.folders[0].1.len(), 5);
    }

    #[test]
    fn an_ignored_start_opens_what_is_inside_it() {
        let mut disk = project();
        disk.dir("app/build", "node_modules").ignored = true;
        disk.dir("app/build/out", "deep").ignored = true;

        let opened = open(&disk, "app/build", true, ROOMY);

        assert_eq!(
            names(&opened),
            ["app/build", "app/build/out", "app/build/out/deep"]
        );
    }

    #[test]
    fn the_depth_limit_leaves_deeper_folders_closed() {
        let opened = open(&project(), "app", false, Limits { depth: 1, ..ROOMY });

        assert_eq!(names(&opened), ["app", "app/src", "app/docs"]);
        assert!(opened.stopped_short);
    }

    #[test]
    fn the_folder_limit_keeps_the_shallow_ones() {
        let opened = open(
            &project(),
            "app",
            false,
            Limits {
                folders: 2,
                ..ROOMY
            },
        );

        assert_eq!(names(&opened), ["app", "app/src"]);
        assert!(opened.stopped_short);
    }

    #[test]
    fn the_entry_limit_stops_the_walk() {
        let opened = open(
            &project(),
            "app",
            false,
            Limits {
                entries: 5,
                ..ROOMY
            },
        );

        assert_eq!(names(&opened), ["app"]);
        assert!(opened.stopped_short);
    }

    #[test]
    fn links_to_folders_stay_closed() {
        let mut disk = Disk::default();
        disk.dir("app", "link").is_symlink = true;
        disk.file("app/link", "loop.txt");

        let opened = open(&disk, "app", false, ROOMY);

        assert_eq!(names(&opened), ["app"]);
        assert!(!opened.stopped_short);
    }

    #[test]
    fn only_the_folders_that_are_there_are_kept_in_order() {
        let temp = tempfile::tempdir().unwrap();
        let (src, docs) = (temp.path().join("src"), temp.path().join("docs"));
        std::fs::create_dir(&src).unwrap();
        std::fs::create_dir(&docs).unwrap();
        let file = temp.path().join("notes.txt");
        std::fs::write(&file, "x").unwrap();
        let gone = temp.path().join("gone");

        let kept = futures::executor::block_on(present_dirs(
            vireo_fs::local().as_ref(),
            vec![src.clone(), gone, file, docs.clone()],
        ));

        assert_eq!(kept, [src, docs]);
    }
}
