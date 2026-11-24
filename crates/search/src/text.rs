//! Project-wide text search.

use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use grep_matcher::{LineTerminator, Matcher};
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkFinish, SinkMatch};
use ignore::overrides::OverrideBuilder;
use ignore::{WalkBuilder, WalkState};

use crate::index::{IndexHandle, Plan};
use crate::required::Requirement;

/// Longest line text delivered as is, in bytes. Longer lines (minified code,
/// data dumps) are cut to a window so one hit cannot flood the UI.
pub(crate) const MAX_LINE_BYTES: usize = 400;
/// How much of a long line is kept before the first match.
const WINDOW_LEAD_BYTES: usize = 80;

/// What to look for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    /// The text, or the regular expression when `regex` is set.
    pub text: String,
    /// Match letter case exactly.
    pub case_sensitive: bool,
    /// Only match at word boundaries.
    pub whole_word: bool,
    /// Treat `text` as a regular expression instead of literal text.
    pub regex: bool,
}

/// How far a search may go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchOptions {
    /// Cap on the total number of matching lines delivered.
    pub max_results: usize,
    /// Files larger than this many bytes are skipped.
    pub max_file_size: u64,
    /// Search hidden files and directories (`.git` is always skipped).
    pub include_hidden: bool,
    /// Only search files that match one of these globs, relative to the
    /// search root. They work like `ripgrep -g`: `*.rs` matches at any depth,
    /// `docs/**` is everything under a folder, and a file that matches is
    /// searched even when an ignore file hides it. Empty searches every file.
    pub include: Vec<String>,
    /// Skip files and folders that match one of these globs, which win over
    /// `include`.
    pub exclude: Vec<String>,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            max_results: 10_000,
            max_file_size: 4 * 1024 * 1024,
            include_hidden: false,
            include: Vec::new(),
            exclude: Vec::new(),
        }
    }
}

/// Matching lines of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMatches {
    /// Absolute path of the file.
    pub path: PathBuf,
    /// Path relative to the search root, with `/` separators.
    pub relative: String,
    /// Matching lines in file order.
    pub lines: Vec<LineMatch>,
}

/// One matching line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineMatch {
    /// Zero-based line number.
    pub line: u32,
    /// The line without its terminator. Invalid UTF-8 is replaced. When the
    /// line is longer than the display limit this is a window around the
    /// first match.
    pub text: String,
    /// Byte offset of `text` within the line (`0` unless windowed).
    pub offset: usize,
    /// Byte ranges of the matches within `text`, in order.
    pub ranges: Vec<Range<usize>>,
}

/// Totals for a finished search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SearchSummary {
    /// Files that were opened and scanned.
    pub files_searched: usize,
    /// Files the index showed could not match, which were not opened.
    pub files_skipped: usize,
    /// Matching lines delivered.
    pub matches: usize,
    /// More matches existed than `max_results` allowed.
    pub truncated: bool,
}

/// Why a search could not start.
#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    /// The query text is empty.
    #[error("the search text is empty")]
    EmptyQuery,
    /// The regular expression does not compile.
    #[error("invalid regular expression: {0}")]
    InvalidRegex(#[from] grep_regex::Error),
    /// A glob of the include or exclude list does not parse.
    #[error("invalid glob: {0}")]
    InvalidGlob(#[from] ignore::Error),
    /// The search could not run at all, for instance because the machine it
    /// runs on could not be reached.
    #[error("{0}")]
    Failed(String),
}

/// Searches the files under `root` for `query`.
///
/// Files are scanned in parallel, honouring `.gitignore` (also outside git
/// repositories) and skipping binary files. `on_file` is called from worker
/// threads as soon as a file with matches is done, so calls arrive in no
/// particular order. Setting `cancel` stops the walk early; the summary then
/// reports what was found so far.
pub fn search(
    root: &Path,
    query: &SearchQuery,
    options: &SearchOptions,
    cancel: &AtomicBool,
    on_file: impl Fn(FileMatches) + Sync,
) -> Result<SearchSummary, SearchError> {
    search_with(root, query, options, None, cancel, on_file)
}

/// Like [`search`], using `index` to skip files that cannot match.
///
/// What is found, and the order of the lines within a file, is what
/// [`search`] finds. Only the number of files opened differs. A search that
/// starts while the index is being built or refreshed does not wait for it.
pub fn search_indexed(
    root: &Path,
    query: &SearchQuery,
    options: &SearchOptions,
    index: &IndexHandle,
    cancel: &AtomicBool,
    on_file: impl Fn(FileMatches) + Sync,
) -> Result<SearchSummary, SearchError> {
    let absolute = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    index.with_index(|index| {
        // An index of another folder knows nothing about this one, whose
        // files would be looked up under the wrong names.
        let plan = index
            .filter(|index| index.root() == absolute)
            .map(|index| index.plan(Requirement::of(query).as_ref()));
        search_with(root, query, options, plan.as_ref(), cancel, on_file)
    })
}

fn search_with(
    root: &Path,
    query: &SearchQuery,
    options: &SearchOptions,
    plan: Option<&Plan<'_>>,
    cancel: &AtomicBool,
    on_file: impl Fn(FileMatches) + Sync,
) -> Result<SearchSummary, SearchError> {
    let matcher = build_matcher(query)?;
    let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());

    let builder = walk_builder(&root, options)?;

    let files_searched = AtomicUsize::new(0);
    let files_skipped = AtomicUsize::new(0);
    let delivered = AtomicUsize::new(0);
    let truncated = AtomicBool::new(false);

    builder.build_parallel().run(|| {
        let mut searcher = SearcherBuilder::new()
            .line_number(true)
            .line_terminator(LineTerminator::crlf())
            .binary_detection(BinaryDetection::quit(0))
            .build();
        let matcher = matcher.clone();
        let (root, files_searched, files_skipped, delivered, truncated, on_file) = (
            &root,
            &files_searched,
            &files_skipped,
            &delivered,
            &truncated,
            &on_file,
        );

        Box::new(move |entry| {
            if cancel.load(Ordering::Relaxed) {
                return WalkState::Quit;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    tracing::debug!(%error, "skipping unreadable entry");
                    return WalkState::Continue;
                }
            };
            if !entry.file_type().is_some_and(|kind| kind.is_file()) {
                return WalkState::Continue;
            }

            if let Some(plan) = plan
                && let Ok(metadata) = entry.metadata()
                && plan.rules_out(&relative_path(root, entry.path()), &metadata)
            {
                files_skipped.fetch_add(1, Ordering::Relaxed);
                return WalkState::Continue;
            }

            let used = delivered.load(Ordering::Relaxed);
            // One past the budget lets us tell "exactly at the cap" apart from
            // "more results exist".
            let limit = options.max_results.saturating_sub(used).saturating_add(1);
            let mut sink = LineSink::new(&matcher, cancel, limit);
            files_searched.fetch_add(1, Ordering::Relaxed);
            if let Err(error) = searcher.search_path(&matcher, entry.path(), &mut sink) {
                tracing::debug!(%error, path = %entry.path().display(), "search failed");
                return WalkState::Continue;
            }
            if sink.binary || sink.lines.is_empty() {
                return WalkState::Continue;
            }

            let wanted = sink.lines.len();
            let granted = reserve(delivered, wanted, options.max_results);
            let mut lines = sink.lines;
            lines.truncate(granted);
            let capped = granted < wanted;
            if capped {
                truncated.store(true, Ordering::Relaxed);
            }
            if !lines.is_empty() {
                on_file(FileMatches {
                    path: entry.path().to_path_buf(),
                    relative: relative_path(root, entry.path()),
                    lines,
                });
            }
            if capped {
                WalkState::Quit
            } else {
                WalkState::Continue
            }
        })
    });

    Ok(SearchSummary {
        files_searched: files_searched.into_inner(),
        files_skipped: files_skipped.into_inner(),
        matches: delivered.into_inner(),
        truncated: truncated.into_inner(),
    })
}

/// Splits a comma separated glob list as typed into a filter field.
///
/// Whitespace around a glob and empty entries are dropped. Commas inside
/// braces or a character class belong to the glob, so `*.{rs,toml}` is one
/// entry.
#[must_use]
pub fn parse_globs(text: &str) -> Vec<String> {
    let mut globs = Vec::new();
    let mut current = String::new();
    let (mut braces, mut in_class) = (0_usize, false);
    for ch in text.chars() {
        match ch {
            '{' if !in_class => braces += 1,
            '}' if !in_class => braces = braces.saturating_sub(1),
            '[' => in_class = true,
            ']' => in_class = false,
            ',' if braces == 0 && !in_class => {
                push_glob(&mut globs, &current);
                current.clear();
                continue;
            }
            _ => {}
        }
        current.push(ch);
    }
    push_glob(&mut globs, &current);
    globs
}

fn push_glob(globs: &mut Vec<String>, glob: &str) {
    let glob = glob.trim();
    if !glob.is_empty() {
        globs.push(glob.to_owned());
    }
}

/// Checks that `glob` parses, so a filter field can report a typo while it
/// is typed instead of when the search starts.
///
/// # Errors
/// [`SearchError::InvalidGlob`] describes what is wrong with the glob.
pub fn check_glob(glob: &str) -> Result<(), SearchError> {
    OverrideBuilder::new("").add(glob)?;
    Ok(())
}

/// The walk over the files a search looks at.
pub(crate) fn walk_builder(
    root: &Path,
    options: &SearchOptions,
) -> Result<WalkBuilder, SearchError> {
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(!options.include_hidden)
        // Projects are often opened before `git init`, and `.gitignore` should
        // still hide build output there.
        .require_git(false)
        .max_filesize(Some(options.max_file_size))
        .filter_entry(|entry| entry.file_name() != ".git");
    if !options.include.is_empty() || !options.exclude.is_empty() {
        let mut globs = OverrideBuilder::new(root);
        for glob in &options.include {
            globs.add(glob)?;
        }
        // Later globs win, so exclusions come last. An override treats a bare
        // glob as "search this" and a negated one as "skip this".
        for glob in &options.exclude {
            globs.add(&format!("!{glob}"))?;
        }
        builder.overrides(globs.build()?);
    }
    Ok(builder)
}

/// Finds what a query matches within single lines.
///
/// It is the matcher [`search`] uses, for callers that get their candidate
/// lines elsewhere (a program on another machine) and still want the same
/// highlighting, windowing and regex behaviour.
#[derive(Clone)]
pub struct LineMatcher(RegexMatcher);

impl LineMatcher {
    /// Compiles `query`.
    ///
    /// # Errors
    /// [`SearchError::EmptyQuery`] or [`SearchError::InvalidRegex`].
    pub fn new(query: &SearchQuery) -> Result<Self, SearchError> {
        build_matcher(query).map(Self)
    }

    /// The matches within `text`, the line numbered `line` (zero-based)
    /// without its terminator. The ranges are empty when the query does not
    /// match the line.
    #[must_use]
    pub fn line(&self, line: u32, text: &str) -> LineMatch {
        line_match(&self.0, line, text)
    }
}

fn build_matcher(query: &SearchQuery) -> Result<RegexMatcher, SearchError> {
    if query.text.is_empty() {
        return Err(SearchError::EmptyQuery);
    }
    let mut builder = RegexMatcherBuilder::new();
    builder
        .case_insensitive(!query.case_sensitive)
        .word(query.whole_word)
        .fixed_strings(!query.regex)
        // Pairs with the searcher's CRLF terminator so `$` matches before `\r\n`.
        .crlf(true);
    Ok(builder.build(&query.text)?)
}

/// Claims up to `wanted` slots of the shared match budget and returns how many
/// were granted.
fn reserve(total: &AtomicUsize, wanted: usize, max: usize) -> usize {
    let mut granted = 0;
    total
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            let next = current.saturating_add(wanted).min(max);
            granted = next.saturating_sub(current);
            Some(next.max(current))
        })
        .ok();
    granted
}

pub(crate) fn relative_path(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Collects matching lines of one file.
struct LineSink<'a> {
    matcher: &'a RegexMatcher,
    cancel: &'a AtomicBool,
    limit: usize,
    lines: Vec<LineMatch>,
    binary: bool,
}

impl<'a> LineSink<'a> {
    fn new(matcher: &'a RegexMatcher, cancel: &'a AtomicBool, limit: usize) -> Self {
        Self {
            matcher,
            cancel,
            limit,
            lines: Vec::new(),
            binary: false,
        }
    }
}

impl Sink for LineSink<'_> {
    type Error = io::Error;

    fn matched(&mut self, _searcher: &Searcher, mat: &SinkMatch<'_>) -> Result<bool, io::Error> {
        let number = mat.line_number().unwrap_or(1).saturating_sub(1);
        let line = String::from_utf8_lossy(mat.bytes());
        let line = line.trim_end_matches(['\n', '\r']);
        self.lines.push(line_match(
            self.matcher,
            u32::try_from(number).unwrap_or(u32::MAX),
            line,
        ));
        Ok(self.lines.len() < self.limit && !self.cancel.load(Ordering::Relaxed))
    }

    fn finish(&mut self, _searcher: &Searcher, finish: &SinkFinish) -> Result<(), io::Error> {
        // A NUL byte anywhere marks the whole file as binary, even when text
        // before it already matched.
        self.binary = finish.binary_byte_offset().is_some();
        Ok(())
    }
}

fn line_match(matcher: &RegexMatcher, number: u32, line: &str) -> LineMatch {
    let long = line.len() > MAX_LINE_BYTES;
    let mut window = 0..line.len();
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let found = matcher.find_iter(line.as_bytes(), |hit| {
        if hit.start() >= window.end {
            return false;
        }
        if hit.is_empty() {
            return true;
        }
        if long && ranges.is_empty() {
            window = window_around(line, hit.start());
        }
        ranges.push(hit.start()..hit.end());
        true
    });
    if found.is_err() {
        ranges.clear();
    }
    if !long {
        return LineMatch {
            line: number,
            text: line.to_owned(),
            offset: 0,
            ranges,
        };
    }

    if ranges.is_empty() {
        window = window_around(line, 0);
    }
    let ranges = ranges
        .into_iter()
        .map(|range| range.start - window.start..range.end.min(window.end) - window.start)
        .collect();
    LineMatch {
        line: number,
        text: line[window.clone()].to_owned(),
        offset: window.start,
        ranges,
    }
}

/// The slice of a long line that is kept: a little context before `first`,
/// then up to the length limit, always on character boundaries.
fn window_around(line: &str, first: usize) -> Range<usize> {
    let start = line.floor_char_boundary(first.saturating_sub(WINDOW_LEAD_BYTES));
    let end = line.ceil_char_boundary((start + MAX_LINE_BYTES).min(line.len()));
    start..end
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Mutex;

    use super::*;

    fn query(text: &str) -> SearchQuery {
        SearchQuery {
            text: text.to_owned(),
            case_sensitive: false,
            whole_word: false,
            regex: false,
        }
    }

    fn run(
        root: &Path,
        query: &SearchQuery,
        options: &SearchOptions,
    ) -> (SearchSummary, Vec<FileMatches>) {
        let cancel = AtomicBool::new(false);
        run_with_cancel(root, query, options, &cancel)
    }

    fn run_with_cancel(
        root: &Path,
        query: &SearchQuery,
        options: &SearchOptions,
        cancel: &AtomicBool,
    ) -> (SearchSummary, Vec<FileMatches>) {
        let found = Mutex::new(Vec::new());
        let summary = search(root, query, options, cancel, |file| {
            found.lock().expect("lock").push(file);
        })
        .expect("search starts");
        let mut files = found.into_inner().expect("lock");
        files.sort_by(|a, b| a.relative.cmp(&b.relative));
        (summary, files)
    }

    fn write(root: &Path, name: &str, content: impl AsRef<[u8]>) {
        let path = root.join(name);
        fs::create_dir_all(path.parent().expect("has parent")).expect("create dirs");
        fs::write(path, content).expect("write file");
    }

    fn setup() -> tempfile::TempDir {
        tempfile::tempdir().expect("temp dir")
    }

    #[test]
    fn literal_text_is_escaped() {
        let dir = setup();
        write(dir.path(), "a.txt", "call foo(1) now\nfoo.1 and fooX1\n");
        let (summary, files) = run(dir.path(), &query("foo(1)"), &SearchOptions::default());
        assert_eq!(summary.matches, 1);
        assert_eq!(files[0].lines[0].line, 0);
        assert_eq!(files[0].lines[0].ranges, vec![5..11]);

        let (_, files) = run(dir.path(), &query("foo.1"), &SearchOptions::default());
        assert_eq!(files[0].lines.len(), 1);
        assert_eq!(files[0].lines[0].line, 1);
    }

    #[test]
    fn reports_paths_and_every_range() {
        let dir = setup();
        write(dir.path(), "src/deep/a.txt", "x\nabc abc\n");
        let (_, files) = run(dir.path(), &query("abc"), &SearchOptions::default());
        assert_eq!(files[0].relative, "src/deep/a.txt");
        assert!(files[0].path.is_absolute());
        assert!(files[0].path.ends_with("a.txt"));
        assert_eq!(files[0].lines[0].ranges, vec![0..3, 4..7]);
        assert_eq!(files[0].lines[0].line, 1);
    }

    #[test]
    fn case_sensitivity_is_respected() {
        let dir = setup();
        write(dir.path(), "a.txt", "Hello\nhello\n");
        let mut q = query("hello");
        let (summary, _) = run(dir.path(), &q, &SearchOptions::default());
        assert_eq!(summary.matches, 2);
        q.case_sensitive = true;
        let (summary, files) = run(dir.path(), &q, &SearchOptions::default());
        assert_eq!(summary.matches, 1);
        assert_eq!(files[0].lines[0].line, 1);
    }

    #[test]
    fn whole_word_skips_substrings() {
        let dir = setup();
        write(dir.path(), "a.txt", "cat\ncategory\nthe cat sat\n");
        let mut q = query("cat");
        q.whole_word = true;
        let (_, files) = run(dir.path(), &q, &SearchOptions::default());
        let lines: Vec<u32> = files[0].lines.iter().map(|l| l.line).collect();
        assert_eq!(lines, [0, 2]);
    }

    #[test]
    fn regex_queries_work_and_bad_ones_fail() {
        let dir = setup();
        write(dir.path(), "a.txt", "id=42\nid=x\nid=7\n");
        let mut q = query(r"id=\d+");
        q.regex = true;
        let (summary, files) = run(dir.path(), &q, &SearchOptions::default());
        assert_eq!(summary.matches, 2);
        assert_eq!(files[0].lines[1].ranges, vec![0..4]);

        q.text = "(unclosed".to_owned();
        let cancel = AtomicBool::new(false);
        let result = search(dir.path(), &q, &SearchOptions::default(), &cancel, |_| {});
        assert!(matches!(result, Err(SearchError::InvalidRegex(_))));
    }

    #[test]
    fn empty_query_is_rejected() {
        let dir = setup();
        let cancel = AtomicBool::new(false);
        let result = search(
            dir.path(),
            &query(""),
            &SearchOptions::default(),
            &cancel,
            |_| {},
        );
        assert!(matches!(result, Err(SearchError::EmptyQuery)));
    }

    #[test]
    fn gitignored_files_are_skipped() {
        let dir = setup();
        write(dir.path(), ".gitignore", "target/\n*.log\n");
        write(dir.path(), "src/a.txt", "needle\n");
        write(dir.path(), "target/out.txt", "needle\n");
        write(dir.path(), "debug.log", "needle\n");
        let (_, files) = run(dir.path(), &query("needle"), &SearchOptions::default());
        let names: Vec<&str> = files.iter().map(|f| f.relative.as_str()).collect();
        assert_eq!(names, ["src/a.txt"]);
    }

    #[test]
    fn hidden_files_follow_the_option_and_git_is_skipped() {
        let dir = setup();
        write(dir.path(), ".hidden/a.txt", "needle\n");
        write(dir.path(), ".git/config", "needle\n");
        write(dir.path(), "b.txt", "needle\n");
        let (_, files) = run(dir.path(), &query("needle"), &SearchOptions::default());
        assert_eq!(files.len(), 1);

        let options = SearchOptions {
            include_hidden: true,
            ..SearchOptions::default()
        };
        let (_, files) = run(dir.path(), &query("needle"), &options);
        let names: Vec<&str> = files.iter().map(|f| f.relative.as_str()).collect();
        assert_eq!(names, [".hidden/a.txt", "b.txt"]);
    }

    #[test]
    fn binary_files_are_skipped() {
        let dir = setup();
        write(dir.path(), "bin.dat", b"needle\0\x01\x02 needle");
        write(dir.path(), "late.dat", b"needle\nmore text\n\0tail");
        write(dir.path(), "text.txt", "needle\n");
        let (_, files) = run(dir.path(), &query("needle"), &SearchOptions::default());
        let names: Vec<&str> = files.iter().map(|f| f.relative.as_str()).collect();
        assert_eq!(names, ["text.txt"]);
    }

    #[test]
    fn large_files_are_skipped() {
        let dir = setup();
        write(dir.path(), "big.txt", "needle ".repeat(100));
        write(dir.path(), "small.txt", "needle\n");
        let options = SearchOptions {
            max_file_size: 100,
            ..SearchOptions::default()
        };
        let (_, files) = run(dir.path(), &query("needle"), &options);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].relative, "small.txt");
    }

    #[test]
    fn crlf_lines_have_no_terminator() {
        let dir = setup();
        write(dir.path(), "a.txt", "first\r\nsecond needle\r\nthird\r\n");
        let (_, files) = run(dir.path(), &query("needle"), &SearchOptions::default());
        let line = &files[0].lines[0];
        assert_eq!(line.line, 1);
        assert_eq!(line.text, "second needle");
        assert_eq!(line.ranges, vec![7..13]);

        let mut q = query(r"third$");
        q.regex = true;
        let (summary, _) = run(dir.path(), &q, &SearchOptions::default());
        assert_eq!(summary.matches, 1);
    }

    #[test]
    fn unicode_ranges_are_byte_offsets() {
        let dir = setup();
        write(dir.path(), "a.txt", "日本語 needle\n");
        let (_, files) = run(dir.path(), &query("needle"), &SearchOptions::default());
        assert_eq!(files[0].lines[0].ranges, vec![10..16]);
    }

    #[test]
    fn cancellation_stops_before_any_file() {
        let dir = setup();
        for i in 0..20 {
            write(dir.path(), &format!("f{i}.txt"), "needle\n");
        }
        let cancel = AtomicBool::new(true);
        let (summary, files) = run_with_cancel(
            dir.path(),
            &query("needle"),
            &SearchOptions::default(),
            &cancel,
        );
        assert_eq!(files.len(), 0);
        assert_eq!(summary.matches, 0);
        assert!(!summary.truncated);
    }

    #[test]
    fn cancellation_from_the_callback_stops_the_walk() {
        let dir = setup();
        for i in 0..200 {
            write(dir.path(), &format!("f{i}.txt"), "needle\n");
        }
        let cancel = AtomicBool::new(false);
        let delivered = AtomicUsize::new(0);
        let summary = search(
            dir.path(),
            &query("needle"),
            &SearchOptions::default(),
            &cancel,
            |_| {
                delivered.fetch_add(1, Ordering::Relaxed);
                cancel.store(true, Ordering::Relaxed);
            },
        )
        .expect("search starts");
        assert!(delivered.load(Ordering::Relaxed) < 200);
        assert!(summary.matches < 200);
    }

    fn names(files: &[FileMatches]) -> Vec<&str> {
        files.iter().map(|file| file.relative.as_str()).collect()
    }

    fn tree_for_globs(dir: &Path) {
        write(
            dir, "src/a.rs", "needle
",
        );
        write(
            dir,
            "src/b.txt",
            "needle
",
        );
        write(
            dir,
            "src/gen/c.rs",
            "needle
",
        );
        write(
            dir,
            "docs/d.md",
            "needle
",
        );
    }

    #[test]
    fn include_globs_narrow_the_search_to_matching_files() {
        let dir = setup();
        tree_for_globs(dir.path());
        let options = SearchOptions {
            include: vec!["*.rs".to_owned()],
            ..SearchOptions::default()
        };
        let (_, files) = run(dir.path(), &query("needle"), &options);
        assert_eq!(names(&files), ["src/a.rs", "src/gen/c.rs"]);

        let options = SearchOptions {
            include: vec!["docs/**".to_owned(), "*.txt".to_owned()],
            ..SearchOptions::default()
        };
        let (_, files) = run(dir.path(), &query("needle"), &options);
        assert_eq!(names(&files), ["docs/d.md", "src/b.txt"]);
    }

    #[test]
    fn exclude_globs_skip_files_and_folders_and_win_over_includes() {
        let dir = setup();
        tree_for_globs(dir.path());
        let options = SearchOptions {
            exclude: vec!["gen/".to_owned(), "*.md".to_owned()],
            ..SearchOptions::default()
        };
        let (_, files) = run(dir.path(), &query("needle"), &options);
        assert_eq!(names(&files), ["src/a.rs", "src/b.txt"]);

        let options = SearchOptions {
            include: vec!["*.rs".to_owned()],
            exclude: vec!["gen/".to_owned()],
            ..SearchOptions::default()
        };
        let (_, files) = run(dir.path(), &query("needle"), &options);
        assert_eq!(names(&files), ["src/a.rs"]);
    }

    #[test]
    fn globs_are_split_at_commas_and_trimmed() {
        assert_eq!(
            parse_globs("src/**, *.rs ,docs/"),
            ["src/**", "*.rs", "docs/"]
        );
        assert_eq!(parse_globs(""), Vec::<String>::new());
        assert_eq!(parse_globs(" , ,, "), Vec::<String>::new());
        assert_eq!(parse_globs("*.rs,"), ["*.rs"]);
    }

    #[test]
    fn commas_inside_braces_and_classes_stay_in_the_glob() {
        assert_eq!(
            parse_globs("*.{rs,toml}, src/**"),
            ["*.{rs,toml}", "src/**"]
        );
        assert_eq!(parse_globs("[a,b].txt,x"), ["[a,b].txt", "x"]);
        assert_eq!(parse_globs("}, a"), ["}", "a"]);
    }

    #[test]
    fn check_glob_accepts_good_globs_and_rejects_bad_ones() {
        assert!(check_glob("src/**/*.rs").is_ok());
        assert!(check_glob("*.{rs,toml}").is_ok());
        assert!(matches!(check_glob("["), Err(SearchError::InvalidGlob(_))));
    }

    #[test]
    fn a_bad_glob_is_reported_before_anything_is_searched() {
        let dir = setup();
        let options = SearchOptions {
            include: vec!["[".to_owned()],
            ..SearchOptions::default()
        };
        let cancel = AtomicBool::new(false);
        let result = search(dir.path(), &query("needle"), &options, &cancel, |_| {});
        assert!(matches!(result, Err(SearchError::InvalidGlob(_))));
    }

    #[test]
    fn max_results_truncates() {
        let dir = setup();
        for i in 0..10 {
            write(dir.path(), &format!("f{i}.txt"), "needle\nneedle\nneedle\n");
        }
        let options = SearchOptions {
            max_results: 7,
            ..SearchOptions::default()
        };
        let (summary, files) = run(dir.path(), &query("needle"), &options);
        let delivered: usize = files.iter().map(|f| f.lines.len()).sum();
        assert_eq!(delivered, 7);
        assert_eq!(summary.matches, 7);
        assert!(summary.truncated);
    }

    #[test]
    fn exactly_max_results_is_not_truncated() {
        let dir = setup();
        write(dir.path(), "a.txt", "needle\nneedle\n");
        write(dir.path(), "b.txt", "other\n");
        let options = SearchOptions {
            max_results: 2,
            ..SearchOptions::default()
        };
        let (summary, _) = run(dir.path(), &query("needle"), &options);
        assert_eq!(summary.matches, 2);
        assert!(!summary.truncated);
        assert_eq!(summary.files_searched, 2);
    }

    #[test]
    fn long_lines_are_windowed_around_the_first_match() {
        let dir = setup();
        let line = format!("{}needle and needle{}", "é".repeat(1000), "x".repeat(1000));
        write(dir.path(), "a.txt", format!("{line}\nshort needle\n"));
        let (_, files) = run(dir.path(), &query("needle"), &SearchOptions::default());

        let long = &files[0].lines[0];
        assert!(long.text.len() <= MAX_LINE_BYTES + 3);
        assert!(long.offset > 0);
        assert!(line.is_char_boundary(long.offset));
        assert_eq!(long.ranges.len(), 2);
        for range in &long.ranges {
            assert_eq!(&long.text[range.clone()], "needle");
            let start = long.offset + range.start;
            assert_eq!(&line[start..start + 6], "needle");
        }

        let short = &files[0].lines[1];
        assert_eq!(short.offset, 0);
        assert_eq!(short.text, "short needle");
    }

    #[test]
    fn matches_far_from_the_first_are_dropped_from_the_window() {
        let dir = setup();
        let line = format!("needle{}needle", " ".repeat(2000));
        write(dir.path(), "a.txt", &line);
        let (_, files) = run(dir.path(), &query("needle"), &SearchOptions::default());
        let long = &files[0].lines[0];
        assert_eq!(long.offset, 0);
        assert_eq!(long.ranges, vec![0..6]);
    }
}
