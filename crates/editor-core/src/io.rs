use std::sync::Arc;

use crate::{LineEnding, ReadProgress};
use ropey::{Rope, RopeBuilder};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::str;
use std::sync::atomic::{AtomicU64, Ordering};

/// Large enough to amortize syscalls, small enough to keep peak memory
/// close to a single copy of the file.
const CHUNK_SIZE: usize = 8 * 1024 * 1024;
const WRITE_BUFFER_SIZE: usize = 1024 * 1024;
const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// Text read from disk, normalized to `\n` line breaks.
#[derive(Debug, Clone)]
pub struct LoadedText {
    /// The content with every line break converted to `\n`.
    pub rope: Rope,
    /// The dominant line ending of the file, restored on save.
    pub line_ending: LineEnding,
    /// Whether the file started with a UTF-8 byte order mark.
    pub bom: bool,
}

/// Failure to load a file.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The file could not be opened or read.
    #[error("cannot read {}: {source}", path.display())]
    Io {
        /// The file being read.
        path: PathBuf,
        /// The underlying error.
        source: io::Error,
    },
    /// The file is not UTF-8; other encodings are not supported yet.
    #[error("{} is not valid UTF-8 (invalid byte at offset {offset})", path.display())]
    InvalidUtf8 {
        /// The file being read.
        path: PathBuf,
        /// Byte offset of the first invalid sequence.
        offset: usize,
    },
}

/// Failure to save a file.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    /// The target is marked read-only.
    #[error("{} is read-only", path.display())]
    ReadOnly {
        /// The file being written.
        path: PathBuf,
    },
    /// The file could not be written.
    #[error("cannot write {}: {source}", path.display())]
    Io {
        /// The file being written.
        path: PathBuf,
        /// The underlying error.
        source: io::Error,
    },
    /// Only the start of the file has been read; writing that would lose the rest.
    #[error("{} is still being read and cannot be saved yet", path.display())]
    StillLoading {
        /// The file being written.
        path: PathBuf,
    },
}

/// Incremental UTF-8 decoder and line-break normalizer.
///
/// State that straddles chunk boundaries (a split character, a trailing `\r`,
/// a split BOM) is carried over so any chunking yields the same result.
struct Decoder {
    builder: RopeBuilder,
    carry: Vec<u8>,
    consumed: usize,
    at_start: bool,
    bom: bool,
    pending_cr: bool,
    newlines: usize,
    crlf: usize,
}

impl Decoder {
    fn new() -> Self {
        Self {
            builder: RopeBuilder::new(),
            carry: Vec::new(),
            consumed: 0,
            at_start: true,
            bom: false,
            pending_cr: false,
            newlines: 0,
            crlf: 0,
        }
    }

    /// Feeds the next bytes; the error is the offset of invalid UTF-8.
    fn push(&mut self, bytes: &[u8]) -> Result<(), usize> {
        if self.carry.is_empty() {
            let used = self.consume(bytes)?;
            self.carry.extend_from_slice(&bytes[used..]);
        } else {
            let mut joined = std::mem::take(&mut self.carry);
            joined.extend_from_slice(bytes);
            let used = self.consume(&joined)?;
            joined.drain(..used);
            self.carry = joined;
        }
        Ok(())
    }

    /// Decodes the longest valid prefix and returns how many bytes it used.
    fn consume(&mut self, mut bytes: &[u8]) -> Result<usize, usize> {
        let mut skipped = 0;
        if self.at_start {
            if bytes.len() < BOM.len() && BOM.starts_with(bytes) {
                return Ok(0);
            }
            self.at_start = false;
            if bytes.starts_with(&BOM) {
                self.bom = true;
                bytes = &bytes[BOM.len()..];
                skipped = BOM.len();
            }
        }
        let valid = match str::from_utf8(bytes) {
            Ok(text) => {
                self.append(text);
                bytes.len()
            }
            Err(error) if error.error_len().is_none() => {
                let valid = error.valid_up_to();
                if let Ok(text) = str::from_utf8(&bytes[..valid]) {
                    self.append(text);
                }
                valid
            }
            Err(error) => return Err(self.consumed + skipped + error.valid_up_to()),
        };
        self.consumed += skipped + valid;
        Ok(skipped + valid)
    }

    fn append(&mut self, mut text: &str) {
        if self.pending_cr {
            self.pending_cr = false;
            self.builder.append("\n");
            if let Some(rest) = text.strip_prefix('\n') {
                self.newlines += 1;
                self.crlf += 1;
                text = rest;
            }
        }
        if let Some(rest) = text.strip_suffix('\r') {
            self.pending_cr = true;
            text = rest;
        }
        self.newlines += count_newlines(text);
        if text.contains('\r') {
            self.crlf += text.matches("\r\n").count();
            self.builder.append(&LineEnding::normalize(text));
        } else {
            self.builder.append(text);
        }
    }

    fn finish(mut self) -> Result<LoadedText, usize> {
        if !self.carry.is_empty() {
            return Err(self.consumed);
        }
        if self.pending_cr {
            self.builder.append("\n");
        }
        let lf = self.newlines - self.crlf;
        let line_ending = match (self.newlines, self.crlf > lf) {
            (0, _) => LineEnding::native(),
            (_, true) => LineEnding::CrLf,
            _ => LineEnding::Lf,
        };
        Ok(LoadedText {
            rope: self.builder.finish(),
            line_ending,
            bom: self.bom,
        })
    }
}

fn count_newlines(text: &str) -> usize {
    text.bytes().filter(|&byte| byte == b'\n').count()
}

/// Decodes file content already in memory, as [`load`] would after reading it.
///
/// `path` only labels errors; nothing is read from it. This lets files that
/// come from a remote file system be opened without touching the disk.
pub fn decode(bytes: &[u8], path: &Path) -> Result<LoadedText, LoadError> {
    let invalid = |offset| LoadError::InvalidUtf8 {
        path: path.to_path_buf(),
        offset,
    };
    let mut decoder = Decoder::new();
    decoder.push(bytes).map_err(invalid)?;
    decoder.finish().map_err(invalid)
}

/// Reads the whole file, streaming it into a rope in large chunks.
pub fn load(path: &Path) -> Result<LoadedText, LoadError> {
    load_chunked(path, CHUNK_SIZE, None)
}

/// Like [`load`], noting in `progress` how much of the file has been read as it goes. The
/// reading stops, with an error, once `progress` is held by no one but the reader: nothing shows
/// the text it is making any more.
pub fn load_observed(path: &Path, progress: &Arc<ReadProgress>) -> Result<LoadedText, LoadError> {
    load_chunked(path, CHUNK_SIZE, Some(progress))
}

/// Reads roughly the first `max_bytes` of the file, cut at a line boundary
/// when possible, so the first screen can be shown before [`load`] finishes.
pub fn load_preview(path: &Path, max_bytes: usize) -> Result<LoadedText, LoadError> {
    let limit = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(limit).read_to_end(&mut bytes))
        .map_err(|source| LoadError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    if bytes.len() > max_bytes {
        bytes.truncate(max_bytes);
        let end = match bytes.iter().rposition(|&byte| byte == b'\n') {
            Some(newline) => newline + 1,
            None => match str::from_utf8(&bytes) {
                Err(error) if error.error_len().is_none() => error.valid_up_to(),
                _ => bytes.len(),
            },
        };
        bytes.truncate(end);
    }
    decode(&bytes, path)
}

fn load_chunked(
    path: &Path,
    chunk_size: usize,
    progress: Option<&Arc<ReadProgress>>,
) -> Result<LoadedText, LoadError> {
    let io_error = |source| LoadError::Io {
        path: path.to_path_buf(),
        source,
    };
    let invalid = |offset| LoadError::InvalidUtf8 {
        path: path.to_path_buf(),
        offset,
    };
    let mut file = File::open(path).map_err(io_error)?;
    let mut buffer = vec![0; chunk_size];
    let mut decoder = Decoder::new();
    loop {
        if progress.is_some_and(|progress| Arc::strong_count(progress) == 1) {
            return Err(io_error(io::Error::other(
                "nothing is waiting for the file",
            )));
        }
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                decoder.push(&buffer[..read]).map_err(invalid)?;
                if let Some(progress) = progress {
                    progress.advance(read);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(io_error(error)),
        }
    }
    decoder.finish().map_err(invalid)
}

/// Atomically replaces `path` with `rope`, written with `line_ending` and an
/// optional BOM.
///
/// The content goes to a temporary file next to the target first, so a crash
/// or a full disk never leaves a truncated file behind.
pub fn save(path: &Path, rope: &Rope, line_ending: LineEnding, bom: bool) -> Result<(), SaveError> {
    let io_error = |source| SaveError::Io {
        path: path.to_path_buf(),
        source,
    };
    let permissions = match fs::metadata(path) {
        Ok(metadata) => Some(metadata.permissions()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(io_error(error)),
    };
    if permissions.as_ref().is_some_and(fs::Permissions::readonly) {
        return Err(SaveError::ReadOnly {
            path: path.to_path_buf(),
        });
    }
    let (temp, file) = create_temp(path, permissions.as_ref()).map_err(io_error)?;
    let result = write_temp(file, rope, line_ending, bom, permissions)
        .and_then(|()| fs::rename(&temp, path));
    if let Err(error) = result {
        // Best effort: the original error is the one worth reporting.
        let _ = fs::remove_file(&temp);
        return Err(io_error(error));
    }
    Ok(())
}

/// The bytes [`save`] writes for `rope`: `line_ending` breaks and an optional
/// BOM.
pub fn encode(rope: &Rope, line_ending: LineEnding, bom: bool) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(rope.len_bytes() + BOM.len());
    // Writing to a Vec cannot fail.
    let _ = write_content(&mut bytes, rope, line_ending, bom);
    bytes
}

/// Tells the temporary files of saves of the same file apart.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// How many names are tried for a temporary file before giving up.
const TEMP_TRIES: usize = 16;

/// Makes a new temporary file next to `path`, and returns where it is and the
/// open file. A name that is taken, which another user of the folder may have
/// taken on purpose, is not written through: the next one is tried. The file
/// is made with the access the original has, never wider, so that what is
/// written into it cannot be read by someone the original keeps out.
fn create_temp(path: &Path, permissions: Option<&fs::Permissions>) -> io::Result<(PathBuf, File)> {
    let numbers =
        std::iter::repeat_with(|| TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)).take(TEMP_TRIES);
    create_temp_named(path, permissions, numbers)
}

/// [`create_temp`] with the numbers that the names are made with.
fn create_temp_named(
    path: &Path,
    permissions: Option<&fs::Permissions>,
    numbers: impl IntoIterator<Item = u64>,
) -> io::Result<(PathBuf, File)> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        options.mode(permissions.map_or(0o666, |p| p.mode() & 0o777));
    }
    #[cfg(not(unix))]
    let _ = permissions;
    for number in numbers {
        let mut name = OsString::from(".");
        name.push(path.file_name().unwrap_or_default());
        name.push(format!(".vireo-tmp-{}-{number}", std::process::id()));
        let temp = path.with_file_name(name);
        match options.open(&temp) {
            Ok(file) => return Ok((temp, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no name was free for the temporary file",
    ))
}

pub(crate) fn write_content(
    writer: &mut impl Write,
    rope: &Rope,
    line_ending: LineEnding,
    bom: bool,
) -> io::Result<()> {
    if bom {
        writer.write_all(&BOM)?;
    }
    for chunk in rope.chunks() {
        match line_ending {
            LineEnding::Lf => writer.write_all(chunk.as_bytes())?,
            LineEnding::CrLf => {
                let mut rest = chunk;
                while let Some(newline) = rest.find('\n') {
                    writer.write_all(&rest.as_bytes()[..newline])?;
                    writer.write_all(b"\r\n")?;
                    rest = &rest[newline + 1..];
                }
                writer.write_all(rest.as_bytes())?;
            }
        }
    }
    Ok(())
}

fn write_temp(
    file: File,
    rope: &Rope,
    line_ending: LineEnding,
    bom: bool,
    permissions: Option<fs::Permissions>,
) -> io::Result<()> {
    let mut writer = BufWriter::with_capacity(WRITE_BUFFER_SIZE, file);
    write_content(&mut writer, rope, line_ending, bom)?;
    let file = writer
        .into_inner()
        .map_err(io::IntoInnerError::into_error)?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn write(dir: &tempfile::TempDir, bytes: &[u8]) -> PathBuf {
        let path = dir.path().join("file.txt");
        fs::write(&path, bytes).unwrap();
        path
    }

    fn load_str(bytes: &[u8], chunk: usize) -> LoadedText {
        let dir = tempfile::tempdir().unwrap();
        load_chunked(&write(&dir, bytes), chunk, None).unwrap()
    }

    #[test]
    fn loads_lf() {
        let loaded = load_str(b"a\nb\n", CHUNK_SIZE);
        assert_eq!(loaded.rope.to_string(), "a\nb\n");
        assert_eq!(loaded.line_ending, LineEnding::Lf);
        assert!(!loaded.bom);
    }

    #[test]
    fn loads_crlf() {
        let loaded = load_str(b"a\r\nb\r\n", CHUNK_SIZE);
        assert_eq!(loaded.rope.to_string(), "a\nb\n");
        assert_eq!(loaded.line_ending, LineEnding::CrLf);
    }

    #[test]
    fn mixed_endings_follow_the_majority_and_are_normalized() {
        let loaded = load_str(b"a\r\nb\r\nc\nd\re", CHUNK_SIZE);
        assert_eq!(loaded.rope.to_string(), "a\nb\nc\nd\ne");
        assert_eq!(loaded.line_ending, LineEnding::CrLf);
    }

    #[test]
    fn lone_cr_becomes_lf() {
        let loaded = load_str(b"a\rb\r", CHUNK_SIZE);
        assert_eq!(loaded.rope.to_string(), "a\nb\n");
        assert_eq!(loaded.line_ending, LineEnding::native());
    }

    #[test]
    fn empty_file() {
        let loaded = load_str(b"", CHUNK_SIZE);
        assert_eq!(loaded.rope.len_bytes(), 0);
        assert_eq!(loaded.line_ending, LineEnding::native());
    }

    #[test]
    fn no_trailing_newline() {
        let loaded = load_str(b"a\nb", CHUNK_SIZE);
        assert_eq!(loaded.rope.to_string(), "a\nb");
    }

    #[test]
    fn bom_is_stripped_and_remembered_even_when_split() {
        for chunk in [1, 2, 3, 4] {
            let loaded = load_str(b"\xEF\xBB\xBFhi\n", chunk);
            assert!(loaded.bom);
            assert_eq!(loaded.rope.to_string(), "hi\n");
        }
    }

    #[test]
    fn characters_and_crlf_split_at_chunk_boundaries() {
        let text = "é€😀\r\nλ\r\n\r\nz\r";
        for chunk in 1..=7 {
            let loaded = load_str(text.as_bytes(), chunk);
            assert_eq!(loaded.rope.to_string(), "é€😀\nλ\n\nz\n", "chunk {chunk}");
            assert_eq!(loaded.line_ending, LineEnding::CrLf);
        }
    }

    #[test]
    fn reports_invalid_utf8_offset() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, b"abc\xFFdef");
        for chunk in [1, 3, 4, CHUNK_SIZE] {
            let error = load_chunked(&path, chunk, None).unwrap_err();
            assert!(
                matches!(error, LoadError::InvalidUtf8 { offset: 3, .. }),
                "chunk {chunk}: {error}"
            );
        }
    }

    #[test]
    fn truncated_character_at_end_is_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, b"ab\xE2\x82");
        let error = load_chunked(&path, 8, None).unwrap_err();
        assert!(matches!(error, LoadError::InvalidUtf8 { offset: 2, .. }));
    }

    #[test]
    fn reading_counts_every_byte_it_takes_in() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, b"one\ntwo\nthree\n");
        let progress = Arc::new(ReadProgress::new(14));
        let shown = Arc::clone(&progress);
        let loaded = load_chunked(&path, 4, Some(&shown)).unwrap();
        assert_eq!(loaded.rope.to_string(), "one\ntwo\nthree\n");
        assert_eq!(progress.read(), 14);
        assert!((progress.fraction() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn reading_stops_when_nothing_shows_the_text_any_more() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, b"one\ntwo\nthree\n");
        let alone = Arc::new(ReadProgress::new(14));
        let error = load_chunked(&path, 4, Some(&alone)).unwrap_err();
        assert!(matches!(error, LoadError::Io { .. }), "{error}");
        assert_eq!(alone.read(), 0, "no byte was read for no one");
    }

    #[test]
    fn preview_cuts_at_last_complete_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, b"one\r\ntwo\r\nthree\r\n");
        let preview = load_preview(&path, 12).unwrap();
        assert_eq!(preview.rope.to_string(), "one\ntwo\n");
        assert_eq!(preview.line_ending, LineEnding::CrLf);
    }

    #[test]
    fn preview_without_newline_cuts_at_char_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, "aé€".as_bytes());
        assert_eq!(load_preview(&path, 3).unwrap().rope.to_string(), "aé");
        assert_eq!(load_preview(&path, 100).unwrap().rope.to_string(), "aé€");
    }

    #[test]
    fn preview_keeps_bom_flag() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, b"\xEF\xBB\xBFab\ncd\n");
        let preview = load_preview(&path, 7).unwrap();
        assert!(preview.bom);
        assert_eq!(preview.rope.to_string(), "ab\n");
    }

    #[test]
    fn missing_file_is_an_io_error() {
        let dir = tempfile::tempdir().unwrap();
        let error = load(&dir.path().join("nope")).unwrap_err();
        assert!(matches!(error, LoadError::Io { .. }));
        assert!(error.to_string().contains("nope"));
    }

    #[test]
    fn save_round_trips_line_endings_and_bom() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.txt");
        let rope = Rope::from_str("a\nb\n\nc");
        for (ending, bom, expected) in [
            (LineEnding::Lf, false, &b"a\nb\n\nc"[..]),
            (LineEnding::CrLf, true, &b"\xEF\xBB\xBFa\r\nb\r\n\r\nc"[..]),
        ] {
            save(&path, &rope, ending, bom).unwrap();
            assert_eq!(fs::read(&path).unwrap(), expected);
            let loaded = load(&path).unwrap();
            assert_eq!(loaded.rope.to_string(), "a\nb\n\nc");
            assert_eq!(loaded.bom, bom);
        }
    }

    #[test]
    fn save_replaces_content_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, b"old content that is longer");
        save(&path, &Rope::from_str("new"), LineEnding::Lf, false).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_temporary_name_that_is_taken_is_skipped_not_written_through() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        let victim = dir.path().join("victim");
        fs::write(&victim, "precious").unwrap();
        let (first, file) = create_temp_named(&path, None, [0]).unwrap();
        drop(file);
        fs::remove_file(&first).unwrap();
        std::os::unix::fs::symlink(&victim, &first).unwrap();

        let (second, mut file) = create_temp_named(&path, None, [0, 1]).unwrap();
        file.write_all(b"saved").unwrap();

        assert_ne!(first, second);
        assert_eq!(fs::read_to_string(&victim).unwrap(), "precious");
        assert_eq!(fs::read_to_string(&second).unwrap(), "saved");
    }

    #[cfg(unix)]
    #[test]
    fn a_temporary_file_has_no_more_access_than_the_original() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        let private = fs::Permissions::from_mode(0o600);
        let (temp, _file) = create_temp_named(&path, Some(&private), [0]).unwrap();
        assert_eq!(
            fs::metadata(&temp).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn save_refuses_read_only_target() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, b"keep");
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();

        let error = save(&path, &Rope::from_str("new"), LineEnding::Lf, false).unwrap_err();
        assert!(matches!(error, SaveError::ReadOnly { .. }));
        assert_eq!(fs::read_to_string(&path).unwrap(), "keep");

        // Writable again so the temp dir can be cleaned up on every platform.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();
    }

    #[test]
    fn save_failure_reports_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing-dir").join("f.txt");
        let error = save(&path, &Rope::from_str("x"), LineEnding::Lf, false).unwrap_err();
        assert!(matches!(error, SaveError::Io { .. }));
        assert!(error.to_string().contains("f.txt"));
    }

    #[test]
    fn decode_and_encode_match_load_and_save_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let cases: [&[u8]; 8] = [
            b"",
            b"a\nb\n",
            b"a\r\nb\r\n",
            b"\xEF\xBB\xBFa\nb",
            b"\xEF\xBB\xBFa\r\nb\r\n",
            b"a\r\nb\r\nc\nd\re",
            b"a\rb\r",
            "é€\r\n😀\r\n".as_bytes(),
        ];
        for bytes in cases {
            let path = write(&dir, bytes);
            let loaded = load(&path).unwrap();
            let decoded = decode(bytes, &path).unwrap();
            assert_eq!(decoded.rope, loaded.rope, "{bytes:?}");
            assert_eq!(decoded.line_ending, loaded.line_ending, "{bytes:?}");
            assert_eq!(decoded.bom, loaded.bom, "{bytes:?}");

            let encoded = encode(&decoded.rope, decoded.line_ending, decoded.bom);
            save(&path, &loaded.rope, loaded.line_ending, loaded.bom).unwrap();
            assert_eq!(encoded, fs::read(&path).unwrap(), "{bytes:?}");
        }
    }

    #[test]
    fn decode_reports_invalid_utf8_with_the_given_path() {
        let error = decode(b"abc\xFF", Path::new("remote/f.txt")).unwrap_err();
        assert!(matches!(error, LoadError::InvalidUtf8 { offset: 3, .. }));
        assert!(error.to_string().contains("f.txt"));
        let error = decode(b"ab\xE2\x82", Path::new("f")).unwrap_err();
        assert!(matches!(error, LoadError::InvalidUtf8 { offset: 2, .. }));
    }

    proptest! {
        #[test]
        fn chunked_load_matches_normalize_and_detect(
            parts in prop::collection::vec(
                prop::sample::select(vec!["a", "bc", "\n", "\r\n", "\r", "é", "€", "😀", " "]),
                0..60,
            ),
            chunk in 1usize..12,
        ) {
            let text: String = parts.concat();
            let loaded = load_str(text.as_bytes(), chunk);
            prop_assert_eq!(loaded.rope.to_string(), LineEnding::normalize(&text).into_owned());
            if text.contains('\n') {
                prop_assert_eq!(loaded.line_ending, LineEnding::detect(&text));
            }
        }
    }
}
