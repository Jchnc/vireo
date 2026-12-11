//! Project search by reading the files, for a host that only transfers files.
//!
//! Nothing can be run there, so the folder is walked over SFTP and each file is read and
//! searched here. That moves every searched file across the link, so the search is bounded: it
//! stops after a fixed number of files or bytes and says it was cut short, and it can be
//! cancelled between reads. It follows the rules of the local search where they can be known
//! from the files themselves: `.gitignore` files are read as the walk meets them, hidden files,
//! `.git`, binary and large files are left out, and the include and exclude globs apply.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt as _;
use futures::executor::block_on;
use futures::stream;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use vireo_fs::{FileKind, Fs};
use vireo_search::{
    FileMatches, LineMatcher, PathFilter, SearchError, SearchOptions, SearchQuery, SearchSummary,
};

/// The most files one search reads before it stops and says so.
pub(crate) const MAX_FILES: usize = 5_000;

/// The most bytes one search reads before it stops and says so.
pub(crate) const MAX_BYTES: u64 = 128 * 1024 * 1024;

/// How many files are read at once, each being a request across the link.
const PARALLEL: usize = 8;

/// How much of the start of a file is looked at to tell whether it is text.
const SNIFF: usize = 8 * 1024;

/// A folder still to be walked, with the `.gitignore` files that apply to it.
struct Folder {
    path: PathBuf,
    /// Its path below the folder searched, with `/`.
    relative: String,
    rules: Vec<Arc<Gitignore>>,
}

impl Folder {
    /// Whether the rules of the folders above and this one leave `path` out.
    fn ignores(&self, path: &Path, is_dir: bool) -> bool {
        // The nearest `.gitignore` that has a say wins, a negation included.
        self.rules
            .iter()
            .rev()
            .map(|rules| rules.matched(path, is_dir))
            .find(|found| !found.is_none())
            .is_some_and(|found| found.is_ignore())
    }
}

/// What is read of a search so far.
#[derive(Default)]
struct Spent {
    files: usize,
    bytes: u64,
    matches: usize,
    skipped: usize,
}

/// Searches the folder `root` of `fs` for `query` by reading its files.
///
/// # Errors
/// The query or a glob is not valid.
pub(crate) fn search(
    fs: &dyn Fs,
    root: &Path,
    query: &SearchQuery,
    options: &SearchOptions,
    cancel: &AtomicBool,
    on_file: &(dyn Fn(FileMatches) + Sync),
) -> Result<SearchSummary, SearchError> {
    let matcher = LineMatcher::new(query)?;
    let filter = PathFilter::new(options)?;
    let mut spent = Spent::default();
    let mut truncated = false;
    let mut queue = VecDeque::from([Folder {
        path: root.to_path_buf(),
        relative: String::new(),
        rules: Vec::new(),
    }]);

    'walking: while let Some(folder) = queue.pop_front() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(mut entries) = block_on(fs.read_dir(&folder.path)) else {
            spent.skipped += 1;
            continue;
        };
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let folder = Folder {
            rules: with_gitignore(fs, &folder, &entries, options, &mut spent),
            ..folder
        };
        let mut files = Vec::new();
        for entry in entries {
            let relative = if folder.relative.is_empty() {
                entry.name.clone()
            } else {
                format!("{}/{}", folder.relative, entry.name)
            };
            match entry.kind {
                FileKind::Dir => {
                    let hidden = entry.name.starts_with('.') && !options.include_hidden;
                    if entry.name != ".git" && !hidden && !folder.ignores(&entry.path, true) {
                        queue.push_back(Folder {
                            path: entry.path,
                            relative,
                            rules: folder.rules.clone(),
                        });
                    }
                }
                FileKind::File => {
                    if filter.allows(&relative) && !folder.ignores(&entry.path, false) {
                        files.push((entry.path, relative));
                    }
                }
                FileKind::Symlink | FileKind::Other => {}
            }
        }
        for batch in files.chunks(PARALLEL) {
            if cancel.load(Ordering::Relaxed) {
                break 'walking;
            }
            if spent.files >= MAX_FILES || spent.bytes >= MAX_BYTES {
                truncated = true;
                break 'walking;
            }
            let read = block_on(
                stream::iter(batch.iter().map(|(path, _)| read_file(fs, path, options)))
                    .buffered(PARALLEL)
                    .collect::<Vec<_>>(),
            );
            for ((path, relative), contents) in batch.iter().zip(read) {
                let Some(contents) = contents else {
                    spent.skipped += 1;
                    continue;
                };
                spent.files += 1;
                spent.bytes += contents.len() as u64;
                let Some(lines) = matching_lines(&contents, &matcher) else {
                    continue;
                };
                let left = options.max_results.saturating_sub(spent.matches);
                let lines: Vec<_> = lines.into_iter().take(left).collect();
                spent.matches += lines.len();
                if !lines.is_empty() {
                    on_file(FileMatches {
                        path: path.clone(),
                        relative: relative.clone(),
                        lines,
                    });
                }
                if spent.matches >= options.max_results {
                    // There may be more, which is not worth reading the rest of the folder for.
                    truncated = true;
                    break 'walking;
                }
            }
        }
    }
    Ok(SearchSummary {
        files_searched: spent.files,
        files_skipped: spent.skipped,
        matches: spent.matches,
        truncated,
    })
}

/// The rules that apply inside `folder`: those above it, and its own `.gitignore` if it has one.
/// The file is read like any other the search reads: not when it is too large, and counted in
/// what the search has spent.
fn with_gitignore(
    fs: &dyn Fs,
    folder: &Folder,
    entries: &[vireo_fs::DirEntry],
    options: &SearchOptions,
    spent: &mut Spent,
) -> Vec<Arc<Gitignore>> {
    let mut rules = folder.rules.clone();
    let own = entries
        .iter()
        .find(|entry| entry.name == ".gitignore" && entry.kind == FileKind::File);
    if let Some(own) = own
        && spent.bytes < MAX_BYTES
        && let Some(bytes) = block_on(read_file(fs, &own.path, options))
    {
        spent.bytes += bytes.len() as u64;
        let mut builder = GitignoreBuilder::new(&folder.path);
        for line in String::from_utf8_lossy(&bytes).lines() {
            // A line that is not a valid pattern is as good as absent.
            let _ = builder.add_line(None, line);
        }
        if let Ok(built) = builder.build() {
            rules.push(Arc::new(built));
        }
    }
    rules
}

/// The contents of the file, unless it is too large or cannot be read.
async fn read_file(fs: &dyn Fs, path: &Path, options: &SearchOptions) -> Option<Vec<u8>> {
    let metadata = fs.metadata(path).await.ok()?;
    if metadata.len > options.max_file_size {
        return None;
    }
    fs.read(path).await.ok()
}

/// The lines of `contents` that match, or `None` when it is no text or nothing matches.
fn matching_lines(contents: &[u8], matcher: &LineMatcher) -> Option<Vec<vireo_search::LineMatch>> {
    // A NUL byte near the start marks a file as binary, as it does locally.
    if contents[..contents.len().min(SNIFF)].contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(contents);
    let lines: Vec<_> = text
        .split('\n')
        .enumerate()
        .filter_map(|(at, line)| {
            let found = matcher.line(
                u32::try_from(at).unwrap_or(u32::MAX),
                line.trim_end_matches('\r'),
            );
            (!found.ranges.is_empty()).then_some(found)
        })
        .collect();
    (!lines.is_empty()).then_some(lines)
}

#[cfg(test)]
mod tests {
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

    /// A folder of the local disk, written from `(path, text)` pairs.
    fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temp folder");
        for (path, text) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("makes folders");
            std::fs::write(path, text).expect("writes");
        }
        dir
    }

    fn run(
        dir: &Path,
        text: &str,
        options: &SearchOptions,
    ) -> (Vec<(String, Vec<u32>)>, SearchSummary) {
        let found = Mutex::new(Vec::new());
        let summary = search(
            &*vireo_fs::local(),
            dir,
            &query(text),
            options,
            &AtomicBool::new(false),
            &|file| {
                found.lock().expect("lock").push((
                    file.relative,
                    file.lines.iter().map(|line| line.line).collect(),
                ));
            },
        )
        .expect("searches");
        let mut found = found.into_inner().expect("lock");
        found.sort();
        (found, summary)
    }

    #[test]
    fn files_are_read_and_their_matching_lines_reported_with_numbers() {
        let dir = folder(&[
            ("a.txt", "one\nNeedle here\nthree\r\nneedle again\n"),
            ("src/b.rs", "fn main() {}\n// needle\n"),
            ("src/c.rs", "nothing\n"),
        ]);
        let (found, summary) = run(dir.path(), "needle", &SearchOptions::default());
        assert_eq!(
            found,
            [
                ("a.txt".to_owned(), vec![1, 3]),
                ("src/b.rs".to_owned(), vec![1])
            ]
        );
        assert_eq!(summary.files_searched, 3);
        assert_eq!((summary.matches, summary.truncated), (3, false));
    }

    #[test]
    fn gitignore_hidden_git_and_binary_files_are_left_out() {
        let dir = folder(&[
            (".gitignore", "target/\n*.log\n!keep.log\n"),
            ("target/out.txt", "needle"),
            ("debug.log", "needle"),
            ("keep.log", "needle"),
            ("src/.gitignore", "generated.rs\n"),
            ("src/generated.rs", "needle"),
            ("src/real.rs", "needle"),
            (".hidden/x.txt", "needle"),
            (".git/config", "needle"),
        ]);
        std::fs::write(dir.path().join("blob.bin"), b"needle\0binary").expect("writes");
        let (found, _) = run(dir.path(), "needle", &SearchOptions::default());
        let names: Vec<_> = found.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["keep.log", "src/real.rs"]);
        // Hidden files count when asked for, and `.git` never does.
        let (found, _) = run(
            dir.path(),
            "needle",
            &SearchOptions {
                include_hidden: true,
                ..SearchOptions::default()
            },
        );
        let names: Vec<_> = found.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, [".hidden/x.txt", "keep.log", "src/real.rs"]);
    }

    #[test]
    fn a_gitignore_over_the_size_limit_is_not_read() {
        let dir = folder(&[
            (".gitignore", &format!("*.log\n# {}\n", "x".repeat(200))),
            ("debug.log", "needle"),
        ]);
        let options = SearchOptions {
            max_file_size: 100,
            ..SearchOptions::default()
        };
        let (found, summary) = run(dir.path(), "needle", &options);
        // The file is as good as absent, so its rules do not leave the log out.
        assert_eq!(found, [("debug.log".to_owned(), vec![0])]);
        assert_eq!(summary.files_searched, 1);
    }

    #[test]
    fn include_and_exclude_globs_and_the_size_limit_apply() {
        let dir = folder(&[
            ("a.rs", "needle"),
            ("b.toml", "needle"),
            ("vendor/c.rs", "needle"),
            ("big.txt", &format!("needle {}", "x".repeat(200))),
        ]);
        let options = SearchOptions {
            include: vec!["*.rs".to_owned()],
            exclude: vec!["vendor".to_owned()],
            ..SearchOptions::default()
        };
        let (found, _) = run(dir.path(), "needle", &options);
        assert_eq!(found, [("a.rs".to_owned(), vec![0])]);
        let small = SearchOptions {
            max_file_size: 100,
            ..SearchOptions::default()
        };
        let (found, summary) = run(dir.path(), "needle", &small);
        assert_eq!(found.len(), 3);
        assert_eq!(summary.files_skipped, 1);
    }

    #[test]
    fn the_result_limit_cuts_the_search_short_and_says_so() {
        let dir = folder(&[("a.txt", "needle\nneedle\nneedle\n"), ("b.txt", "needle\n")]);
        let options = SearchOptions {
            max_results: 2,
            ..SearchOptions::default()
        };
        let (found, summary) = run(dir.path(), "needle", &options);
        assert_eq!(found, [("a.txt".to_owned(), vec![0, 1])]);
        assert_eq!((summary.matches, summary.truncated), (2, true));
    }

    #[test]
    fn a_cancelled_search_reads_nothing_more() {
        let dir = folder(&[("a.txt", "needle")]);
        let summary = search(
            &*vireo_fs::local(),
            dir.path(),
            &query("needle"),
            &SearchOptions::default(),
            &AtomicBool::new(true),
            &|_| panic!("nothing is reported once cancelled"),
        )
        .expect("searches");
        assert_eq!(summary.files_searched, 0);
    }

    #[test]
    fn a_bad_query_is_refused_before_anything_is_read() {
        let dir = folder(&[]);
        let result = search(
            &*vireo_fs::local(),
            dir.path(),
            &SearchQuery {
                regex: true,
                ..query("(")
            },
            &SearchOptions::default(),
            &AtomicBool::new(false),
            &|_| {},
        );
        assert!(matches!(result, Err(SearchError::InvalidRegex(_))));
    }
}
