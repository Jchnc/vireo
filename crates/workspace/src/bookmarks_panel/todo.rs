//! Finding the things left to do: the comments that start with `TODO`,
//! `FIXME` or another tag of the settings that is listed.
//!
//! The project search finds the lines that hold one of the words; which of
//! those lines are comments that start with it is read here, with the
//! comment syntax of the file's language.

use vireo_language::{CommentSyntax, LanguageRegistry, find_in_line};
use vireo_search::{FileMatches, SearchQuery};

/// The most lines a scan of the folders delivers.
pub(super) const MAX_RESULTS: usize = 5_000;

/// What closes a block comment, which is no part of what is left to do.
const CLOSERS: [&str; 3] = ["*/", "-->", "--]]"];

/// A comment that starts with a listed tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Item {
    /// The line, from zero.
    pub line: usize,
    /// Index in the list of tags that was looked for.
    pub tag: usize,
    /// What the comment says after its tag.
    pub message: String,
}

/// The search for the lines that hold one of `words`, whole and in capitals,
/// or none when there is nothing to look for. Tags that are signs are not
/// words and are not looked for.
pub(super) fn query_for(words: &[String]) -> Option<SearchQuery> {
    let escaped: Vec<String> = words
        .iter()
        .filter(|word| is_word(word))
        .map(|word| regex::escape(word))
        .collect();
    (!escaped.is_empty()).then(|| SearchQuery {
        text: format!(r"\b(?:{})\b", escaped.join("|")),
        case_sensitive: true,
        whole_word: false,
        regex: true,
    })
}

/// Whether `tag` is a word, which is what a search can find.
fn is_word(tag: &str) -> bool {
    !tag.is_empty() && tag.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
}

/// The comments of `file` that start with one of `words`, in line order.
pub(super) fn items_of(
    file: &FileMatches,
    registry: &LanguageRegistry,
    words: &[String],
) -> Vec<Item> {
    let language = registry.for_path(&file.path, None);
    let syntax = language
        .as_deref()
        .map_or_else(CommentSyntax::generic, CommentSyntax::of);
    file.lines
        .iter()
        .filter_map(|line| {
            let found = find_in_line(&line.text, &syntax, words)?;
            Some(Item {
                line: line.line as usize,
                tag: found.tag,
                message: message_after(&line.text, found.end),
            })
        })
        .collect()
}

/// What a comment says after its tag: without the colon that follows it, the
/// name in parentheses that may stand between, and the end of a block comment.
fn message_after(line: &str, tag_end: usize) -> String {
    let mut rest = line[tag_end..].trim();
    if let Some(after) = rest.strip_prefix('(')
        && let Some((_, after)) = after.split_once(')')
    {
        rest = after.trim_start();
    }
    rest = rest.strip_prefix(':').unwrap_or(rest).trim();
    for closer in CLOSERS {
        if let Some(without) = rest.strip_suffix(closer) {
            rest = without.trim_end();
        }
    }
    rest.to_owned()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use vireo_search::LineMatch;

    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| (*word).to_owned()).collect()
    }

    fn file(path: &str, lines: &[(u32, &str)]) -> FileMatches {
        FileMatches {
            path: PathBuf::from(path),
            relative: path.to_owned(),
            lines: lines
                .iter()
                .map(|(line, text)| LineMatch {
                    line: *line,
                    text: (*text).to_owned(),
                    offset: 0,
                    ranges: Vec::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn the_search_is_for_the_words_whole_and_in_capitals() {
        let query = query_for(&words(&["TODO", "FIXME"])).expect("a query");
        assert_eq!(query.text, r"\b(?:TODO|FIXME)\b");
        assert!(query.regex && query.case_sensitive);
        // Signs are tinted but not listed, and a word is escaped.
        assert_eq!(
            query_for(&words(&["!", "A.B", "X"])).map(|query| query.text),
            Some(r"\b(?:X)\b".to_owned())
        );
        assert!(query_for(&words(&["!", "?", "//"])).is_none());
        assert!(query_for(&[]).is_none());
    }

    #[test]
    fn only_the_lines_whose_comment_starts_with_the_word_are_things_to_do() {
        let registry = LanguageRegistry::new();
        let found = items_of(
            &file(
                "src/main.rs",
                &[
                    (3, "    let x = 1; // TODO: handle overflow"),
                    (9, "let TODO = 2;"),
                    (14, "// see the TODO list"),
                    (20, "/// FIXME(jean): wrong for zero"),
                    (31, " * TODO fix the doc */"),
                    (40, "// TODOS are listed elsewhere"),
                ],
            ),
            &registry,
            &words(&["TODO", "FIXME"]),
        );
        assert_eq!(
            found,
            [
                Item {
                    line: 3,
                    tag: 0,
                    message: "handle overflow".into()
                },
                Item {
                    line: 20,
                    tag: 1,
                    message: "wrong for zero".into()
                },
                Item {
                    line: 31,
                    tag: 0,
                    message: "fix the doc".into()
                },
            ]
        );
    }

    #[test]
    fn a_file_of_another_language_is_read_with_its_comments() {
        let registry = LanguageRegistry::new();
        let found = items_of(
            &file(
                "tools/build.py",
                &[
                    (1, "x = 1  # TODO retry"),
                    (2, "y = 2  // TODO not a comment"),
                ],
            ),
            &registry,
            &words(&["TODO"]),
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].line, 1);
        // A file of no known language reads the common openers.
        let found = items_of(
            &file(
                "notes.xyz",
                &[(0, "-- TODO call them"), (1, "TODO plain text")],
            ),
            &registry,
            &words(&["TODO"]),
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].message, "call them");
    }

    #[test]
    fn what_a_comment_says_is_cut_from_its_tag_and_its_end() {
        let tag_end = |line: &str, tag: &str| line.find(tag).expect("there") + tag.len();
        let say = |line: &str| message_after(line, tag_end(line, "TODO"));
        assert_eq!(say("// TODO: a"), "a");
        assert_eq!(say("// TODO(jean): a"), "a");
        assert_eq!(say("// TODO (jean) a"), "a");
        assert_eq!(say("/* TODO later */"), "later");
        assert_eq!(say("<!-- TODO: markup -->"), "markup");
        assert_eq!(say("// TODO"), "");
        assert_eq!(say("// TODO(unclosed a"), "(unclosed a");
    }
}
