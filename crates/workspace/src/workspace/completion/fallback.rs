//! What completes a word when no language server and no extension answers: the words the
//! language reserves and the words the text already has.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use ropey::Rope;
use vireo_editor_view::{Completion, CompletionKind};

use crate::workspace::snippets::word_start;

/// How much text around the cursor is read for words, in bytes; a larger file is not read
/// whole, so that a keystroke never waits on it.
const READ_AROUND: usize = 128 * 1024;

/// The shortest word of the text that is offered.
const SHORTEST_WORD: usize = 3;

/// The most words of the text that are offered.
const MOST_WORDS: usize = 200;

/// Whether `c` belongs to a word.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The text of `rope` within `span`, which is moved to character boundaries.
fn read(rope: &Rope, span: Range<usize>) -> String {
    let start = rope.char_to_byte(rope.byte_to_char(span.start));
    let end = rope.char_to_byte(rope.byte_to_char(span.end.min(rope.len_bytes())));
    rope.byte_slice(start..end).to_string()
}

/// The words of `text` that start with `prefix`, apart from `prefix` itself, with how often each
/// is found. The case of the letters is not told apart when matching.
fn words_with(text: &str, prefix: &str) -> HashMap<String, usize> {
    let lowered = prefix.to_lowercase();
    let mut found: HashMap<String, usize> = HashMap::new();
    for word in text.split(|c: char| !is_word(c)) {
        if word.chars().count() >= SHORTEST_WORD
            && word != prefix
            && !word.starts_with(|c: char| c.is_ascii_digit())
            && word.to_lowercase().starts_with(&lowered)
        {
            *found.entry(word.to_owned()).or_default() += 1;
        }
    }
    found
}

/// The items that complete the word before `offset`, each with the text it is sorted by: the
/// `keywords` of the language first, then the words of the text near the cursor, the most
/// frequent first. A word that is not started offers nothing.
pub(in crate::workspace) fn complete<'a>(
    rope: &Rope,
    offset: usize,
    keywords: impl Iterator<Item = &'a str>,
) -> Vec<(String, Completion)> {
    let start = word_start(rope, offset);
    if start == offset {
        return Vec::new();
    }
    let prefix = read(rope, start..offset);
    let replace = start..offset;
    let item = |label: &str, kind: CompletionKind, detail: Option<&str>| Completion {
        label: label.to_owned(),
        detail: detail.map(ToOwned::to_owned),
        documentation: None,
        kind,
        filter_text: label.to_owned(),
        insert_text: label.to_owned(),
        replace: replace.clone(),
        stops: Vec::new(),
        additional_edits: Vec::new(),
        resolve: None,
        preselect: false,
    };

    let lowered = prefix.to_lowercase();
    let mut seen: HashSet<String> = HashSet::new();
    let mut items = Vec::new();
    for word in keywords {
        if word != prefix
            && word.to_lowercase().starts_with(&lowered)
            && seen.insert(word.to_owned())
        {
            items.push((
                format!("0{word}"),
                item(word, CompletionKind::Keyword, None),
            ));
        }
    }

    // The word that is being typed would otherwise offer itself.
    let end = offset
        + rope
            .chars_at(rope.byte_to_char(offset))
            .take_while(|c| is_word(*c))
            .map(char::len_utf8)
            .sum::<usize>();
    let mut text = read(rope, offset.saturating_sub(READ_AROUND)..start);
    text.push(' ');
    text.push_str(&read(rope, end..offset.saturating_add(READ_AROUND)));
    let mut words: Vec<(String, usize)> = words_with(&text, &prefix).into_iter().collect();
    words.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (rank, (word, _)) in words.into_iter().take(MOST_WORDS).enumerate() {
        // A word the language reserves is already offered as that.
        if seen.insert(word.clone()) {
            items.push((
                format!("1{rank:04}{word}"),
                item(&word, CompletionKind::Other, Some("word in this file")),
            ));
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(items: &[(String, Completion)]) -> Vec<&str> {
        items.iter().map(|(_, item)| item.label.as_str()).collect()
    }

    fn at_end_of(text: &str, marker: &str) -> (Rope, usize) {
        let offset = text.find(marker).expect("marker") + marker.len();
        (Rope::from_str(text), offset)
    }

    #[test]
    fn the_keywords_of_the_language_complete_a_started_word() {
        let (rope, offset) = at_end_of("fn main() { ma }", "{ ma");
        let items = complete(&rope, offset, ["match", "mod", "mut"].into_iter());
        assert_eq!(labels(&items), ["match", "main"]);
        assert_eq!(items[0].1.kind, CompletionKind::Keyword);
        assert_eq!(items[1].1.kind, CompletionKind::Other);
    }

    #[test]
    fn the_words_of_the_text_come_after_the_keywords_most_frequent_first() {
        let text = "total count counter counter value cou";
        let (rope, offset) = at_end_of(text, "value cou");
        let items = complete(&rope, offset, ["country"].into_iter());
        assert_eq!(labels(&items), ["country", "counter", "count"]);
        let mut sorted: Vec<_> = items.iter().map(|(sort, _)| sort.clone()).collect();
        sorted.sort();
        assert_eq!(
            sorted,
            items
                .iter()
                .map(|(sort, _)| sort.clone())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_word_that_is_typed_does_not_offer_itself() {
        let (rope, offset) = at_end_of("alpha alphabet alp", "alphabet alp");
        let items = complete(&rope, offset, std::iter::empty());
        assert_eq!(labels(&items), ["alpha", "alphabet"]);
        let (rope, offset) = at_end_of("alpha alphabet alp", "alpha alp");
        let items = complete(&rope, offset, std::iter::empty());
        assert!(items.iter().all(|(_, item)| item.label != "alp"));
    }

    #[test]
    fn a_word_that_is_complete_is_not_offered_again() {
        let (rope, offset) = at_end_of("let value = value", "= value");
        let items = complete(&rope, offset, ["value"].into_iter());
        assert!(items.is_empty(), "{:?}", labels(&items));
    }

    #[test]
    fn nothing_is_offered_before_a_word_is_started() {
        let (rope, offset) = at_end_of("let value = ", "= ");
        assert!(
            complete(&rope, offset, ["let"].into_iter()).is_empty(),
            "offered"
        );
        let (rope, offset) = at_end_of("let value.", "value.");
        assert!(
            complete(&rope, offset, ["let"].into_iter()).is_empty(),
            "offered"
        );
    }

    #[test]
    fn the_case_of_the_letters_is_not_told_apart() {
        let (rope, offset) = at_end_of("sel", "sel");
        let items = complete(&rope, offset, ["SELECT", "SET"].into_iter());
        assert_eq!(labels(&items), ["SELECT"]);
    }

    #[test]
    fn short_words_and_numbers_are_not_offered() {
        let (rope, offset) = at_end_of("ab abc 1ab 12345 a", "12345 a");
        let items = complete(&rope, offset, std::iter::empty());
        assert_eq!(labels(&items), ["abc"]);
    }

    #[test]
    fn a_large_text_is_read_near_the_cursor_only() {
        let gap = ".".repeat(READ_AROUND * 2);
        let text = format!("nearfar {gap}middle nearby nea {gap} nearfar");
        let (rope, offset) = at_end_of(&text, "nearby nea");
        let items = complete(&rope, offset, std::iter::empty());
        assert_eq!(labels(&items), ["nearby"]);
    }

    #[test]
    fn words_of_other_scripts_complete_too() {
        let (rope, offset) = at_end_of("größe größenwahn grö", "größenwahn grö");
        let items = complete(&rope, offset, std::iter::empty());
        assert_eq!(labels(&items), ["größe", "größenwahn"]);
    }
}
