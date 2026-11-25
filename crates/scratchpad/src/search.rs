//! Searching everything the scratchpad keeps.

use crate::item::ItemRef;

/// How much of a line a snippet shows, in characters.
const SNIPPET: usize = 90;

/// What is searched of one item: its title, its tags and its text.
#[derive(Clone, Debug)]
pub struct Doc {
    /// Which item it is.
    pub item: ItemRef,
    /// Its title.
    pub title: String,
    /// Its tags.
    pub tags: Vec<String>,
    /// All the text in it: the note, the todos, the words on a drawing.
    pub body: String,
    folded_title: String,
    folded_body: String,
}

impl Doc {
    /// A document to search. Its text is folded to lowercase once, so that a search does not
    /// do it again for every key pressed.
    pub fn new(item: ItemRef, title: String, tags: Vec<String>, body: String) -> Self {
        Self {
            item,
            folded_title: title.to_lowercase(),
            folded_body: body.to_lowercase(),
            title,
            tags,
            body,
        }
    }
}

impl Doc {
    /// Changes the title, for an item that was renamed since it was read.
    pub fn set_title(&mut self, title: &str) {
        title.clone_into(&mut self.title);
        self.folded_title = title.to_lowercase();
    }
}

/// One document a query found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Its place in the documents searched.
    pub doc: usize,
    /// How well it matches, higher first.
    pub score: i32,
    /// The line of its text that matched, when the title did not say enough.
    pub snippet: Option<String>,
}

/// The documents `query` finds, best first.
///
/// Every word of the query must be in the title, a tag or the text, in any case; a word that
/// starts with `#` must be the start of a tag. A title weighs more than a tag, and a tag more
/// than the text. An empty query finds nothing.
pub fn search(docs: &[Doc], query: &str) -> Vec<Hit> {
    let query = query.to_lowercase();
    let mut terms = Vec::new();
    let mut tags = Vec::new();
    for word in query.split_whitespace() {
        match word.strip_prefix('#') {
            Some(tag) if !tag.is_empty() => tags.push(tag),
            Some(_) => {}
            None => terms.push(word),
        }
    }
    if terms.is_empty() && tags.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<Hit> = docs
        .iter()
        .enumerate()
        .filter_map(|(doc, found)| {
            score(found, &terms, &tags).map(|(score, snippet)| Hit {
                doc,
                score,
                snippet,
            })
        })
        .collect();
    hits.sort_by_key(|hit| std::cmp::Reverse(hit.score));
    hits
}

fn score(doc: &Doc, terms: &[&str], tags: &[&str]) -> Option<(i32, Option<String>)> {
    if !tags
        .iter()
        .all(|wanted| doc.tags.iter().any(|tag| tag.starts_with(wanted)))
    {
        return None;
    }
    let mut total = i32::try_from(tags.len()).unwrap_or(0) * 40;
    let mut snippet = None;
    for term in terms {
        if let Some(at) = doc.folded_title.find(term) {
            total += if at == 0 { 150 } else { 100 };
        } else if doc.tags.iter().any(|tag| tag.contains(term)) {
            total += 60;
        } else {
            let at = doc.folded_body.find(term)?;
            let count = doc.folded_body.matches(term).take(5).count();
            total += 10 + i32::try_from(count).unwrap_or(5);
            snippet.get_or_insert_with(|| snippet_at(doc, at));
        }
    }
    Some((total, snippet))
}

/// The line of the text that has the match at byte `at` of the folded text, cut to a window
/// around the match.
fn snippet_at(doc: &Doc, at: usize) -> String {
    let line_index = doc.folded_body[..at].matches('\n').count();
    let line_start = doc.folded_body[..at]
        .rfind('\n')
        .map_or(0, |newline| newline + 1);
    let column = doc.folded_body[line_start..at].chars().count();
    let line = doc
        .body
        .lines()
        .nth(line_index)
        .unwrap_or_default()
        .trim_end();
    let from = column.saturating_sub(SNIPPET / 3);
    let text: String = line.chars().skip(from).take(SNIPPET).collect();
    let text = text.trim();
    let more_before = if from > 0 { "\u{2026}" } else { "" };
    let more_after = if line.chars().count() > from + SNIPPET {
        "\u{2026}"
    } else {
        ""
    };
    format!("{more_before}{text}{more_after}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::{Kind, Scope};

    fn doc(file: &str, title: &str, tags: &[&str], body: &str) -> Doc {
        Doc::new(
            ItemRef {
                scope: Scope::Global,
                kind: Kind::Note,
                file: file.to_owned(),
            },
            title.to_owned(),
            tags.iter().map(|tag| (*tag).to_owned()).collect(),
            body.to_owned(),
        )
    }

    fn files(docs: &[Doc], hits: &[Hit]) -> Vec<String> {
        hits.iter()
            .map(|hit| docs[hit.doc].item.file.clone())
            .collect()
    }

    #[test]
    fn a_title_outranks_a_tag_and_a_tag_outranks_the_text() {
        let docs = [
            doc("text.md", "Groceries", &[], "remember the parser"),
            doc("tag.md", "Groceries", &["parser"], ""),
            doc("title.md", "Parser notes", &[], ""),
        ];
        let hits = search(&docs, "parser");
        assert_eq!(files(&docs, &hits), ["title.md", "tag.md", "text.md"]);
    }

    #[test]
    fn every_word_has_to_be_found_in_any_case() {
        let docs = [
            doc("a.md", "Fix PARSER", &[], "the lexer too"),
            doc("b.md", "Fix parser", &[], ""),
        ];
        assert_eq!(files(&docs, &search(&docs, "fix lexer")), ["a.md"]);
        assert_eq!(search(&docs, "fix").len(), 2);
        assert_eq!(search(&docs, "missing"), []);
    }

    #[test]
    fn a_hash_word_filters_by_tag() {
        let docs = [
            doc("a.md", "One", &["rust", "idea"], ""),
            doc("b.md", "One", &["python"], ""),
        ];
        assert_eq!(files(&docs, &search(&docs, "#ru")), ["a.md"]);
        assert_eq!(files(&docs, &search(&docs, "one #python")), ["b.md"]);
    }

    #[test]
    fn an_empty_query_finds_nothing() {
        let docs = [doc("a.md", "One", &[], "")];
        assert_eq!(search(&docs, "   "), []);
        assert_eq!(search(&docs, "#"), []);
    }

    #[test]
    fn the_text_that_matched_is_shown_around_the_match() {
        let body = format!(
            "first line\n{}needle{}\nlast",
            "a".repeat(100),
            "b".repeat(100)
        );
        let docs = [doc("a.md", "Title", &[], &body)];
        let hits = search(&docs, "needle");
        let snippet = hits[0].snippet.as_deref().expect("has one");
        assert!(snippet.contains("needle"));
        assert!(snippet.starts_with('\u{2026}') && snippet.ends_with('\u{2026}'));
        assert!(snippet.chars().count() <= SNIPPET + 2);
    }

    #[test]
    fn a_match_in_the_title_has_no_snippet() {
        let docs = [doc("a.md", "Needle", &[], "needle again")];
        assert_eq!(search(&docs, "needle")[0].snippet, None);
    }

    #[test]
    fn non_ascii_text_is_found_and_cut_on_characters() {
        let docs = [doc("a.md", "Café", &[], "über naïve café")];
        assert_eq!(search(&docs, "NAÏVE").len(), 1);
        assert!(
            search(&docs, "naïve")[0]
                .snippet
                .as_deref()
                .expect("has one")
                .contains("naïve")
        );
    }
}
