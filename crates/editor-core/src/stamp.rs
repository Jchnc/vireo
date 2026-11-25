//! Telling that a file was changed by another program since a buffer read or
//! wrote it, so that saving does not silently replace those changes.
//!
//! What the disk held is noted as the file's modification time and size, which
//! cost a `stat` to check, and as a fingerprint of its content, which settles
//! the doubtful cases: a program that rewrote the same text, or a checkout that
//! touched the file, leaves the content as it was and is no conflict.
//!
//! The stamp does not read the disk itself where the caller can do it better:
//! a file on another machine is looked at through its file system, one `await`
//! at a time, and handed over as [`DiskFacts`] and, when those look different,
//! as its bytes. [`DiskStamp::changed`] is the same check made on this machine.

use std::fs;
use std::hash::Hasher as _;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ropey::Rope;

use crate::io::{decode, write_content};
use crate::line_ending::LineEnding;

/// What a file system says of a file without reading it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskFacts {
    /// When the file was last written, when the file system knows.
    pub modified: Option<SystemTime>,
    /// Its size in bytes.
    pub len: u64,
}

impl From<&fs::Metadata> for DiskFacts {
    fn from(metadata: &fs::Metadata) -> Self {
        Self {
            modified: metadata.modified().ok(),
            len: metadata.len(),
        }
    }
}

/// What looking at a file without reading it settles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskLook {
    /// As it was, or gone, or not one this buffer knows: nothing to lose.
    Unchanged,
    /// Different from what was noted; only its content tells whether it is
    /// someone else's change. See [`Buffer::disk_judge`](crate::Buffer::disk_judge).
    Doubtful,
}

/// What the disk held of one file when a buffer last read or wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiskStamp {
    /// The file the stamp is of: a buffer saved under another name knows
    /// nothing of what the new one holds.
    path: PathBuf,
    /// `None` for a file that was not there, as for one opened to be created:
    /// that it is there now is a change.
    facts: Option<DiskFacts>,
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
    /// `line_ending` and `bom`. `facts` is what the disk said of the file;
    /// taken before it was read, so that a change made while reading shows up
    /// as one.
    pub(crate) fn new(
        path: &Path,
        facts: DiskFacts,
        rope: &Rope,
        line_ending: LineEnding,
        bom: bool,
    ) -> Self {
        Self {
            path: path.to_path_buf(),
            facts: Some(facts),
            fingerprint: fingerprint(rope, line_ending, bom),
        }
    }

    /// The stamp of a file at `path` that is not there yet, for a buffer that
    /// holds what is to be written to it.
    pub(crate) fn absent(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            facts: None,
            fingerprint: fingerprint(&Rope::new(), LineEnding::native(), false),
        }
    }

    /// Makes the stamp one of the file at `path`, which the file the stamp is
    /// of was renamed to: the rename left the file as it was.
    pub(crate) fn follow(&mut self, path: &Path) {
        self.path = path.to_path_buf();
    }

    /// What `facts`, of the file at `path`, say against the stamp. `None` for
    /// a file that is gone or that cannot be looked at.
    pub(crate) fn look(&self, path: &Path, facts: Option<DiskFacts>) -> DiskLook {
        match (self.path == path, self.facts, facts) {
            // The stamp is not of this file, or the file is gone: a save
            // replaces nothing there.
            (false, ..) | (_, _, None) => DiskLook::Unchanged,
            (_, Some(noted), Some(now)) if noted == now => DiskLook::Unchanged,
            _ => DiskLook::Doubtful,
        }
    }

    /// Whether the file `bytes` were read from, which `look` found different,
    /// holds something else than the stamp noted and than `rope` would be
    /// written as: someone else's changes, which a save would replace.
    ///
    /// The stamp is brought up to date when the file only looks changed.
    pub(crate) fn judge(
        &mut self,
        facts: DiskFacts,
        bytes: &[u8],
        path: &Path,
        rope: &Rope,
        line_ending: LineEnding,
        bom: bool,
    ) -> bool {
        let Ok(disk) = decode(bytes, path) else {
            return true;
        };
        let on_disk = fingerprint(&disk.rope, disk.line_ending, disk.bom);
        if on_disk != self.fingerprint && on_disk != fingerprint(rope, line_ending, bom) {
            return true;
        }
        (self.facts, self.fingerprint) = (Some(facts), on_disk);
        false
    }

    /// Whether the file at `path` on this machine holds something else than
    /// the stamp noted, and than `rope` would be written as: someone else's
    /// changes, which a save would replace. A file that is gone, or cannot be
    /// read, or that the stamp is not of, is not a conflict.
    ///
    /// The stamp is brought up to date when the file only looks changed.
    pub(crate) fn changed(
        &mut self,
        path: &Path,
        rope: &Rope,
        line_ending: LineEnding,
        bom: bool,
    ) -> bool {
        let facts = fs::metadata(path)
            .ok()
            .map(|metadata| DiskFacts::from(&metadata));
        if self.look(path, facts) == DiskLook::Unchanged {
            return false;
        }
        let (Some(facts), Ok(bytes)) = (facts, fs::read(path)) else {
            return false;
        };
        self.judge(facts, &bytes, path, rope, line_ending, bom)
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

    fn typed(buffer: &mut Buffer, text: &str) {
        let end = buffer.len();
        buffer
            .edit([crate::Edit {
                range: end..end,
                text: text.into(),
            }])
            .unwrap();
    }

    fn facts_of(path: &Path) -> DiskFacts {
        (&fs::metadata(path).unwrap()).into()
    }

    #[test]
    fn a_file_that_appears_where_the_buffer_was_to_create_one_is_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.txt");
        let mut buffer = Buffer::default();
        buffer.note_disk(&path, None);
        typed(&mut buffer, "mine\n");
        // Nothing is there yet to replace.
        assert!(!buffer.changed_on_disk(&path));
        fs::write(&path, b"theirs\n").unwrap();
        assert!(buffer.changed_on_disk(&path));
        // Saving makes the file the buffer's own again.
        buffer.save(&path).unwrap();
        assert!(!buffer.changed_on_disk(&path));
    }

    #[test]
    fn a_file_that_appears_with_the_text_of_the_buffer_or_empty_is_no_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.txt");
        let mut buffer = Buffer::default();
        buffer.note_disk(&path, None);
        // No line break: the buffer would write the platform's own.
        typed(&mut buffer, "mine");
        fs::write(&path, b"").unwrap();
        assert!(
            !buffer.changed_on_disk(&path),
            "an empty file holds nothing"
        );
        rewrite(&path, b"mine", 5);
        assert!(!buffer.changed_on_disk(&path), "the same text is no change");
    }

    #[test]
    fn a_renamed_file_keeps_being_watched_under_its_new_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, b"one\n");
        let mut buffer = Buffer::open(&path).unwrap();
        let moved = dir.path().join("moved.txt");
        fs::rename(&path, &moved).unwrap();
        // Until it is told of the rename, the buffer knows nothing of the new name.
        assert!(!buffer.changed_on_disk(&moved));
        buffer.follow_rename(&moved);
        assert!(!buffer.changed_on_disk(&moved));
        rewrite(&moved, b"two\n", 5);
        assert!(buffer.changed_on_disk(&moved));
        // And knows nothing of the old one any more.
        assert!(!buffer.changed_on_disk(&path));
    }

    #[test]
    fn a_file_read_elsewhere_is_looked_at_by_what_its_file_system_says() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, b"one\n");
        let mut buffer = Buffer::default();
        buffer.note_disk(&path, Some(facts_of(&path)));
        assert_eq!(
            buffer.disk_look(&path, Some(facts_of(&path))),
            DiskLook::Unchanged
        );
        // A file that is gone, or that the buffer did not read, is nothing to protect.
        assert_eq!(buffer.disk_look(&path, None), DiskLook::Unchanged);
        let other = dir.path().join("other.txt");
        fs::write(&other, b"x").unwrap();
        assert_eq!(
            buffer.disk_look(&other, Some(facts_of(&other))),
            DiskLook::Unchanged
        );
        assert_eq!(
            Buffer::default().disk_look(&path, Some(facts_of(&path))),
            DiskLook::Unchanged
        );
        rewrite(&path, b"two\n", 5);
        assert_eq!(
            buffer.disk_look(&path, Some(facts_of(&path))),
            DiskLook::Doubtful
        );
    }

    #[test]
    fn what_a_file_system_read_back_settles_whether_it_is_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir, b"one\n");
        let mut buffer = Buffer::open(&path).unwrap();
        // Another program rewrote it: a conflict, however many times asked.
        rewrite(&path, b"two\n", 5);
        let facts = facts_of(&path);
        assert!(buffer.disk_judge(&path, facts, b"two\n"));
        assert!(buffer.disk_judge(&path, facts, b"two\n"));
        // Only touched: the stamp takes the new time and the next look is quiet.
        rewrite(&path, b"one\n", 10);
        let facts = facts_of(&path);
        assert_eq!(buffer.disk_look(&path, Some(facts)), DiskLook::Doubtful);
        assert!(!buffer.disk_judge(&path, facts, b"one\n"));
        assert_eq!(buffer.disk_look(&path, Some(facts)), DiskLook::Unchanged);
        // Bytes that are no text are a change too.
        assert!(buffer.disk_judge(&path, facts, b"\xFF"));
    }

    #[test]
    fn a_file_that_appears_on_another_file_system_is_judged_the_same() {
        let path = Path::new("/srv/new.txt");
        let facts = DiskFacts {
            modified: Some(SystemTime::now()),
            len: 7,
        };
        let mut buffer = Buffer::new("mine\n");
        buffer.note_disk(path, None);
        assert_eq!(buffer.disk_look(path, None), DiskLook::Unchanged);
        assert_eq!(buffer.disk_look(path, Some(facts)), DiskLook::Doubtful);
        assert!(buffer.disk_judge(path, facts, b"theirs\n"));
        assert!(!buffer.disk_judge(path, facts, b"mine\n"));
    }
}
