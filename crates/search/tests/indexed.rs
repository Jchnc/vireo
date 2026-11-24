//! A search that uses the trigram index must find exactly what a search
//! without it finds.

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};

use vireo_search::{
    FileMatches, IndexHandle, IndexLimits, IndexStatus, SearchOptions, SearchQuery, SearchSummary,
    search, search_indexed,
};

const WORDS: &[&str] = &[
    "alpha", "beta", "gamma", "delta", "needle", "haystack", "foo", "bar", "grey", "gray", "Cat",
    "category", "handler", "request", "value", "index", "offset", "compute",
];

fn write(root: &Path, name: &str, content: impl AsRef<[u8]>) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().expect("has parent")).expect("create dirs");
    fs::write(path, content).expect("write file");
}

/// Moves a file's modification time into the past, as files that have been
/// sitting in a project for a while have, so the index vouches for them.
fn settle(path: &Path, minutes_ago: u64) {
    let when = SystemTime::now() - Duration::from_secs(minutes_ago * 60);
    OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(when))
        .expect("set modification time");
}

fn settle_all(dir: &Path) {
    for entry in fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            settle_all(&path);
        } else {
            settle(&path, 60);
        }
    }
}

/// A made-up project: code, ignored output, hidden files, binaries and text
/// that is awkward to search.
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    write(root, ".gitignore", "target/\n*.log\n");
    for file in 0..60 {
        let mut body = String::new();
        for line in 0..20 {
            let a = WORDS[(file + line) % WORDS.len()];
            let b = WORDS[(file * 3 + line * 7) % WORDS.len()];
            writeln!(body, "    let {a}_{b} = {b}({line}); // {file}-{line}")
                .expect("a string takes writes");
        }
        if file % 9 == 0 {
            body.push_str("fn needle_handler(request: Request) -> Value { todo!() }\n");
        }
        if file % 13 == 0 {
            body.push_str("call foo(1) and foo.2; id=42 id=x\n");
        }
        write(root, &format!("src/mod{}/file{file}.rs", file % 5), body);
    }
    write(
        root,
        "src/CRLF.txt",
        "first\r\nthe needle here\r\nlast needle\r\n",
    );
    write(
        root,
        "src/unicode.txt",
        "Temperature in \u{212A}elvin\nlong \u{17F}tone\nCaf\u{e9} CAF\u{c9}\n",
    );
    write(
        root,
        "src/long.txt",
        format!("{}needle{}\n", "x".repeat(900), "y".repeat(900)),
    );
    write(root, "src/empty.txt", "");
    write(root, "src/tiny.txt", "ab\n");
    write(root, "bin/blob.dat", b"needle\0\x01\x02 needle handler");
    write(root, "bin/late.dat", b"needle\nmore\n\0tail");
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(
        "needle in utf sixteen\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    write(root, "bin/utf16.txt", utf16);
    write(root, "target/out.txt", "needle in build output\n");
    write(root, "debug.log", "needle in a log\n");
    write(root, ".hidden/secret.txt", "needle hidden away\n");
    write(root, ".dotfile", "needle in a dotfile\n");
    write(
        root,
        "docs/guide.md",
        "# needle guide\nSee the Cat category.\n",
    );
    write(root, "big.txt", "needle ".repeat(15_000));
    settle_all(root);
    dir
}

fn query(text: &str, case_sensitive: bool, whole_word: bool, regex: bool) -> SearchQuery {
    SearchQuery {
        text: text.to_owned(),
        case_sensitive,
        whole_word,
        regex,
    }
}

fn run(
    root: &Path,
    query: &SearchQuery,
    options: &SearchOptions,
    index: Option<&IndexHandle>,
) -> (SearchSummary, Vec<FileMatches>) {
    let found = Mutex::new(Vec::new());
    let cancel = AtomicBool::new(false);
    let collect = |file| found.lock().expect("lock").push(file);
    let summary = match index {
        Some(index) => search_indexed(root, query, options, index, &cancel, collect),
        None => search(root, query, options, &cancel, collect),
    }
    .expect("search starts");
    let mut files = found.into_inner().expect("lock");
    files.sort_by(|a, b| a.relative.cmp(&b.relative));
    (summary, files)
}

/// Indexes files up to 64 KiB, which leaves `big.txt` to be scanned.
const LIMITS: IndexLimits = IndexLimits {
    max_file_bytes: 64 * 1024,
    max_total_bytes: 512 * 1024 * 1024,
};

fn built(root: &Path) -> IndexHandle {
    let handle = IndexHandle::default();
    handle.build(root, LIMITS);
    handle
}

/// Asserts that both kinds of search agree, and returns the indexed summary.
fn assert_same(
    root: &Path,
    index: &IndexHandle,
    query: &SearchQuery,
    options: &SearchOptions,
) -> SearchSummary {
    let (plain_summary, plain) = run(root, query, options, None);
    let (indexed_summary, indexed) = run(root, query, options, Some(index));
    assert_eq!(indexed, plain, "{query:?} {options:?}");
    assert_eq!(indexed_summary.matches, plain_summary.matches, "{query:?}");
    assert_eq!(
        indexed_summary.truncated, plain_summary.truncated,
        "{query:?}"
    );
    assert_eq!(
        indexed_summary.files_searched + indexed_summary.files_skipped,
        plain_summary.files_searched,
        "{query:?}"
    );
    indexed_summary
}

fn queries() -> Vec<SearchQuery> {
    let mut all = Vec::new();
    for text in [
        "needle",
        "NeedLe",
        "needle_handler",
        "needle in",
        "haystack",
        "Cat",
        "cat",
        "foo(1)",
        "foo.2",
        "kelvin",
        "stone",
        "\u{e9}",
        "caf\u{e9}",
        "ab",
        "x",
        "id=42",
        "absent_everywhere",
        "e\u{301}",
    ] {
        for case_sensitive in [false, true] {
            for whole_word in [false, true] {
                all.push(query(text, case_sensitive, whole_word, false));
            }
        }
    }
    for text in [
        r"needle\w+",
        r"fn \w+_handler",
        r"(alpha|beta)_gamma",
        r"^\s*let delta",
        r"(?i)KELVIN",
        r"\bfoo\b",
        r"gr[ae]y_",
        r".*",
        r"\d{2}-\d{2}",
        r"id=\d+",
        r"need[l]e",
        r"neu?edle",
        r"(needle)+",
        r"(needle)?handler",
        r"needle.*handler",
        r"call foo\(\d\)",
        r"Cat|category",
        r"(?i)cat(egory)?",
        r"nee(d|e)le",
        r"\w+_\w+ = compute",
        r"$",
        r"(unclosed",
    ] {
        for case_sensitive in [false, true] {
            for whole_word in [false, true] {
                all.push(query(text, case_sensitive, whole_word, true));
            }
        }
    }
    all
}

fn option_sets() -> Vec<SearchOptions> {
    let defaults = SearchOptions::default();
    vec![
        defaults.clone(),
        SearchOptions {
            include_hidden: true,
            ..defaults.clone()
        },
        SearchOptions {
            include: vec!["*.rs".to_owned()],
            ..defaults.clone()
        },
        SearchOptions {
            include: vec!["src/**".to_owned(), "*.md".to_owned()],
            exclude: vec!["mod1/".to_owned(), "*.txt".to_owned()],
            ..defaults.clone()
        },
        SearchOptions {
            // Globs that whitelist a file bring ignored ones into the search.
            include: vec!["*.log".to_owned(), "target/**".to_owned()],
            include_hidden: true,
            ..defaults.clone()
        },
        SearchOptions {
            exclude: vec!["bin/".to_owned(), ".hidden/".to_owned()],
            ..defaults.clone()
        },
        SearchOptions {
            max_file_size: 2_000,
            ..defaults
        },
    ]
}

#[test]
fn indexed_and_scanned_searches_find_the_same_lines() {
    let dir = fixture();
    let index = built(dir.path());
    assert!(matches!(index.status(), IndexStatus::Ready(_)));
    let cancel = AtomicBool::new(false);
    let broken = query("(unclosed", false, false, true);
    let result = search_indexed(
        dir.path(),
        &broken,
        &SearchOptions::default(),
        &index,
        &cancel,
        |_| {},
    );
    assert!(result.is_err());

    let queries: Vec<SearchQuery> = queries()
        .into_iter()
        .filter(|query| query.text != broken.text)
        .collect();
    for (number, options) in option_sets().iter().enumerate() {
        // Every query under the first two sets of options, and a spread of
        // them under the rest.
        let step = if number < 2 { 1 } else { 5 };
        for query in queries.iter().skip(number % step).step_by(step) {
            assert_same(dir.path(), &index, query, options);
        }
    }
}

#[test]
fn selective_queries_skip_the_files_that_cannot_match() {
    let dir = fixture();
    let index = built(dir.path());
    let options = SearchOptions::default();

    let rare = query("fn needle_handler(request", true, false, false);
    let summary = assert_same(dir.path(), &index, &rare, &options);
    assert!(summary.files_skipped > 40, "{summary:?}");
    assert!(summary.files_searched < 20, "{summary:?}");

    let absent = query("absent_everywhere", false, false, false);
    let summary = assert_same(dir.path(), &index, &absent, &options);
    // Only the file over the index limit and the UTF-16 one are opened.
    assert_eq!(summary.files_searched, 2, "{summary:?}");

    // Binary files are never reported, so they are not opened either.
    let common = query("needle", false, false, false);
    let summary = assert_same(dir.path(), &index, &common, &options);
    assert!(summary.files_skipped >= 2, "{summary:?}");

    // Nothing in a two-letter query or a class of digits narrows the search.
    for open in [
        query("ab", false, false, false),
        query(r"\d+", false, false, true),
    ] {
        let summary = assert_same(dir.path(), &index, &open, &options);
        assert!(summary.files_searched > 60, "{summary:?}");
    }
}

#[test]
fn an_index_of_another_folder_is_not_used() {
    let dir = fixture();
    let index = built(dir.path());
    let inside = dir.path().join("src");
    let lookup = query("fn needle_handler(request", true, false, false);
    let options = SearchOptions::default();
    let summary = assert_same(&inside, &index, &lookup, &options);
    assert_eq!(summary.files_skipped, 0, "{summary:?}");
    assert!(summary.matches > 0);
}

#[test]
fn a_search_before_the_index_is_ready_scans() {
    let dir = fixture();
    let index = IndexHandle::default();
    assert_eq!(index.status(), IndexStatus::Off);
    let summary = assert_same(
        dir.path(),
        &index,
        &query("needle_handler", true, false, false),
        &SearchOptions::default(),
    );
    assert_eq!(summary.files_skipped, 0);

    index.build(dir.path(), IndexLimits::default());
    index.clear();
    assert_eq!(index.status(), IndexStatus::Off);
    let summary = assert_same(
        dir.path(),
        &index,
        &query("needle_handler", true, false, false),
        &SearchOptions::default(),
    );
    assert_eq!(summary.files_skipped, 0);
}

#[test]
fn files_changed_behind_the_index_are_still_found() {
    let dir = fixture();
    let index = built(dir.path());
    let options = SearchOptions::default();
    let lookup = query("brand_new_word", true, false, false);
    assert_eq!(
        assert_same(dir.path(), &index, &lookup, &options).matches,
        0
    );

    // A new file, a longer one, and one of the same size, which only its
    // modification time gives away.
    write(dir.path(), "src/created.rs", "brand_new_word\n");
    let path = dir.path().join("src/mod0/file0.rs");
    let old = fs::read_to_string(&path).expect("read");
    fs::write(&path, old.replacen("alpha", "brand_new_word", 1)).expect("write");
    let same_size = dir.path().join("src/tiny.txt");
    fs::write(&same_size, "ab\n").expect("write");
    settle(&same_size, 30);
    let swapped = dir.path().join("src/CRLF.txt");
    let text = fs::read_to_string(&swapped).expect("read");
    fs::write(&swapped, text.replace("needle", "noodle")).expect("write");
    settle(&swapped, 30);

    assert!(assert_same(dir.path(), &index, &lookup, &options).matches >= 2);
    let noodle = query("noodle", true, false, false);
    assert_eq!(
        assert_same(dir.path(), &index, &noodle, &options).matches,
        2
    );
}

#[test]
fn refreshing_follows_creation_editing_removal_and_ignore_rules() {
    let dir = fixture();
    let index = built(dir.path());
    let options = SearchOptions::default();
    let root = dir.path();
    let lookup = query("refreshed_word", true, false, false);
    assert_eq!(assert_same(root, &index, &lookup, &options).matches, 0);

    write(root, "src/created.rs", "refreshed_word\n");
    write(root, "src/new/deep/inner.rs", "refreshed_word again\n");
    let edited = root.join("src/mod2/file2.rs");
    let old = fs::read_to_string(&edited).expect("read");
    fs::write(&edited, format!("{old}refreshed_word\n")).expect("write");
    for touched in [
        "src/created.rs",
        "src/new/deep/inner.rs",
        "src/mod2/file2.rs",
    ] {
        settle(&root.join(touched), 60);
    }
    fs::remove_file(root.join("src/mod0/file0.rs")).expect("remove");
    fs::remove_dir_all(root.join("src/mod1")).expect("remove dir");
    index.refresh(&[
        root.join("src/created.rs"),
        root.join("src/new"),
        edited,
        root.join("src/mod0/file0.rs"),
        root.join("src/mod1"),
    ]);
    let summary = assert_same(root, &index, &lookup, &options);
    assert_eq!(summary.matches, 3);
    assert!(summary.files_skipped > 30, "{summary:?}");
    let handler = query("needle_handler", true, false, false);
    assert_same(root, &index, &handler, &options);

    // Ignoring and un-ignoring a folder changes what is searched.
    write(root, ".gitignore", "target/\n*.log\nsrc/new/\n");
    settle(&root.join(".gitignore"), 30);
    index.refresh(&[root.join(".gitignore")]);
    assert_eq!(assert_same(root, &index, &lookup, &options).matches, 2);
    write(root, ".gitignore", "target/\n*.log\n");
    settle(&root.join(".gitignore"), 20);
    index.refresh(&[root.join(".gitignore")]);
    assert_eq!(assert_same(root, &index, &lookup, &options).matches, 3);
}

#[test]
fn files_modified_a_moment_ago_are_always_searched() {
    let dir = fixture();
    let root = dir.path();
    write(root, "src/fresh.rs", "recent_word\n");
    let index = built(root);
    let lookup = query("recent_word", true, false, false);
    let summary = assert_same(root, &index, &lookup, &SearchOptions::default());
    assert_eq!(summary.matches, 1);
    // Rewriting it within the same instant leaves size and time alone.
    fs::write(root.join("src/fresh.rs"), "other_word\n").expect("write");
    let summary = assert_same(root, &index, &lookup, &SearchOptions::default());
    assert_eq!(summary.matches, 0);
}

#[test]
fn limits_leave_files_out_of_the_index_but_not_out_of_results() {
    let dir = fixture();
    let root = dir.path();
    let options = SearchOptions::default();
    for limits in [
        IndexLimits {
            max_file_bytes: 1_000,
            max_total_bytes: u64::MAX,
        },
        IndexLimits {
            max_file_bytes: 1024 * 1024,
            max_total_bytes: 8_000,
        },
        IndexLimits {
            max_file_bytes: 0,
            max_total_bytes: 0,
        },
    ] {
        let index = IndexHandle::default();
        index.build(root, limits);
        let IndexStatus::Ready(stats) = index.status() else {
            panic!("ready");
        };
        assert!(stats.bytes <= limits.max_total_bytes, "{stats:?}");
        for query in queries()
            .iter()
            .filter(|query| query.text != "(unclosed")
            .step_by(7)
        {
            assert_same(root, &index, query, &options);
        }
    }
    let index = IndexHandle::default();
    index.build(
        root,
        IndexLimits {
            max_total_bytes: 8_000,
            ..IndexLimits::default()
        },
    );
    let IndexStatus::Ready(stats) = index.status() else {
        panic!("ready");
    };
    assert!(!stats.complete);
}

#[test]
fn status_counts_what_was_indexed() {
    let dir = fixture();
    let index = built(dir.path());
    let IndexStatus::Ready(stats) = index.status() else {
        panic!("ready");
    };
    assert!(stats.complete);
    assert!(stats.files >= 65, "{stats:?}");
    // Two NUL-bearing files are known to be binary.
    assert!(stats.binary >= 2, "{stats:?}");
    assert!(
        stats.trigrams > 100 && stats.memory > 0 && stats.bytes > 0,
        "{stats:?}"
    );
}
