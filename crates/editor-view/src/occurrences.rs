//! Finding the other occurrences of the word or text at the cursor.
//!
//! What counts as a word is letters, digits and `_`, and the `word_chars` the language adds to
//! them (the `-` of a stylesheet's `font-size`, the `$` of a shell variable).

use std::ops::Range;

/// Longest selection, in bytes, whose other occurrences are highlighted.
const MAX_SELECTION_BYTES: usize = 100;

/// What to look for: the word at the cursor or the selected text.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Target {
    text: String,
    /// Whether matches must not touch other word characters.
    whole_word: bool,
    /// The selection's own columns, which are not an "other" occurrence.
    selected: Option<Range<usize>>,
}

impl Target {
    /// Byte columns of the occurrences in `line`.
    pub(crate) fn find_in<'a>(
        &'a self,
        line: &'a str,
        words: &'a [char],
    ) -> impl Iterator<Item = Range<usize>> + 'a {
        line.match_indices(&self.text)
            .map(|(start, found)| start..start + found.len())
            .filter(|range| !self.whole_word || is_whole_word(line, range, words))
    }

    /// Whether `columns` of the line holding the selection are the selection.
    pub(crate) fn is_selected(&self, columns: &Range<usize>) -> bool {
        self.selected.as_ref() == Some(columns)
    }
}

/// The target for `selection`, in byte columns of the single line `line`:
/// the word touching an empty selection, or the selected text if it is short
/// and not blank. `words` are the characters besides letters, digits and `_` that belong to words.
pub(crate) fn target(line: &str, selection: Range<usize>, words: &[char]) -> Option<Target> {
    if selection.is_empty() {
        let word = word_at(line, selection.start, words)?;
        return Some(Target {
            text: line[word].to_owned(),
            whole_word: true,
            selected: None,
        });
    }
    let text = line.get(selection.clone())?;
    let usable = text.len() <= MAX_SELECTION_BYTES
        && !text.contains(['\n', '\r'])
        && !text.trim().is_empty();
    usable.then(|| Target {
        text: text.to_owned(),
        whole_word: false,
        selected: Some(selection),
    })
}

/// The identifier touching byte column `column` of `line`; the one after
/// the column wins over the one before it.
fn word_at(line: &str, column: usize, words: &[char]) -> Option<Range<usize>> {
    if !line.is_char_boundary(column) {
        return None;
    }
    let belongs = |c: char| is_word_char(c, words);
    let before = line[..column].trim_end_matches(belongs).len();
    let after = line[column..].trim_start_matches(belongs).len();
    let range = before..line.len() - after;
    (!range.is_empty()).then_some(range)
}

/// Whether the match `range` is not part of a longer word.
fn is_whole_word(line: &str, range: &Range<usize>, words: &[char]) -> bool {
    let before = line[..range.start].chars().next_back();
    let after = line[range.end..].chars().next();
    let belongs = |c: char| is_word_char(c, words);
    !before.is_some_and(belongs) && !after.is_some_and(belongs)
}

/// Whether `c` belongs to a word: a letter, a digit, `_` or one of the `words` the language adds.
pub(crate) fn is_word_char(c: char, words: &[char]) -> bool {
    c.is_alphanumeric() || c == '_' || words.contains(&c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(line: &str, selection: Range<usize>) -> Vec<Range<usize>> {
        target(line, selection, &[])
            .map(|target| target.find_in(line, &[]).collect())
            .unwrap_or_default()
    }

    #[test]
    fn word_touches_the_cursor_on_either_side() {
        let line = "let foo_1 = bar;";
        assert_eq!(word_at(line, 4, &[]), Some(4..9));
        assert_eq!(word_at(line, 6, &[]), Some(4..9));
        assert_eq!(word_at(line, 9, &[]), Some(4..9));
        assert_eq!(word_at(line, 0, &[]), Some(0..3));
        assert_eq!(word_at(line, 15, &[]), Some(12..15));
    }

    #[test]
    fn word_is_missing_between_non_word_characters() {
        assert_eq!(word_at("a = (b)", 3, &[]), None);
        assert_eq!(word_at("a  b", 2, &[]), None);
        assert_eq!(word_at("", 0, &[]), None);
        assert_eq!(word_at("foo", 3, &[]), Some(0..3));
    }

    #[test]
    fn word_before_the_cursor_wins_only_when_none_follows() {
        assert_eq!(word_at("ab+cd", 2, &[]), Some(0..2));
        assert_eq!(word_at("ab+cd", 3, &[]), Some(3..5));
    }

    #[test]
    fn word_ignores_columns_inside_a_character() {
        assert_eq!(word_at("é", 1, &[]), None);
        assert_eq!(word_at("é", 2, &[]), Some(0..2));
    }

    #[test]
    fn unicode_identifiers_are_words() {
        let line = "naïve + naïve2 + naïve";
        assert_eq!(found(line, 0..0), vec![0..6, 19..25]);
        assert_eq!(word_at("日本語 x", 1, &[]), None);
        assert_eq!(word_at("日本語 x", 3, &[]), Some(0..9));
    }

    #[test]
    fn whole_words_only() {
        let line = "id identity _id id2 id id_ (id)";
        assert_eq!(found(line, 0..0), vec![0..2, 20..22, 28..30]);
    }

    #[test]
    fn underscores_belong_to_words() {
        let line = "a_b a_b_c _a_b a_b";
        assert_eq!(found(line, 1..1), vec![0..3, 15..18]);
    }

    #[test]
    fn matching_is_case_sensitive() {
        assert_eq!(found("Foo foo FOO foo", 4..4), vec![4..7, 12..15]);
    }

    #[test]
    fn digits_do_not_break_words() {
        assert_eq!(found("x1 x x1", 0..0), vec![0..2, 5..7]);
    }

    #[test]
    fn selection_matches_anywhere_and_marks_itself() {
        let line = "foo.bar(foo.bar) foo.baz";
        let wanted = target(line, 0..7, &[]).unwrap();
        let all: Vec<_> = wanted.find_in(line, &[]).collect();
        assert_eq!(all, vec![0..7, 8..15]);
        assert!(wanted.is_selected(&(0..7)));
        assert!(!wanted.is_selected(&(8..15)));
    }

    #[test]
    fn selection_inside_a_word_matches_inside_words() {
        assert_eq!(found("abcabc xabcx", 0..3), vec![0..3, 3..6, 8..11]);
    }

    #[test]
    fn selection_matches_do_not_overlap() {
        assert_eq!(found("aaaa", 0..2), vec![0..2, 2..4]);
    }

    #[test]
    fn cursor_words_have_no_selection_to_exclude() {
        let target = target("foo foo", 1..1, &[]).unwrap();
        assert!(!target.is_selected(&(0..3)));
    }

    #[test]
    fn blank_long_or_misaligned_selections_are_ignored() {
        assert_eq!(target("a    b", 1..5, &[]), None);
        assert_eq!(target("a\tb", 1..2, &[]), None);
        let long = "x".repeat(MAX_SELECTION_BYTES + 1);
        assert_eq!(target(&long, 0..long.len(), &[]), None);
        assert!(target(&long, 0..MAX_SELECTION_BYTES, &[]).is_some());
        assert_eq!(target("é", 0..1, &[]), None);
    }

    #[test]
    fn selection_may_hold_punctuation_and_spaces() {
        assert_eq!(found("a, b; a, b", 0..4), vec![0..4, 6..10]);
    }

    #[test]
    fn the_extra_characters_of_a_language_join_a_word() {
        let line = "font-size font size font-size";
        let dashed = |selection: Range<usize>| -> Vec<Range<usize>> {
            target(line, selection, &['-'])
                .map(|target| target.find_in(line, &['-']).collect())
                .unwrap_or_default()
        };
        assert_eq!(dashed(2..2), vec![0..9, 20..29]);
        assert_eq!(word_at(line, 2, &['-']), Some(0..9));
        // Without them the dash ends the word and `font` matches inside `font-size`.
        assert_eq!(found(line, 2..2), vec![0..4, 10..14, 20..24]);
    }
}
