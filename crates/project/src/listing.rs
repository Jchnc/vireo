use std::cmp::Ordering;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::iter::Peekable;
use std::path::{Path, PathBuf};
use std::str::Chars;

use crate::walk;

/// Whether a listed entry is shown as a file or as an expandable directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    /// A regular file, or a symlink that does not point to a directory.
    File,
    /// A directory, or a symlink pointing to one (see [`DirEntry::is_symlink`]).
    Dir,
}

/// One child of a listed directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    /// File name without the parent path.
    pub name: String,
    /// Full path, `dir` joined with the name.
    pub path: PathBuf,
    /// File or directory; a symlink to a directory is a [`EntryKind::Dir`].
    pub kind: EntryKind,
    /// The entry itself is a symlink.
    pub is_symlink: bool,
    /// Matched by `.gitignore`, `.ignore`, `.git/info/exclude` or the global
    /// git excludes. The tree usually dims these instead of hiding them.
    pub ignored: bool,
    /// Dot-prefixed, or flagged hidden by the operating system.
    pub hidden: bool,
}

/// Lists the direct children of `dir` for the file tree.
///
/// Directories come first, then files, each in case-insensitive natural
/// order. `.git` is omitted and unreadable entries are skipped. Ignore files
/// are honored from `root` down to `dir`; nothing above `root` is consulted.
///
/// # Errors
///
/// Fails when `dir` is outside `root` or cannot be read.
pub fn list_dir(root: &Path, dir: &Path) -> io::Result<Vec<DirEntry>> {
    if !dir.starts_with(root) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "directory is outside the project root",
        ));
    }

    let not_ignored = not_ignored_names(root, dir);
    let mut entries = Vec::new();
    for item in fs::read_dir(dir)? {
        let Ok(item) = item else { continue };
        let file_name = item.file_name();
        if file_name == ".git" {
            continue;
        }
        let Ok(file_type) = item.file_type() else {
            continue;
        };
        let path = item.path();
        let is_symlink = file_type.is_symlink();
        let is_dir = if is_symlink {
            fs::metadata(&path).is_ok_and(|metadata| metadata.is_dir())
        } else {
            file_type.is_dir()
        };
        let name = file_name.to_string_lossy().into_owned();
        let hidden = name.starts_with('.') || item.metadata().is_ok_and(|m| has_hidden_flag(&m));
        entries.push(DirEntry {
            ignored: !not_ignored.contains(&file_name),
            kind: if is_dir {
                EntryKind::Dir
            } else {
                EntryKind::File
            },
            name,
            path,
            is_symlink,
            hidden,
        });
    }

    sort_entries(&mut entries);
    Ok(entries)
}

/// Orders `entries` as the file tree lists them: directories first, then
/// files, each in case-insensitive natural order.
pub fn sort_entries(entries: &mut [DirEntry]) {
    entries.sort_by(|a, b| {
        (a.kind == EntryKind::File)
            .cmp(&(b.kind == EntryKind::File))
            .then_with(|| natural_cmp(&a.name, &b.name))
    });
}

/// Names in `dir` that the ignore rules let through.
///
/// The walk starts at `root` so every ancestor's ignore files apply, but only
/// the ancestors of `dir` and its direct children are visited. Children of an
/// ignored `dir` are never yielded, so they all read as ignored.
fn not_ignored_names(root: &Path, dir: &Path) -> HashSet<OsString> {
    let target = dir.to_path_buf();
    let walker = walk::builder(root, {
        let target = target.clone();
        move |entry| target.starts_with(entry.path()) || entry.path().parent() == Some(&target)
    })
    .build();
    walker
        .filter_map(Result::ok)
        .filter(|entry| entry.path().parent() == Some(target.as_path()))
        .map(|entry| entry.file_name().to_owned())
        .collect()
}

#[cfg(windows)]
pub(crate) fn has_hidden_flag(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    metadata.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
}

#[cfg(not(windows))]
pub(crate) fn has_hidden_flag(_metadata: &fs::Metadata) -> bool {
    false
}

/// Case-insensitive order where digit runs compare by value, so `file2`
/// sorts before `file10`. Falls back to the raw names to stay a total order.
pub(crate) fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut a_chars = a.chars().peekable();
    let mut b_chars = b.chars().peekable();
    loop {
        match (a_chars.peek().copied(), b_chars.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let order = compare_numbers(&take_digits(&mut a_chars), &take_digits(&mut b_chars));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                a_chars.next();
                b_chars.next();
            }
        }
    }
}

fn take_digits(chars: &mut Peekable<Chars<'_>>) -> String {
    let mut digits = String::new();
    while let Some(digit) = chars.next_if(char::is_ascii_digit) {
        digits.push(digit);
    }
    digits
}

fn compare_numbers(a: &str, b: &str) -> Ordering {
    let a = a.trim_start_matches('0');
    let b = b.trim_start_matches('0');
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn touch(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().expect("has parent")).expect("create dirs");
        fs::write(path, contents).expect("write file");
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

    #[test]
    fn natural_order_compares_numbers_by_value() {
        let mut names = vec!["file10", "File2", "file1", "file02", "Zed", "alpha"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            ["alpha", "file1", "File2", "file02", "file10", "Zed"]
        );
    }

    #[test]
    fn lists_directories_first_in_natural_order_without_git() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        touch(root, "file10.txt", "");
        touch(root, "file2.txt", "");
        touch(root, ".env", "");
        touch(root, "Zeta/inner.txt", "");
        touch(root, "alpha/inner.txt", "");
        touch(root, ".git/config", "");

        let entries = list_dir(root, root).expect("lists");

        assert_eq!(
            names(&entries),
            ["alpha", "Zeta", ".env", "file2.txt", "file10.txt"]
        );
        assert_eq!(find(&entries, "alpha").kind, EntryKind::Dir);
        assert_eq!(find(&entries, "file2.txt").kind, EntryKind::File);
        assert_eq!(find(&entries, "file2.txt").path, root.join("file2.txt"));
    }

    #[test]
    fn flags_ignored_and_hidden_entries() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        touch(root, ".gitignore", "*.tmp\nbuild/\n");
        touch(root, "keep.txt", "");
        touch(root, "scratch.tmp", "");
        touch(root, "build/out.bin", "");
        touch(root, ".env", "");

        let entries = list_dir(root, root).expect("lists");

        assert!(find(&entries, "scratch.tmp").ignored);
        assert!(find(&entries, "build").ignored);
        assert!(!find(&entries, "keep.txt").ignored);
        assert!(!find(&entries, ".gitignore").ignored);
        assert!(find(&entries, ".env").hidden);
        assert!(!find(&entries, "keep.txt").hidden);
    }

    #[test]
    fn nested_listing_honors_parent_and_local_ignore_files() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        touch(root, ".gitignore", "*.tmp\n");
        touch(root, "sub/.gitignore", "local.txt\n");
        touch(root, "sub/local.txt", "");
        touch(root, "sub/shared.txt", "");
        touch(root, "sub/cache.tmp", "");

        let entries = list_dir(root, &root.join("sub")).expect("lists");

        assert!(find(&entries, "local.txt").ignored);
        assert!(find(&entries, "cache.tmp").ignored);
        assert!(!find(&entries, "shared.txt").ignored);
    }

    #[test]
    fn children_of_an_ignored_directory_are_ignored() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        touch(root, ".gitignore", "build/\n");
        touch(root, "build/out.bin", "");

        let entries = list_dir(root, &root.join("build")).expect("lists");

        assert!(find(&entries, "out.bin").ignored);
    }

    #[test]
    fn rejects_directories_outside_the_root() {
        let dir = TempDir::new().expect("temp dir");
        let other = TempDir::new().expect("temp dir");

        let error = list_dir(dir.path(), other.path()).expect_err("outside root");

        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn missing_directory_is_an_error() {
        let dir = TempDir::new().expect("temp dir");

        assert!(list_dir(dir.path(), &dir.path().join("absent")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_to_a_directory_is_a_marked_directory() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        touch(root, "real/inner.txt", "");
        std::os::unix::fs::symlink(root.join("real"), root.join("link")).expect("symlink");

        let entries = list_dir(root, root).expect("lists");

        let link = find(&entries, "link");
        assert_eq!(link.kind, EntryKind::Dir);
        assert!(link.is_symlink);
        assert!(!find(&entries, "real").is_symlink);
    }
}
