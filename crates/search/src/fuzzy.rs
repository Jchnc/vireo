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
        // `new` rather than `parse`: characters like `^` or `$` are common in
        // file names and must not turn into operators.
        let pattern = Pattern::new(
            query,
            CaseMatching::Smart,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );

        if pattern.atoms.is_empty() {
            return paths
                .iter()
                .take(limit)
                .enumerate()
                .map(|(index, _)| PathMatch {
                    index,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect();
        }
        if limit == 0 {
            return Vec::new();
        }

        self.candidates.clear();
        for (index, path) in paths.iter().enumerate() {
            let haystack = Utf32Str::new(path, &mut self.chars);
            let Some(score) = pattern.score(haystack, &mut self.matcher) else {
                continue;
            };
            // Scoring the file name again counts a name match twice, which is
            // what lifts it above a path that only matches in directories.
            let name = file_name(haystack);
            let bonus = pattern.score(name, &mut self.matcher).unwrap_or(0);
            self.candidates.push(Candidate {
                score: Reverse(score + bonus),
                len: path.len(),
                index,
            });
        }

        if self.candidates.len() > limit {
            self.candidates.select_nth_unstable(limit);
            self.candidates.truncate(limit);
        }
        self.candidates.sort_unstable();

        let mut result = Vec::with_capacity(self.candidates.len());
        for candidate in &self.candidates {
            let haystack = Utf32Str::new(&paths[candidate.index], &mut self.chars);
            let positions = positions(&pattern, &mut self.matcher, haystack);
            result.push(PathMatch {
                index: candidate.index,
                score: candidate.score.0,
                positions,
            });
        }
        result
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
}
