//! Fuzzy ranking of file paths for the quick open list.

use std::cmp::Reverse;
use std::sync::Arc;

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// One ranked path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathMatch {
    /// Index of the path in the slice given to [`PathMatcher::rank`].
    pub index: usize,
    /// Higher is better. Only comparable within one `rank` call.
    pub score: u32,
    /// Sorted, unique character positions in the path to highlight. Positions
    /// count Unicode grapheme clusters, which equals `char` indices for
    /// precomposed text. Empty for an empty query.
    pub positions: Vec<u32>,
}

/// The best paths of a ranking and every path that matched.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ranked {
    /// The best matches first, up to the limit.
    pub top: Vec<PathMatch>,
    /// Indices of every path that matched, ascending: all the paths a longer
    /// query can still match. Empty for an empty query.
    pub matched: Vec<u32>,
}

/// Extra score for the path at an index, as for a file opened lately.
/// Slices of these are sorted by index.
pub type Boost = (u32, u32);

/// Ranking key: score descending, then shorter path, then original order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Candidate {
    score: Reverse<u32>,
    len: usize,
    index: usize,
}

/// Reusable fuzzy matcher for `/`-separated paths.
///
/// Keeping one instance alive between keystrokes avoids reallocating the
/// matcher's scratch memory on every query.
pub struct PathMatcher {
    matcher: Matcher,
    chars: Vec<char>,
    candidates: Vec<Candidate>,
}

impl Default for PathMatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl PathMatcher {
    /// Creates a matcher with path-aware scoring.
    pub fn new() -> Self {
        Self {
            matcher: Matcher::new(Config::DEFAULT.match_paths()),
            chars: Vec::new(),
            candidates: Vec::new(),
        }
    }

    /// Returns the best `limit` paths for `query`, best first.
    ///
    /// Matching is smart-case (an uppercase letter makes the word case
    /// sensitive) and ignores accents on latin letters. Whitespace separates
    /// words that must all match. Matches inside the file name outrank
    /// matches that only land in directories. An empty query returns the
    /// first `limit` paths in their original order.
    pub fn rank(&mut self, query: &str, paths: &[Arc<str>], limit: usize) -> Vec<PathMatch> {
        self.rank_within(query, paths, None, &[], limit).top
    }

    /// Like [`rank`](Self::rank), but looks only at the paths `within` lists
    /// (every path when `None`) and adds each [`Boost`] to the score of its
    /// path. It also reports every path that matched, so that a longer query
    /// can start from those, see [`narrows`].
    pub fn rank_within(
        &mut self,
        query: &str,
        paths: &[Arc<str>],
        within: Option<&[u32]>,
        boosts: &[Boost],
        limit: usize,
    ) -> Ranked {
        // `new` rather than `parse`: characters like `^` or `$` are common in
        // file names and must not turn into operators.
        let pattern = Pattern::new(
            query,
            CaseMatching::Smart,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );

        if pattern.atoms.is_empty() {
            let top = paths
                .iter()
                .take(limit)
                .enumerate()
                .map(|(index, _)| PathMatch {
                    index,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect();
            return Ranked {
                top,
                matched: Vec::new(),
            };
        }

        self.candidates.clear();
        let mut matched = Vec::new();
        match within {
            Some(within) => {
                for &index in within {
                    self.consider(&pattern, paths, index as usize, boosts, &mut matched);
                }
            }
            None => {
                for index in 0..paths.len() {
                    self.consider(&pattern, paths, index, boosts, &mut matched);
                }
            }
        }

        if self.candidates.len() > limit {
            self.candidates.select_nth_unstable(limit);
            self.candidates.truncate(limit);
        }
        self.candidates.sort_unstable();

        let mut top = Vec::with_capacity(self.candidates.len());
        for candidate in &self.candidates {
            let haystack = Utf32Str::new(&paths[candidate.index], &mut self.chars);
            let positions = positions(&pattern, &mut self.matcher, haystack);
            top.push(PathMatch {
                index: candidate.index,
                score: candidate.score.0,
                positions,
            });
        }
        Ranked { top, matched }
    }

    /// Scores the path at `index`, keeping it as a candidate and noting it
    /// in `matched` when it matches.
    fn consider(
        &mut self,
        pattern: &Pattern,
        paths: &[Arc<str>],
        index: usize,
        boosts: &[Boost],
        matched: &mut Vec<u32>,
    ) {
        let Some(path) = paths.get(index) else {
            return;
        };
        let haystack = Utf32Str::new(path, &mut self.chars);
        let Some(score) = pattern.score(haystack, &mut self.matcher) else {
            return;
        };
        // Scoring the file name again counts a name match twice, which is
        // what lifts it above a path that only matches in directories.
        let name = file_name(haystack);
        let bonus = pattern.score(name, &mut self.matcher).unwrap_or(0);
        let at = u32::try_from(index).unwrap_or(u32::MAX);
        let boost = boosts
            .binary_search_by_key(&at, |&(at, _)| at)
            .map_or(0, |found| boosts[found].1);
        self.candidates.push(Candidate {
            score: Reverse(score.saturating_add(bonus).saturating_add(boost)),
            len: path.len(),
            index,
        });
        matched.push(at);
    }
}

/// Whether every path that matches `next` also matches `previous`, so that
/// ranking `next` can start from what `previous` matched. That is so when
/// `next` is `previous` with more typed after it.
pub fn narrows(previous: &str, next: &str) -> bool {
    !previous.trim().is_empty() && next.starts_with(previous)
}

/// A fuzzy search that remembers what the last query matched: a query that
/// extends it only looks at those paths, which keeps typing fast in a large
/// project. The paths must stay the same between calls.
#[derive(Default)]
pub struct PathSearch {
    matcher: PathMatcher,
    query: String,
    matched: Vec<u32>,
    scanned: usize,
}

impl PathSearch {
    /// Creates a search that has not seen a query yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the best `limit` paths for `query`, best first, as
    /// [`PathMatcher::rank_within`] does.
    pub fn search(
        &mut self,
        query: &str,
        paths: &[Arc<str>],
        boosts: &[Boost],
        limit: usize,
    ) -> Vec<PathMatch> {
        let within = narrows(&self.query, query).then_some(self.matched.as_slice());
        self.scanned = within.map_or(paths.len(), <[u32]>::len);
        let ranked = self
            .matcher
            .rank_within(query, paths, within, boosts, limit);
        self.query.clear();
        self.query.push_str(query);
        self.matched = ranked.matched;
        ranked.top
    }

    /// How many paths the last search looked at.
    pub fn scanned(&self) -> usize {
        self.scanned
    }

    /// How many paths the last query matched, of which it returned the best.
    pub fn matched(&self) -> usize {
        self.matched.len()
    }
}

/// The part of `path` after the last `/`.
fn file_name(path: Utf32Str<'_>) -> Utf32Str<'_> {
    let start = (0..path.len())
        .rev()
        .find(|&i| path.get(u32::try_from(i).unwrap_or(u32::MAX)) == '/')
        .map_or(0, |i| i + 1);
    path.slice(start..)
}

/// Highlight positions, preferring the file name when it matches on its own,
/// which is the match the ranking rewarded.
fn positions(pattern: &Pattern, matcher: &mut Matcher, path: Utf32Str<'_>) -> Vec<u32> {
    let name = file_name(path);
    let offset = u32::try_from(path.len() - name.len()).unwrap_or(0);
    let mut positions = Vec::new();
    if pattern.indices(name, matcher, &mut positions).is_some() {
        for position in &mut positions {
            *position += offset;
        }
    } else {
        positions.clear();
        pattern.indices(path, matcher, &mut positions);
    }
    positions.sort_unstable();
    positions.dedup();
    positions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(items: &[&str]) -> Vec<Arc<str>> {
        items.iter().map(|p| Arc::from(*p)).collect()
    }

    fn rank(query: &str, items: &[&str], limit: usize) -> Vec<PathMatch> {
        PathMatcher::new().rank(query, &paths(items), limit)
    }

    #[test]
    fn file_name_match_beats_directory_match() {
        let items = ["domain/xyz.rs", "src/main.rs"];
        let result = rank("main", &items, 10);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].index, 1);
        assert!(result[0].score > result[1].score);
    }

    #[test]
    fn exact_name_beats_longer_name() {
        let items = ["src/mainframe.rs", "src/main.rs"];
        assert_eq!(rank("main.rs", &items, 10)[0].index, 1);
    }

    #[test]
    fn shorter_path_wins_ties_then_order() {
        let items = ["a/b/lib.rs", "lib.rs", "x/lib.rs", "y/lib.rs"];
        let order: Vec<usize> = rank("lib.rs", &items, 10).iter().map(|m| m.index).collect();
        assert_eq!(order[0], 1);
        let x = order.iter().position(|&i| i == 2).unwrap();
        let y = order.iter().position(|&i| i == 3).unwrap();
        assert!(x < y);
    }

    #[test]
    fn positions_point_at_matched_characters() {
        let items = ["src/main.rs"];
        let result = rank("main", &items, 10);
        assert_eq!(result[0].positions, vec![4, 5, 6, 7]);
    }

    #[test]
    fn positions_are_char_indices_for_unicode() {
        let items = ["日本語/ñandú.rs"];
        let result = rank("ñandú", &items, 10);
        assert_eq!(result[0].positions, vec![4, 5, 6, 7, 8]);

        // Accents are ignored for lowercase needles.
        let result = rank("nandu", &items, 10);
        assert_eq!(result[0].positions, vec![4, 5, 6, 7, 8]);
    }

    #[test]
    fn multiple_words_must_all_match() {
        let items = ["src/editor/view.rs", "src/editor/model.rs", "src/view.rs"];
        let result = rank("editor view", &items, 10);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].index, 0);
        assert!(result[0].positions.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn smart_case_is_sensitive_with_uppercase() {
        let items = ["src/readme.md", "src/README.md"];
        assert_eq!(rank("readme", &items, 10).len(), 2);
        let result = rank("README", &items, 10);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].index, 1);
    }

    #[test]
    fn empty_query_returns_first_paths_in_order() {
        let items = ["c", "a", "b"];
        let result = rank("  ", &items, 2);
        assert_eq!(result.iter().map(|m| m.index).collect::<Vec<_>>(), [0, 1]);
        assert!(result.iter().all(|m| m.positions.is_empty()));
    }

    #[test]
    fn limit_keeps_the_best_matches() {
        let items: Vec<String> = (0..50).map(|i| format!("dir{i}/file.rs")).collect();
        let refs: Vec<&str> = items.iter().map(String::as_str).collect();
        let mut all = rank("file", &refs, 100);
        let top = rank("file", &refs, 5);
        assert_eq!(top.len(), 5);
        all.truncate(5);
        assert_eq!(top, all);
        assert_eq!(rank("file", &refs, 0).len(), 0);
    }

    #[test]
    fn no_match_returns_nothing() {
        assert_eq!(rank("zzz", &["src/main.rs"], 10).len(), 0);
    }

    #[test]
    fn matcher_is_reusable() {
        let items = paths(&["src/main.rs", "src/lib.rs"]);
        let mut matcher = PathMatcher::new();
        assert_eq!(matcher.rank("lib", &items, 10)[0].index, 1);
        assert_eq!(matcher.rank("main", &items, 10)[0].index, 0);
    }

    #[test]
    fn every_match_is_reported_not_only_the_best() {
        let items = paths(&["a/lib.rs", "b/main.rs", "c/lib.rs", "d/other.rs"]);
        let ranked = PathMatcher::new().rank_within("lib", &items, None, &[], 1);
        assert_eq!(ranked.top.len(), 1);
        assert_eq!(ranked.matched, [0, 2]);
        let empty = PathMatcher::new().rank_within("", &items, None, &[], 2);
        assert_eq!(empty.top.len(), 2);
        assert_eq!(empty.matched, Vec::<u32>::new());
    }

    #[test]
    fn ranking_within_a_subset_ignores_the_other_paths() {
        let items = paths(&["a/lib.rs", "b/lib.rs", "c/lib.rs"]);
        let ranked = PathMatcher::new().rank_within("lib", &items, Some(&[2, 0]), &[], 10);
        let order: Vec<usize> = ranked.top.iter().map(|m| m.index).collect();
        assert_eq!(order, [0, 2]);
        assert_eq!(ranked.matched, [2, 0]);
        // Indices past the end are skipped.
        let ranked = PathMatcher::new().rank_within("lib", &items, Some(&[9, 1]), &[], 10);
        assert_eq!(ranked.matched, [1]);
    }

    #[test]
    fn a_boost_lifts_a_path_over_a_better_match() {
        let items = paths(&["src/main.rs", "src/domain/main_menu.rs"]);
        let plain = PathMatcher::new().rank_within("main", &items, None, &[], 10);
        assert_eq!(plain.top[0].index, 0);
        let boosted = PathMatcher::new().rank_within("main", &items, None, &[(1, 5_000)], 10);
        assert_eq!(boosted.top[0].index, 1);
        // A boost never makes a path match.
        let none = PathMatcher::new().rank_within("zzz", &items, None, &[(1, 5_000)], 10);
        assert_eq!(none.top, Vec::new());
    }

    #[test]
    fn only_an_extended_query_narrows() {
        assert!(narrows("ma", "mai"));
        assert!(narrows("ma", "ma x"));
        assert!(!narrows("mai", "ma"));
        assert!(!narrows("ma", "Ma"));
        assert!(!narrows("", "ma"));
        assert!(!narrows("  ", "  ma"));
        assert!(narrows("ma", "ma"));
    }

    #[test]
    fn typing_narrows_the_search_without_changing_the_result() {
        let items: Vec<String> = (0..400)
            .map(|i| {
                format!(
                    "crates/part{}/src/{}_{i}.rs",
                    i % 7,
                    ["main", "lib", "mod"][i % 3]
                )
            })
            .collect();
        let refs: Vec<&str> = items.iter().map(String::as_str).collect();
        let all = paths(&refs);
        let mut search = PathSearch::new();
        let mut matcher = PathMatcher::new();
        for query in [
            "m", "ma", "mai", "main", "main_1", "main_12", "main_1", "ma",
        ] {
            let found = search.search(query, &all, &[], 25);
            assert_eq!(found, matcher.rank(query, &all, 25), "{query}");
        }
        // The first query looked at everything, the second only at its matches.
        let mut search = PathSearch::new();
        search.search("m", &all, &[], 25);
        assert_eq!(search.scanned(), all.len());
        search.search("ma", &all, &[], 25);
        assert!(search.scanned() < all.len());
        // Backspacing, or typing something else, starts over.
        search.search("m", &all, &[], 25);
        assert_eq!(search.scanned(), all.len());
    }
}
