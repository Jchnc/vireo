//! The tools a word that is being typed starts, so that nobody has to
//! remember what they are called.

use crate::{Glyph, Request, Rng, Usage, one_line, tools};

/// The most tools suggested at once.
const MOST: usize = 3;

/// The fewest letters of a keyword that suggest it, unless the keyword is
/// typed whole: two letters start too many words that are not for a tool.
const LEAST_LETTERS: usize = 3;

/// The most characters of a preview.
const PREVIEW_LIMIT: usize = 36;

/// A tool that the word typed so far starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// The name of the tool.
    pub tool: &'static str,
    /// The picture of the tool.
    pub glyph: Glyph,
    /// The way to ask it that the word starts.
    pub usage: Usage,
    /// Whether the word is the whole keyword.
    pub exact: bool,
    /// What the example of the usage makes, in a line: how the tool answers.
    pub preview: String,
    /// Whether the preview was drawn at random.
    pub fresh: bool,
}

/// The tools whose keywords `text` is the start of, those it spells out
/// whole first, and among those the tools `standing` puts higher: it is
/// given the name of a tool and says how well it ranks, such as how often and
/// how lately it was used, or 0. Only a single word is a start: once there
/// is more, the tool has been chosen.
pub fn suggest(
    text: &str,
    now_ms: i64,
    rng: &mut dyn Rng,
    standing: &dyn Fn(&str) -> f64,
) -> Vec<Suggestion> {
    let word = text.trim().to_ascii_lowercase();
    if word.is_empty() || word.contains(char::is_whitespace) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for tool in tools() {
        for usage in tool.usage() {
            let exact = usage.keyword == word;
            let started = word.len() >= LEAST_LETTERS && usage.keyword.starts_with(&word);
            if usage.keyword.is_empty() || !(exact || started) {
                continue;
            }
            let request = Request {
                text: usage.example,
                selection: None,
                forced: true,
                now_ms,
            };
            let answer = tool.answer(&request, rng).into_iter().next();
            found.push(Suggestion {
                tool: tool.name(),
                glyph: tool.glyph(),
                usage: *usage,
                exact,
                fresh: answer.as_ref().is_some_and(|answer| answer.fresh),
                preview: answer
                    .map(|answer| shortened(&answer.title))
                    .unwrap_or_default(),
            });
        }
    }
    // Stable: the tools keep the order they are listed in among equals.
    found.sort_by(|a, b| {
        b.exact
            .cmp(&a.exact)
            .then_with(|| standing(b.tool).total_cmp(&standing(a.tool)))
    });
    found.truncate(MOST);
    found
}

/// `text` cut to the limit of a preview, with an ellipsis where it was.
fn shortened(text: &str) -> String {
    let line = one_line(text);
    if line.chars().count() <= PREVIEW_LIMIT {
        return line;
    }
    let mut cut: String = line.chars().take(PREVIEW_LIMIT).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Seeded;

    fn words(text: &str) -> Vec<&'static str> {
        suggest(text, 1_732_450_000_000, &mut Seeded::new(3), &|_| 0.0)
            .into_iter()
            .map(|suggestion| suggestion.usage.keyword)
            .collect()
    }

    #[test]
    fn the_start_of_a_keyword_suggests_its_tool() {
        assert_eq!(words("pass"), ["password"]);
        assert_eq!(words("UUI"), ["uuid"]);
        assert_eq!(words("col"), ["color"]);
    }

    #[test]
    fn a_keyword_typed_whole_is_suggested_first() {
        assert_eq!(words("pin")[0], "pin");
        assert_eq!(words("hash"), ["hash"]);
        assert_eq!(words("now"), ["now"]);
    }

    #[test]
    fn two_letters_start_nothing_that_is_not_a_whole_keyword() {
        assert!(words("pa").is_empty());
        assert!(words("ur").is_empty());
        assert_eq!(words("pw"), Vec::<&str>::new());
    }

    #[test]
    fn once_there_is_more_than_a_word_the_tool_is_chosen() {
        assert!(words("password 20").is_empty());
        assert!(words("").is_empty());
        assert!(words("zzz").is_empty());
    }

    #[test]
    fn a_suggestion_previews_what_its_example_makes() {
        let found = suggest("passw", 0, &mut Seeded::new(3), &|_| 0.0);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].tool, "Password");
        assert_eq!(found[0].usage.example, "password 20");
        assert_eq!(found[0].preview.chars().count(), 20);
        assert!(found[0].fresh);
        assert!(!found[0].exact);
    }

    #[test]
    fn a_long_preview_is_cut_short() {
        let found = suggest("lorem", 0, &mut Seeded::new(3), &|_| 0.0);
        assert!(found[0].preview.chars().count() <= PREVIEW_LIMIT + 1);
        assert!(found[0].preview.ends_with('…'));
    }

    fn names_of(text: &str, standing: &dyn Fn(&str) -> f64) -> Vec<&'static str> {
        suggest(text, 0, &mut Seeded::new(3), standing)
            .into_iter()
            .map(|suggestion| suggestion.tool)
            .collect()
    }

    /// A start of a word that more than one tool answers to, and those tools.
    fn crowded() -> (String, Vec<&'static str>) {
        tools()
            .iter()
            .flat_map(|tool| tool.usage())
            .filter(|usage| usage.keyword.len() >= LEAST_LETTERS)
            .map(|usage| usage.keyword[..LEAST_LETTERS].to_owned())
            .find_map(|start| {
                let mut found = names_of(&start, &|_| 0.0);
                found.dedup();
                (found.len() > 1).then_some((start, found))
            })
            .expect("some start is shared by two tools")
    }

    #[test]
    fn the_tool_used_most_leads_among_those_a_word_starts() {
        let (start, plain) = crowded();
        let last = *plain.last().expect("some");
        let favored = names_of(&start, &|name| if name == last { 5.0 } else { 0.0 });
        assert_eq!(favored[0], last);
        // The others keep the order the tools are listed in.
        let others: Vec<_> = favored
            .iter()
            .copied()
            .filter(|name| *name != last)
            .collect();
        let expected: Vec<_> = plain.iter().copied().filter(|name| *name != last).collect();
        assert_eq!(others, expected);
    }

    #[test]
    fn a_keyword_typed_whole_still_comes_before_one_that_is_used_more() {
        // `pin` is typed whole for the tool that has it, whatever is started.
        let plain = suggest("pin", 0, &mut Seeded::new(3), &|_| 0.0);
        assert!(plain[0].exact);
        let tool = plain[0].tool;
        let favored = suggest("pin", 0, &mut Seeded::new(3), &|name| {
            if name == tool { 0.0 } else { 9.0 }
        });
        assert!(favored[0].exact);
        assert_eq!(favored[0].tool, tool);
    }

    #[test]
    fn at_most_a_few_are_suggested() {
        assert!(suggest("url", 0, &mut Seeded::new(3), &|_| 0.0).len() <= MOST);
        assert!(words("sha").len() <= MOST);
        // Even a tool used most is cut with the rest when too many start.
        assert!(names_of("sha", &|_| 1.0).len() <= MOST);
    }
}
