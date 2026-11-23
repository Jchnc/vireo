//! Searching the text of the screen and its history.

use std::ops::Range;

use regex::RegexBuilder;

use crate::text::CellLine;

/// Matches past this many are not collected; a pattern that hits everything
/// would otherwise build a list as long as the history is wide.
const MAX_MATCHES: usize = 50_000;

/// What to look for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    /// The text, or the pattern with [`regex`](Self::regex).
    pub text: String,
    /// Upper and lower case differ.
    pub case_sensitive: bool,
    /// Only matches that are not part of a longer word.
    pub whole_word: bool,
    /// `text` is a regular expression.
    pub regex: bool,
}

/// One hit, on a single line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    /// The line, counted from the oldest one in the history.
    pub row: usize,
    /// The cells it covers.
    pub cells: Range<u16>,
}

/// The pattern could not be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SearchError(String);

/// Every match of `query` in `lines`, in reading order. An empty query finds
/// nothing.
pub fn search(lines: &[CellLine], query: &SearchQuery) -> Result<Vec<SearchMatch>, SearchError> {
    if query.text.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = if query.regex {
        query.text.clone()
    } else {
        regex::escape(&query.text)
    };
    let regex = RegexBuilder::new(&pattern)
        .case_insensitive(!query.case_sensitive)
        .build()
        .map_err(|err| SearchError(describe(&err)))?;
    let mut matches = Vec::new();
    for (row, line) in lines.iter().enumerate() {
        let text = line.text();
        for found in regex.find_iter(text) {
            let bytes = found.range();
            if bytes.is_empty() || (query.whole_word && !is_whole_word(text, &bytes)) {
                continue;
            }
            matches.push(SearchMatch {
                row,
                cells: line.cells_of(bytes),
            });
            if matches.len() >= MAX_MATCHES {
                return Ok(matches);
            }
        }
    }
    Ok(matches)
}

/// Whether the match is not glued to a word on either side.
fn is_whole_word(text: &str, bytes: &Range<usize>) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let found = &text[bytes.clone()];
    let glued_before = found.chars().next().is_some_and(word)
        && text[..bytes.start].chars().next_back().is_some_and(word);
    let glued_after = found.chars().next_back().is_some_and(word)
        && text[bytes.end..].chars().next().is_some_and(word);
    !glued_before && !glued_after
}

/// The reason of a pattern error, which the library words over several lines.
fn describe(error: &regex::Error) -> String {
    let text = error.to_string();
    let reason = text
        .lines()
        .last()
        .map_or("", |line| line.strip_prefix("error: ").unwrap_or(line));
    let mut chars = reason.chars();
    chars.next().map_or_else(
        || "Invalid regular expression".to_owned(),
        |first| first.to_uppercase().chain(chars).collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Terminal;

    fn lines(text: &[&str]) -> Vec<CellLine> {
        text.iter().map(|line| CellLine::new(*line)).collect()
    }

    fn query(text: &str) -> SearchQuery {
        SearchQuery {
            text: text.to_owned(),
            ..SearchQuery::default()
        }
    }

    fn found(lines: &[CellLine], query: &SearchQuery) -> Vec<(usize, Range<u16>)> {
        search(lines, query)
            .expect("a usable query")
            .into_iter()
            .map(|m| (m.row, m.cells))
            .collect()
    }

    #[test]
    fn empty_query_finds_nothing() {
        assert_eq!(found(&lines(&["abc"]), &query("")), Vec::new());
    }

    #[test]
    fn plain_text_is_matched_literally_in_every_line() {
        let text = lines(&["a.c abc", "", "xa.c"]);

        assert_eq!(found(&text, &query("a.c")), [(0, 0..3), (2, 1..4)]);
    }

    #[test]
    fn case_is_ignored_unless_asked_for() {
        let text = lines(&["Error error ERROR"]);
        let mut query = query("error");

        assert_eq!(found(&text, &query), [(0, 0..5), (0, 6..11), (0, 12..17)]);
        query.case_sensitive = true;
        assert_eq!(found(&text, &query), [(0, 6..11)]);
    }

    #[test]
    fn whole_words_are_not_parts_of_longer_ones() {
        let text = lines(&["cat concat cat_x cat. (cat) cats"]);
        let mut query = query("cat");
        query.whole_word = true;

        assert_eq!(found(&text, &query), [(0, 0..3), (0, 17..20), (0, 23..26)]);
    }

    #[test]
    fn whole_word_applies_only_where_the_edge_is_a_word_character() {
        let text = lines(&["a -> b ->x"]);
        let mut query = query("->");
        query.whole_word = true;

        assert_eq!(found(&text, &query), [(0, 2..4), (0, 7..9)]);
    }

    #[test]
    fn regular_expressions_match_patterns() {
        let text = lines(&["error[E0308]: x", "warning: y"]);
        let query = SearchQuery {
            text: r"error\[E\d+\]|warn\w+".to_owned(),
            regex: true,
            ..SearchQuery::default()
        };

        assert_eq!(found(&text, &query), [(0, 0..12), (1, 0..7)]);
    }

    #[test]
    fn matches_that_take_no_text_are_dropped() {
        let query = SearchQuery {
            text: "x*".to_owned(),
            regex: true,
            ..SearchQuery::default()
        };

        assert_eq!(found(&lines(&["abxxc"]), &query), [(0, 2..4)]);
    }

    #[test]
    fn a_bad_pattern_is_an_error_with_a_short_reason() {
        let query = SearchQuery {
            text: "(".to_owned(),
            regex: true,
            ..SearchQuery::default()
        };

        let err = search(&lines(&["x"]), &query).expect_err("unclosed group");

        let message = err.to_string();
        assert!(!message.is_empty() && !message.contains('\n'), "{message}");
        assert!(message.starts_with(char::is_uppercase), "{message}");
        // The same text as a literal is fine.
        let literal = SearchQuery {
            regex: false,
            ..query
        };
        assert_eq!(found(&lines(&["a(b"]), &literal), [(0, 1..2)]);
    }

    #[test]
    fn cells_follow_wide_characters() {
        let terminal = Terminal::headless(20, 3);
        terminal.feed("\u{4f60}\u{597d} ab \u{4f60}".as_bytes());

        let all = terminal.cell_lines();

        assert_eq!(found(&all, &query("ab")), [(0, 5..7)]);
        assert_eq!(found(&all, &query("\u{4f60}")), [(0, 0..2), (0, 8..10)]);
    }

    #[test]
    fn history_lines_are_searched_before_the_screen() {
        let terminal = Terminal::headless(20, 2);
        terminal.feed(b"needle\r\nhay\r\nneedle\r\nhay");

        let matches = terminal.search(&query("needle")).expect("usable");

        assert_eq!(matches.iter().map(|m| m.row).collect::<Vec<_>>(), [0, 2]);
    }

    #[test]
    fn matches_are_capped() {
        let text = lines(&["a".repeat(MAX_MATCHES + 10).as_str()]);

        assert_eq!(found(&text, &query("a")).len(), MAX_MATCHES);
    }
}
