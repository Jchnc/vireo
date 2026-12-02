//! Replacing the matches of a project search.
//!
//! A search lists the matching lines of each file. Replacing re-reads the
//! file and matches again on those lines, so a file that changed since the
//! search is skipped instead of being edited at stale positions.

use std::borrow::Cow;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::Path;

use ropey::Rope;
use vireo_editor_core::{
    Edit, FindError, FindQuery, LoadError, LoadedText, Replacer, SaveError, decode, encode, save,
};
use vireo_fs::Fs;

use crate::text::{LineMatch, MAX_LINE_BYTES, SearchQuery};

/// Why a replacement could not be made.
#[derive(Debug, thiserror::Error)]
pub enum ReplaceError {
    /// The search text is empty.
    #[error("the search text is empty")]
    EmptyQuery,
    /// The search pattern does not compile.
    #[error(transparent)]
    Pattern(#[from] FindError),
    /// The file no longer holds the lines the search found.
    #[error("changed since the search")]
    Changed,
    /// The file is not UTF-8, the only encoding that can be written back.
    #[error("is not valid UTF-8")]
    NotUtf8,
    /// Rewriting the file would normalize its irregular line endings.
    #[error("has mixed line endings")]
    MixedLineEndings,
    /// The file is marked read-only.
    #[error("is read-only")]
    ReadOnly,
    /// The file could not be read.
    #[error("could not be read: {0}")]
    Read(io::Error),
    /// The file could not be written.
    #[error("could not be written: {0}")]
    Write(io::Error),
}

impl From<LoadError> for ReplaceError {
    fn from(error: LoadError) -> Self {
        match error {
            LoadError::Io { source, .. } => Self::Read(source),
            LoadError::InvalidUtf8 { .. } => Self::NotUtf8,
        }
    }
}

impl From<SaveError> for ReplaceError {
    fn from(error: SaveError) -> Self {
        match error {
            SaveError::ReadOnly { .. } => Self::ReadOnly,
            SaveError::Io { source, .. } => Self::Write(source),
            // Replacements read a file whole; this cannot happen, and is said as a failure to
            // write if it ever does.
            SaveError::StillLoading { .. } => {
                Self::Write(io::Error::other("the file is still being read"))
            }
        }
    }
}

/// A search query paired with the text that replaces its matches.
///
/// A regular expression replacement expands `$1` and `${name}` and reads
/// `\n`, `\t` and `\\`, as in the editor's own replace.
#[derive(Debug, Clone)]
pub struct Replacement {
    replacer: Replacer,
}

impl Replacement {
    /// Compiles `query` with `replacement`.
    pub fn new(query: &SearchQuery, replacement: &str) -> Result<Self, ReplaceError> {
        let find = FindQuery {
            text: query.text.clone(),
            case_sensitive: query.case_sensitive,
            whole_word: query.whole_word,
            regex: query.regex,
        };
        let replacer = find
            .replacer(replacement)?
            .ok_or(ReplaceError::EmptyQuery)?;
        Ok(Self { replacer })
    }

    /// The text that would replace each of `ranges` in `line`, `None` for a
    /// range the query does not match there. `ranges` come from a search.
    #[must_use]
    pub fn preview(&self, line: &str, ranges: &[Range<usize>]) -> Vec<Option<String>> {
        ranges
            .iter()
            .map(|range| self.replacer.edit_at(line, range).map(|edit| edit.text))
            .collect()
    }

    /// The edits that replace every match on the `lines`, as byte edits of
    /// `rope` in order. `lines` are matching lines from a search, all of a
    /// file's or only some.
    ///
    /// Fails with [`ReplaceError::Changed`] when one of those lines is not
    /// what the search saw. `rope` holds `\n` line breaks, as editors do.
    pub fn plan(&self, rope: &Rope, lines: &[LineMatch]) -> Result<Vec<Edit>, ReplaceError> {
        let mut edits = Vec::new();
        for hit in lines {
            let row = hit.line as usize;
            if row >= rope.len_lines() {
                return Err(ReplaceError::Changed);
            }
            let start = rope.line_to_byte(row);
            let text = Cow::from(rope.line(row));
            let line = text.strip_suffix('\n').unwrap_or(&text);
            if !is_unchanged(hit, line) {
                return Err(ReplaceError::Changed);
            }
            edits.extend(self.replacer.edits(line).into_iter().map(|edit| Edit {
                range: edit.range.start + start..edit.range.end + start,
                text: edit.text,
            }));
        }
        Ok(edits)
    }

    /// Replaces on disk, in the file at `path`, as [`Replacement::plan`]
    /// would for its text. Returns how many replacements were made.
    ///
    /// The file keeps its line endings and byte order mark. A file whose
    /// line endings are mixed is refused, since writing it would unify them.
    pub fn replace_file(&self, path: &Path, lines: &[LineMatch]) -> Result<usize, ReplaceError> {
        let bytes = fs::read(path).map_err(ReplaceError::Read)?;
        let Some(rewrite) = self.rewrite(&bytes, path, lines)? else {
            return Ok(0);
        };
        save(
            path,
            &rewrite.rope,
            rewrite.loaded.line_ending,
            rewrite.loaded.bom,
        )?;
        Ok(rewrite.count)
    }

    /// Like [`replace_file`](Self::replace_file) for a file of any [`Fs`],
    /// such as one on another machine. The file system replaces the content
    /// as it does for every save.
    ///
    /// # Errors
    /// The same as [`replace_file`](Self::replace_file).
    pub async fn replace_file_on(
        &self,
        fs: &dyn Fs,
        path: &Path,
        lines: &[LineMatch],
    ) -> Result<usize, ReplaceError> {
        let metadata = fs.metadata(path).await.map_err(ReplaceError::Read)?;
        if metadata.readonly {
            return Err(ReplaceError::ReadOnly);
        }
        let bytes = fs.read(path).await.map_err(ReplaceError::Read)?;
        let Some(rewrite) = self.rewrite(&bytes, path, lines)? else {
            return Ok(0);
        };
        let content = encode(
            &rewrite.rope,
            rewrite.loaded.line_ending,
            rewrite.loaded.bom,
        );
        fs.write(path, content).await.map_err(ReplaceError::Write)?;
        Ok(rewrite.count)
    }

    /// The file's text after the replacements, or `None` when there is
    /// nothing to replace.
    fn rewrite(
        &self,
        bytes: &[u8],
        path: &Path,
        lines: &[LineMatch],
    ) -> Result<Option<Rewrite>, ReplaceError> {
        let loaded = decode(bytes, path)?;
        if encode(&loaded.rope, loaded.line_ending, loaded.bom) != bytes {
            return Err(ReplaceError::MixedLineEndings);
        }
        let edits = self.plan(&loaded.rope, lines)?;
        if edits.is_empty() {
            return Ok(None);
        }
        Ok(Some(Rewrite {
            rope: apply(&loaded.rope, &edits),
            count: edits.len(),
            loaded,
        }))
    }
}

/// A file's new text with how it is to be written.
struct Rewrite {
    rope: Rope,
    count: usize,
    /// The file as read, which says which line endings and byte order mark
    /// to keep.
    loaded: LoadedText,
}

/// Whether `line` is what the search delivered for `hit`. A long line was
/// delivered as a window, which only has to be found at the same place.
fn is_unchanged(hit: &LineMatch, line: &str) -> bool {
    if hit.offset == 0 && hit.text.len() < MAX_LINE_BYTES {
        return line == hit.text;
    }
    line.get(hit.offset..hit.offset + hit.text.len()) == Some(hit.text.as_str())
}

/// `rope` with `edits` applied. They must be in order and not overlap.
fn apply(rope: &Rope, edits: &[Edit]) -> Rope {
    let mut text = rope.to_string();
    for edit in edits.iter().rev() {
        text.replace_range(edit.range.clone(), &edit.text);
    }
    Rope::from_str(&text)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::text::{FileMatches, SearchOptions, search};

    fn query(text: &str) -> SearchQuery {
        SearchQuery {
            text: text.to_owned(),
            case_sensitive: false,
            whole_word: false,
            regex: false,
        }
    }

    fn found(dir: &Path, query: &SearchQuery) -> FileMatches {
        let files = Mutex::new(Vec::new());
        search(
            dir,
            query,
            &SearchOptions::default(),
            &AtomicBool::new(false),
            |file| files.lock().expect("lock").push(file),
        )
        .expect("search starts");
        let mut files = files.into_inner().expect("lock");
        assert_eq!(files.len(), 1, "one file matches");
        files.remove(0)
    }

    /// The text after replacing in all lines of `text` that match `query`.
    fn replaced(text: &str, query: &SearchQuery, replacement: &str) -> String {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("a.txt"), text).expect("write");
        let file = found(dir.path(), query);
        let rope = Rope::from_str(text);
        let edits = Replacement::new(query, replacement)
            .expect("compiles")
            .plan(&rope, &file.lines)
            .expect("plans");
        apply(&rope, &edits).to_string()
    }

    #[test]
    fn every_match_on_a_line_is_replaced() {
        assert_eq!(
            replaced("Foo foo\nbar\nFOO x\n", &query("foo"), "y"),
            "y y\nbar\ny x\n"
        );
    }

    #[test]
    fn case_sensitivity_limits_the_matches() {
        let sensitive = SearchQuery {
            case_sensitive: true,
            ..query("foo")
        };
        assert_eq!(replaced("Foo foo\n", &sensitive, "y"), "Foo y\n");
    }

    #[test]
    fn whole_word_leaves_longer_words_alone() {
        let whole = SearchQuery {
            whole_word: true,
            ..query("cat")
        };
        assert_eq!(
            replaced("cat concat cat.\n", &whole, "dog"),
            "dog concat dog.\n"
        );
    }

    #[test]
    fn regex_replacements_expand_captures() {
        let regex = SearchQuery {
            regex: true,
            ..query(r"(?P<key>\w+)=(\w+)")
        };
        assert_eq!(replaced("a=1 b=2\n", &regex, "$2:${key}"), "1:a 2:b\n");
        assert_eq!(replaced("a=1\n", &regex, r"$2\n$1"), "1\na\n");
    }

    #[test]
    fn literal_replacements_keep_dollars_and_backslashes() {
        assert_eq!(replaced("x.y\n", &query("x.y"), r"$1\n"), "$1\\n\n");
    }

    #[test]
    fn matches_beyond_the_displayed_window_are_replaced_too() {
        let line = format!("needle {} needle", "a".repeat(600));
        let text = format!("{line}\n");
        assert_eq!(
            replaced(&text, &query("needle"), "n"),
            format!("n {} n\n", "a".repeat(600))
        );
    }

    #[test]
    fn only_the_given_lines_are_replaced() {
        let dir = tempfile::tempdir().expect("temp dir");
        let text = "foo\nfoo\nfoo\n";
        fs::write(dir.path().join("a.txt"), text).expect("write");
        let search = query("foo");
        let file = found(dir.path(), &search);
        let edits = Replacement::new(&search, "bar")
            .expect("compiles")
            .plan(&Rope::from_str(text), &file.lines[1..2])
            .expect("plans");
        assert_eq!(
            apply(&Rope::from_str(text), &edits).to_string(),
            "foo\nbar\nfoo\n"
        );
    }

    #[test]
    fn a_line_that_changed_is_not_replaced() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("a.txt"), "foo\n").expect("write");
        let search = query("foo");
        let file = found(dir.path(), &search);
        let replacement = Replacement::new(&search, "bar").expect("compiles");
        for current in ["foo bar\n", "new\nfoo\n", ""] {
            let outcome = replacement.plan(&Rope::from_str(current), &file.lines);
            assert!(
                matches!(outcome, Err(ReplaceError::Changed)),
                "{current:?}: {outcome:?}"
            );
        }
    }

    #[test]
    fn previews_follow_the_matches_they_replace() {
        let regex = SearchQuery {
            regex: true,
            ..query(r"(\d+)px")
        };
        let replacement = Replacement::new(&regex, "${1}rem").expect("compiles");
        let line = "a 12px b 3px";
        assert_eq!(
            replacement.preview(line, &[2..6, 9..12, 0..1]),
            vec![Some("12rem".to_owned()), Some("3rem".to_owned()), None]
        );
    }

    #[test]
    fn invalid_queries_are_reported() {
        let broken = SearchQuery {
            regex: true,
            ..query("(")
        };
        assert!(matches!(
            Replacement::new(&broken, "x"),
            Err(ReplaceError::Pattern(_))
        ));
        assert!(matches!(
            Replacement::new(&query(""), "x"),
            Err(ReplaceError::EmptyQuery)
        ));
    }

    /// Replaces in the only file of a directory holding `content`.
    fn replace_on_disk(
        content: &[u8],
        query: &SearchQuery,
        replacement: &str,
    ) -> (Result<usize, ReplaceError>, Vec<u8>) {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("a.txt");
        fs::write(&path, content).expect("write");
        let file = found(dir.path(), query);
        let result = Replacement::new(query, replacement)
            .expect("compiles")
            .replace_file(&file.path, &file.lines);
        (result, fs::read(&path).expect("read"))
    }

    #[test]
    fn crlf_files_stay_crlf() {
        let (result, bytes) = replace_on_disk(b"foo\r\nbar foo\r\n", &query("foo"), "x\ny");
        assert_eq!(result.expect("replaced"), 2);
        assert_eq!(bytes, b"x\r\ny\r\nbar x\r\ny\r\n");
    }

    #[test]
    fn lf_files_and_the_missing_final_newline_stay_as_they_are() {
        let (result, bytes) = replace_on_disk(b"a foo\nb foo", &query("foo"), "x");
        assert_eq!(result.expect("replaced"), 2);
        assert_eq!(bytes, b"a x\nb x");
    }

    #[test]
    fn a_byte_order_mark_is_kept() {
        let (result, bytes) = replace_on_disk(b"\xEF\xBB\xBFfoo\nfoo\n", &query("foo"), "x");
        assert_eq!(result.expect("replaced"), 2);
        assert_eq!(bytes, b"\xEF\xBB\xBFx\nx\n");
    }

    #[test]
    fn mixed_line_endings_are_refused_and_left_alone() {
        let content = b"foo\r\nfoo\nfoo\r\n";
        let (result, bytes) = replace_on_disk(content, &query("foo"), "x");
        assert!(matches!(result, Err(ReplaceError::MixedLineEndings)));
        assert_eq!(bytes, content);
    }

    #[test]
    fn a_file_changed_after_the_search_is_left_alone() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("a.txt");
        fs::write(&path, "foo\n").expect("write");
        let search = query("foo");
        let file = found(dir.path(), &search);
        fs::write(&path, "bar\nfoo\n").expect("write");
        let result = Replacement::new(&search, "x")
            .expect("compiles")
            .replace_file(&file.path, &file.lines);
        assert!(matches!(result, Err(ReplaceError::Changed)));
        assert_eq!(fs::read(&path).expect("read"), b"bar\nfoo\n");
    }

    #[test]
    fn a_file_that_is_not_utf8_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("a.txt");
        fs::write(&path, b"foo \xE9\n").expect("write");
        let search = query("foo");
        let file = found(dir.path(), &search);
        let result = Replacement::new(&search, "x")
            .expect("compiles")
            .replace_file(&file.path, &file.lines);
        assert!(matches!(result, Err(ReplaceError::NotUtf8)));
        assert_eq!(fs::read(&path).expect("read"), b"foo \xE9\n");
    }
}
