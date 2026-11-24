//! Where a project search runs: on the local disk or on another machine.
//!
//! The search panel talks to a [`TextSearch`] and neither knows nor cares
//! which one it has. [`LocalSearch`] walks a folder of this machine, using
//! the trigram index when there is one; other implementations (the SSH one
//! lives in `vireo-remote`) run the search elsewhere and report the same
//! [`FileMatches`].

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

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
