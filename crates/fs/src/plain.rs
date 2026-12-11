//! Reading and checking what a folder of someone else's can hold: a file that is really a file,
//! not a link to a device, a pipe or a file of another place.
//!
//! A repository can commit a link under any name, and a link is followed by `std::fs::read`
//! without a word: to a file the person keeps outside the project, to a device that never ends,
//! or to a network share. What the program reads or rewrites for the project, it does with these.

use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::Path;

/// Whether `path` is a regular file itself, not a link and not a device, a pipe or a folder.
pub fn is_plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

/// Whether `path` is a folder itself, not a link to one.
pub fn is_plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

/// The bytes of the regular file at `path`, at most `limit` of them.
///
/// # Errors
/// When the path is a link, or is not a regular file, or holds more than `limit` bytes, or cannot
/// be read.
pub fn read_plain(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    if !is_plain_file(path) {
        return Err(refused("is not a regular file"));
    }
    let file = File::open(path)?;
    // What was opened is looked at again: the path may have been swapped since it was checked.
    if !file.metadata()?.is_file() {
        return Err(refused("is not a regular file"));
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(refused("is too large"));
    }
    Ok(bytes)
}

/// [`read_plain`] as text.
///
/// # Errors
/// As [`read_plain`], and when the file is not UTF-8.
pub fn read_plain_string(path: &Path, limit: u64) -> io::Result<String> {
    String::from_utf8(read_plain(path, limit)?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Whether `path`, with every link in it followed, lies in `root`, with every link in it
/// followed. What of `path` is not made yet lies where the folder it will be made in is, so the
/// place a file would be written to can be asked about before it is. A root that cannot be
/// resolved has nothing inside.
pub fn is_inside(path: &Path, root: &Path) -> bool {
    let Ok(root) = fs::canonicalize(root) else {
        return false;
    };
    // The nearest folder of the path that exists says where the rest of it will be.
    let mut existing = path;
    let mut missing = Vec::new();
    let resolved = loop {
        match fs::canonicalize(existing) {
            Ok(resolved) => break resolved,
            Err(_) => match (existing.parent(), existing.file_name()) {
                (Some(parent), Some(name)) => {
                    missing.push(name);
                    existing = parent;
                }
                _ => return false,
            },
        }
    };
    missing
        .iter()
        .rev()
        .fold(resolved, |at, name| at.join(name))
        .starts_with(root)
}

fn refused(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("the file {what}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_regular_file_is_read_up_to_its_limit() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "hello").unwrap();
        assert_eq!(read_plain(&file, 5).unwrap(), b"hello");
        assert_eq!(read_plain_string(&file, 5).unwrap(), "hello");
        assert!(read_plain(&file, 4).is_err());
        assert!(read_plain(dir.path(), 100).is_err());
        assert!(read_plain(&dir.path().join("none"), 100).is_err());
    }

    #[test]
    fn what_is_not_text_is_refused_as_text() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.bin");
        fs::write(&file, [0xff, 0xfe]).unwrap();
        assert!(read_plain_string(&file, 10).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.txt");
        fs::write(&target, "secret").unwrap();
        let link = dir.path().join("link.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        let folder_link = dir.path().join("folder-link");
        std::os::unix::fs::symlink(&folder, &folder_link).unwrap();
        let endless = dir.path().join("endless");
        std::os::unix::fs::symlink("/dev/zero", &endless).unwrap();

        assert!(is_plain_file(&target));
        assert!(!is_plain_file(&link));
        assert!(read_plain(&link, 100).is_err());
        assert!(read_plain(&endless, 100).is_err());
        assert!(is_plain_dir(&folder));
        assert!(!is_plain_dir(&folder_link));
    }

    #[cfg(unix)]
    #[test]
    fn a_path_is_inside_a_root_by_where_it_leads() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let outside = dir.path().join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(root.join("in.txt"), "x").unwrap();
        fs::write(outside.join("out.txt"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("way")).unwrap();

        assert!(is_inside(&root.join("in.txt"), &root));
        assert!(!is_inside(&root.join("way").join("out.txt"), &root));
        assert!(!is_inside(&root.join("..").join("outside"), &root));
        // What is not made yet is where its folder is.
        assert!(is_inside(&root.join("missing").join("x.txt"), &root));
        assert!(!is_inside(&root.join("way").join("missing"), &root));
        assert!(!is_inside(&root.join("in.txt"), &root.join("none")));
    }
}
