//! Where a project search runs: on the local disk or on another machine.
//!
//! The search panel talks to a [`TextSearch`] and neither knows nor cares
//! which one it has. [`LocalSearch`] walks a folder of this machine, using
//! the trigram index when there is one; other implementations (the SSH one
//! lives in `vireo-remote`) run the search elsewhere and report the same
//! [`FileMatches`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use ignore::overrides::{Override, OverrideBuilder};

use crate::index::IndexHandle;
use crate::text::{
    FileMatches, SearchError, SearchOptions, SearchQuery, SearchSummary, search_indexed,
};

/// Searches the text of the files of one folder.
pub trait TextSearch: Send + Sync + 'static {
    /// Looks for `query` in the folder's files, as [`search`](crate::search)
    /// does for a local one: `.gitignore` is honoured, binary files are
    /// skipped and `on_file` gets each file's matches as soon as they are
    /// known, in no particular order. Setting `cancel` ends the search early;
    /// the summary then covers what was found so far.
    ///
    /// # Errors
    /// [`SearchError`] when the query or a glob is invalid, or the search
    /// could not run at all.
    fn search(
        &self,
        query: &SearchQuery,
        options: &SearchOptions,
        cancel: &AtomicBool,
        on_file: &(dyn Fn(FileMatches) + Sync),
    ) -> Result<SearchSummary, SearchError>;
}

/// A folder on this machine, optionally with the index that lets a search
/// skip files that cannot match.
#[derive(Clone)]
pub struct LocalSearch {
    root: PathBuf,
    index: IndexHandle,
}

impl LocalSearch {
    /// Searches `root`, consulting `index` when it holds that folder.
    pub fn new(root: PathBuf, index: IndexHandle) -> Self {
        Self { root, index }
    }
}

impl TextSearch for LocalSearch {
    fn search(
        &self,
        query: &SearchQuery,
        options: &SearchOptions,
        cancel: &AtomicBool,
        on_file: &(dyn Fn(FileMatches) + Sync),
    ) -> Result<SearchSummary, SearchError> {
        search_indexed(&self.root, query, options, &self.index, cancel, on_file)
    }
}

/// The folders of a window searched one after the other, as one search.
///
/// Every folder gets the query and the options as they are, so the include
/// and exclude globs are read relative to each folder's own root, and the
/// results come in folder order. `max_results` counts the matching lines of
/// all folders together.
#[derive(Clone, Default)]
pub struct MultiSearch {
    parts: Vec<Arc<dyn TextSearch>>,
}

impl MultiSearch {
    /// A search over `parts`, in the order given.
    pub fn new(parts: Vec<Arc<dyn TextSearch>>) -> Self {
        Self { parts }
    }
}

impl TextSearch for MultiSearch {
    fn search(
        &self,
        query: &SearchQuery,
        options: &SearchOptions,
        cancel: &AtomicBool,
        on_file: &(dyn Fn(FileMatches) + Sync),
    ) -> Result<SearchSummary, SearchError> {
        let delivered = AtomicUsize::new(0);
        let mut total = SearchSummary::default();
        for part in &self.parts {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let remaining = options
                .max_results
                .saturating_sub(delivered.load(Ordering::Relaxed));
            if remaining == 0 {
                total.truncated = true;
                break;
            }
            let own = SearchOptions {
                max_results: remaining,
                ..options.clone()
            };
            let summary = part.search(query, &own, cancel, &|file| {
                delivered.fetch_add(file.lines.len(), Ordering::Relaxed);
                on_file(file);
            })?;
            total.files_searched += summary.files_searched;
            total.files_skipped += summary.files_skipped;
            total.matches += summary.matches;
            total.truncated |= summary.truncated;
        }
        Ok(total)
    }
}

/// Decides which result paths a search may report, for searchers whose
/// program cannot apply the include and exclude globs, the hidden-file rule
/// and the `.git` rule itself. The decisions are those of the local walk.
#[derive(Debug)]
pub struct PathFilter {
    globs: Option<Override>,
    include_hidden: bool,
}

impl PathFilter {
    /// A filter for the globs and hidden-file setting of `options`.
    ///
    /// # Errors
    /// [`SearchError::InvalidGlob`] when a glob does not parse.
    pub fn new(options: &SearchOptions) -> Result<Self, SearchError> {
        let globs = if options.include.is_empty() && options.exclude.is_empty() {
            None
        } else {
            let mut builder = OverrideBuilder::new("");
            for glob in &options.include {
                builder.add(glob)?;
            }
            for glob in &options.exclude {
                builder.add(&format!("!{glob}"))?;
            }
            Some(builder.build()?)
        };
        Ok(Self {
            globs,
            include_hidden: options.include_hidden,
        })
    }

    /// Whether the file at `relative` (a `/` separated path below the
    /// search root) may be reported.
    #[must_use]
    pub fn allows(&self, relative: &str) -> bool {
        let parts: Vec<&str> = relative
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        if parts.contains(&".git") {
            return false;
        }
        if !self.include_hidden && parts.iter().any(|part| part.starts_with('.')) {
            return false;
        }
        let Some(globs) = &self.globs else {
            return true;
        };
        let mut path = String::new();
        for (index, part) in parts.iter().enumerate() {
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(part);
            let is_dir = index + 1 < parts.len();
            if globs.matched(&path, is_dir).is_ignore() {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder that finds `lines` matching lines in each of `files` files.
    struct Fake {
        name: &'static str,
        files: usize,
        lines: usize,
        seen: std::sync::Mutex<Vec<SearchOptions>>,
    }

    impl Fake {
        fn new(name: &'static str, files: usize, lines: usize) -> Arc<Self> {
            Arc::new(Self {
                name,
                files,
                lines,
                seen: std::sync::Mutex::new(Vec::new()),
            })
        }
    }

    impl TextSearch for Fake {
        fn search(
            &self,
            _: &SearchQuery,
            options: &SearchOptions,
            _: &AtomicBool,
            on_file: &(dyn Fn(FileMatches) + Sync),
        ) -> Result<SearchSummary, SearchError> {
            self.seen.lock().expect("lock").push(options.clone());
            let mut summary = SearchSummary::default();
            for file in 0..self.files {
                if summary.matches + self.lines > options.max_results {
                    summary.truncated = true;
                    break;
                }
                let relative = format!("{}/{file}.txt", self.name);
                on_file(FileMatches {
                    path: PathBuf::from(&relative),
                    relative,
                    lines: vec![
                        crate::text::LineMatch {
                            line: 0,
                            text: "x".to_owned(),
                            offset: 0,
                            ranges: std::iter::once(0..1).collect(),
                        };
                        self.lines
                    ],
                });
                summary.files_searched += 1;
                summary.matches += self.lines;
            }
            Ok(summary)
        }
    }

    fn query() -> SearchQuery {
        SearchQuery {
            text: "x".to_owned(),
            case_sensitive: false,
            whole_word: false,
            regex: false,
        }
    }

    fn run(search: &MultiSearch, options: &SearchOptions) -> (SearchSummary, Vec<String>) {
        let found = std::sync::Mutex::new(Vec::new());
        let summary = search
            .search(&query(), options, &AtomicBool::new(false), &|file| {
                found.lock().expect("lock").push(file.relative);
            })
            .expect("a search");
        (summary, found.into_inner().expect("lock"))
    }

    #[test]
    fn each_folder_is_searched_with_the_options_as_given_and_results_come_in_order() {
        let (api, web) = (Fake::new("api", 2, 1), Fake::new("web", 1, 3));
        let search = MultiSearch::new(vec![api.clone(), web.clone()]);
        let options = SearchOptions {
            include: vec!["*.txt".to_owned()],
            ..SearchOptions::default()
        };

        let (summary, files) = run(&search, &options);

        assert_eq!(files, ["api/0.txt", "api/1.txt", "web/0.txt"]);
        assert_eq!((summary.files_searched, summary.matches), (3, 5));
        assert!(!summary.truncated);
        // The globs reach every folder untouched: they are read from its own root.
        for fake in [api, web] {
            assert_eq!(fake.seen.lock().expect("lock")[0].include, ["*.txt"]);
        }
    }

    #[test]
    fn the_cap_on_results_is_shared_by_the_folders() {
        let (api, web) = (Fake::new("api", 3, 1), Fake::new("web", 3, 1));
        let search = MultiSearch::new(vec![api, web.clone()]);
        let options = SearchOptions {
            max_results: 4,
            ..SearchOptions::default()
        };

        let (summary, files) = run(&search, &options);

        assert_eq!(files.len(), 4);
        assert_eq!(summary.matches, 4);
        assert!(summary.truncated);
        assert_eq!(web.seen.lock().expect("lock")[0].max_results, 1);
    }

    #[test]
    fn a_search_that_was_cancelled_stops_before_the_next_folder() {
        let (api, web) = (Fake::new("api", 1, 1), Fake::new("web", 1, 1));
        let search = MultiSearch::new(vec![api, web.clone()]);

        let summary = search
            .search(
                &query(),
                &SearchOptions::default(),
                &AtomicBool::new(true),
                &|_| {},
            )
            .expect("a search");

        assert_eq!(summary, SearchSummary::default());
        assert!(web.seen.lock().expect("lock").is_empty());
    }

    fn filter(include: &[&str], exclude: &[&str], hidden: bool) -> PathFilter {
        PathFilter::new(&SearchOptions {
            include: include.iter().map(|glob| (*glob).to_owned()).collect(),
            exclude: exclude.iter().map(|glob| (*glob).to_owned()).collect(),
            include_hidden: hidden,
            ..SearchOptions::default()
        })
        .expect("globs parse")
    }

    #[test]
    fn without_globs_everything_but_git_and_hidden_files_passes() {
        let all = filter(&[], &[], false);
        assert!(all.allows("src/main.rs"));
        assert!(!all.allows(".git/config"));
        assert!(!all.allows("src/.cache/x"));
        assert!(!all.allows(".env"));
        let hidden = filter(&[], &[], true);
        assert!(hidden.allows(".env"));
        assert!(!hidden.allows(".git/config"));
    }

    #[test]
    fn include_globs_work_like_the_local_walk() {
        let rust = filter(&["*.rs"], &[], false);
        assert!(rust.allows("a.rs"));
        assert!(rust.allows("deep/er/a.rs"));
        assert!(!rust.allows("a.toml"));
        let docs = filter(&["docs/**"], &[], false);
        assert!(docs.allows("docs/guide/a.md"));
        assert!(!docs.allows("src/a.md"));
    }

    #[test]
    fn exclude_globs_win_and_cover_whole_folders() {
        let narrowed = filter(&["*.js"], &["vendor", "*.min.js"], false);
        assert!(narrowed.allows("app/a.js"));
        assert!(!narrowed.allows("vendor/lib.js"));
        assert!(!narrowed.allows("app/vendor/lib.js"));
        assert!(!narrowed.allows("app/a.min.js"));
    }
}
