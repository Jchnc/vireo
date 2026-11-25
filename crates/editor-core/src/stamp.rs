//! Telling that a file was changed by another program since a buffer read or
//! wrote it, so that saving does not silently replace those changes.
//!
//! What the disk held is noted as the file's modification time and size, which
//! cost a `stat` to check, and as a fingerprint of its content, which settles
//! the doubtful cases: a program that rewrote the same text, or a checkout that
//! touched the file, leaves the content as it was and is no conflict.

use std::fs;
use std::hash::Hasher as _;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ropey::Rope;

use crate::io::{decode, write_content};
use crate::line_ending::LineEnding;

/// What the disk held of one file when a buffer last read or wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiskStamp {
    /// The file the stamp is of: a buffer saved under another name knows
    /// nothing of what the new one holds.
    path: PathBuf,
    modified: Option<SystemTime>,
    len: u64,
    /// A hash of the bytes the buffer's text is written as.
    fingerprint: u64,
}

/// Feeds what is written to a hash, so the bytes are never gathered.
struct Fingerprint(std::hash::DefaultHasher);

impl Write for Fingerprint {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A hash of the bytes a save writes for `rope`.
fn fingerprint(rope: &Rope, line_ending: LineEnding, bom: bool) -> u64 {
    let mut hash = Fingerprint(std::hash::DefaultHasher::new());
    // Hashing cannot fail.
    let _ = write_content(&mut hash, rope, line_ending, bom);
    hash.0.finish()
}

impl DiskStamp {
    /// The stamp of the file at `path`, which holds `rope` written with
    /// `line_ending` and `bom`. `metadata` is what the disk said of the file;
    /// taken before it was read, so that a change made while reading shows up
    /// as one. `None` when there is none, as for a file that is not there.
    pub(crate) fn new(
        path: &Path,
        metadata: Option<&fs::Metadata>,
        rope: &Rope,
        line_ending: LineEnding,
        bom: bool,
    ) -> Option<Self> {
        let metadata = metadata?;
        Some(Self {
            path: path.to_path_buf(),
            modified: metadata.modified().ok(),
            len: metadata.len(),
            fingerprint: fingerprint(rope, line_ending, bom),
        })
    }

    /// Whether the file at `path` holds something else than the stamp noted,
    /// and than `rope` would be written as: someone else's changes, which a
    /// save would replace. A file that is gone, or cannot be read, or that the
    /// stamp is not of, is not a conflict.
    ///
    /// The stamp is brought up to date when the file only looks changed.
    pub(crate) fn changed(
        &mut self,
        path: &Path,
        rope: &Rope,
        line_ending: LineEnding,
        bom: bool,
    ) -> bool {
        if self.path != path {
            return false;
        }
        let Ok(metadata) = fs::metadata(path) else {
            return false;
        };
        let (modified, len) = (metadata.modified().ok(), metadata.len());
        if (modified, len) == (self.modified, self.len) {
            return false;
        }
        let Ok(bytes) = fs::read(path) else {
            return false;
        };
        let Ok(disk) = decode(&bytes, path) else {
            return true;
        };
        let on_disk = fingerprint(&disk.rope, disk.line_ending, disk.bom);
        if on_disk != self.fingerprint && on_disk != fingerprint(rope, line_ending, bom) {
            return true;
        }
        (self.modified, self.len, self.fingerprint) = (modified, len, on_disk);
        false
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::buffer::Buffer;

    fn file(dir: &tempfile::TempDir, bytes: &[u8]) -> PathBuf {
        let path = dir.path().join("note.txt");
        fs::write(&path, bytes).unwrap();
        path
    }

    /// Writes `bytes` over `path` and moves its time on, so that the change shows
    /// even where the clock is coarse.
    fn rewrite(path: &Path, bytes: &[u8], seconds: u64) {
        fs::write(path, bytes).unwrap();
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(seconds))
            .unwrap();
    }

    #[test]
    fn a_file_nobody_touched_is_not_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, b"one\ntwo\n");
        let mut buffer = Buffer::open(&path).unwrap();
        assert!(!buffer.changed_on_disk(&path));
    }

    #[test]
    fn another_programs_edit_is_a_change_even_when_the_size_is_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, b"one\n");
        let mut buffer = Buffer::open(&path).unwrap();
        rewrite(&path, b"two\n", 5);
        assert!(buffer.changed_on_disk(&path));
        // Asking again does not forget it.
        assert!(buffer.changed_on_disk(&path));
    }

    #[test]
    fn a_rewrite_of_the_same_text_is_no_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, b"one\r\ntwo\r\n");
        let mut buffer = Buffer::open(&path).unwrap();
        rewrite(&path, b"one\r\ntwo\r\n", 5);
        assert!(!buffer.changed_on_disk(&path));
        // The stamp is current again, so the next look is a `stat`.
        assert!(!buffer.changed_on_disk(&path));
    }

    #[test]
    fn the_buffers_own_save_is_no_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, b"one\n");
        let mut buffer = Buffer::open(&path).unwrap();
        let end = buffer.len();
        buffer
            .edit([crate::Edit {
                range: end..end,
                text: "two\n".into(),
            }])
            .unwrap();
        buffer.save(&path).unwrap();
        assert!(!buffer.changed_on_disk(&path));
        rewrite(&path, b"three\n", 5);
        assert!(buffer.changed_on_disk(&path));
    }

    #[test]
    fn a_file_that_already_holds_the_buffers_text_is_no_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, b"one\n");
        let mut buffer = Buffer::open(&path).unwrap();
        let end = buffer.len();
        buffer
            .edit([crate::Edit {
                range: end..end,
                text: "two\n".into(),
            }])
            .unwrap();
        // The other program wrote exactly what this one is about to.
        rewrite(&path, b"one\ntwo\n", 5);
        assert!(!buffer.changed_on_disk(&path));
    }

    #[test]
    fn a_file_that_is_gone_a_new_name_and_a_buffer_never_read_are_no_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, b"one\n");
        let mut buffer = Buffer::open(&path).unwrap();
        let other = dir.path().join("other.txt");
        fs::write(&other, b"unrelated\n").unwrap();
        assert!(!buffer.changed_on_disk(&other));
        fs::remove_file(&path).unwrap();
        assert!(!buffer.changed_on_disk(&path));
        assert!(!Buffer::new("typed\n").changed_on_disk(&other));
    }

    #[test]
    fn reading_the_file_again_takes_the_new_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, b"one\n");
        let mut buffer = Buffer::open(&path).unwrap();
        rewrite(&path, b"two\n", 5);
        assert!(buffer.replace_with(Buffer::open(&path).unwrap()));
        assert!(!buffer.changed_on_disk(&path));
        // Also when the text turns out to be the same, as after a touch.
        rewrite(&path, b"two\n", 10);
        assert!(!buffer.replace_with(Buffer::open(&path).unwrap()));
        assert!(!buffer.changed_on_disk(&path));
    }
}
