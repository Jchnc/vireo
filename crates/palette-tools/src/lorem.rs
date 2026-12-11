//! Lorem ipsum, as words, sentences or paragraphs.

use crate::args::after_keyword;
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

/// What it starts with, as every lorem ipsum does.
const OPENING: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit";

const WORDS: [&str; 64] = [
    "lorem",
    "ipsum",
    "dolor",
    "sit",
    "amet",
    "consectetur",
    "adipiscing",
    "elit",
    "sed",
    "do",
    "eiusmod",
    "tempor",
    "incididunt",
    "ut",
    "labore",
    "et",
    "dolore",
    "magna",
    "aliqua",
    "enim",
    "ad",
    "minim",
    "veniam",
    "quis",
    "nostrud",
    "exercitation",
    "ullamco",
    "laboris",
    "nisi",
    "aliquip",
    "ex",
    "ea",
    "commodo",
    "consequat",
    "duis",
    "aute",
    "irure",
    "in",
    "reprehenderit",
    "voluptate",
    "velit",
    "esse",
    "cillum",
    "eu",
    "fugiat",
    "nulla",
    "pariatur",
    "excepteur",
    "sint",
    "occaecat",
    "cupidatat",
    "non",
    "proident",
    "sunt",
    "culpa",
    "qui",
    "officia",
    "deserunt",
    "mollit",
    "anim",
    "id",
    "est",
    "laborum",
    "perspiciatis",
];

/// The most of each unit made.
const MOST_WORDS: usize = 2000;
const MOST_SENTENCES: usize = 100;
const MOST_PARAGRAPHS: usize = 20;

pub(crate) struct Lorem;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Words,
    Sentences,
    Paragraphs,
}

impl Unit {
    fn most(self) -> usize {
        match self {
            Self::Words => MOST_WORDS,
            Self::Sentences => MOST_SENTENCES,
            Self::Paragraphs => MOST_PARAGRAPHS,
        }
    }

    fn name(self, many: usize) -> String {
        let name = match self {
            Self::Words => "word",
            Self::Sentences => "sentence",
            Self::Paragraphs => "paragraph",
        };
        if many == 1 {
            name.to_owned()
        } else {
            format!("{name}s")
        }
    }
}

/// How much is asked for: `3 paragraphs`, `20 words`, `2 sentences`; a bare
/// count is of paragraphs, and nothing is one.
fn read(rest: &str) -> Option<(usize, Unit)> {
    let mut words = rest.split_whitespace();
    let first = words.next();
    let (many, unit) = match first {
        None => (1, None),
        Some(first) => match first.parse::<usize>() {
            Ok(many) => (many, words.next()),
            Err(_) => (1, Some(first)),
        },
    };
    if words.next().is_some() {
        return None;
    }
    let unit = match unit.map(str::to_ascii_lowercase).as_deref() {
        None | Some("p" | "para" | "paras" | "paragraph" | "paragraphs") => Unit::Paragraphs,
        Some("w" | "word" | "words") => Unit::Words,
        Some("s" | "sentence" | "sentences") => Unit::Sentences,
        Some(_) => return None,
    };
    (1..=unit.most()).contains(&many).then_some((many, unit))
}

fn sentence(rng: &mut dyn Rng, first: bool) -> String {
    if first {
        return format!("{OPENING}.");
    }
    let length = 6 + rng.below(9) as usize;
    let mut words: Vec<String> = (0..length)
        .map(|_| (*rng.pick(&WORDS)).to_owned())
        .collect();
    // A comma in the middle of a longer sentence.
    if length > 9 {
        let at = 3 + rng.below(length as u64 - 6) as usize;
        words[at].push(',');
    }
    finish(&words.join(" "))
}

/// `text` with a capital first and a full stop.
fn finish(text: &str) -> String {
    let mut chars = text.chars();
    let first: String = chars
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    format!("{first}{}.", chars.as_str())
}

fn paragraph(rng: &mut dyn Rng, first: bool) -> String {
    let sentences = 4 + rng.below(4) as usize;
    (0..sentences)
        .map(|at| sentence(rng, first && at == 0))
        .collect::<Vec<_>>()
        .join(" ")
}

fn words(rng: &mut dyn Rng, many: usize) -> String {
    let mut text: Vec<&str> = (0..many).map(|_| *rng.pick(&WORDS)).collect();
    // The first words are the classic ones, as far as they go.
    for (at, word) in OPENING
        .split_whitespace()
        .map(|word| word.trim_end_matches(','))
        .take(many)
        .enumerate()
    {
        text[at] = word;
    }
    text.join(" ")
}

/// The text of `many` of `unit`.
fn make(rng: &mut dyn Rng, many: usize, unit: Unit) -> String {
    match unit {
        Unit::Words => words(rng, many),
        Unit::Sentences => (0..many)
            .map(|at| sentence(rng, at == 0))
            .collect::<Vec<_>>()
            .join(" "),
        Unit::Paragraphs => (0..many)
            .map(|at| paragraph(rng, at == 0))
            .collect::<Vec<_>>()
            .join("\n\n"),
    }
}

impl PaletteTool for Lorem {
    fn name(&self) -> &'static str {
        "Lorem ipsum"
    }

    fn remembers_request(&self) -> bool {
        true
    }

    fn about(&self) -> &'static str {
        "Placeholder text"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Text
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[Usage::new(
            "lorem",
            "[count] [words|sentences|paragraphs]",
            "lorem 3 paragraphs",
        )];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, rng: &mut dyn Rng) -> Vec<Answer> {
        let Some(rest) = after_keyword(request.text, &["lorem", "lipsum"]) else {
            return Vec::new();
        };
        let Some((many, unit)) = read(rest) else {
            return Vec::new();
        };
        let text = make(rng, many, unit);
        let detail = format!("Lorem ipsum · {many} {}", unit.name(many));
        vec![Answer::new(Glyph::Text, detail, text).fresh()]
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::ask;

    #[test]
    fn a_lone_keyword_is_a_paragraph_that_starts_as_usual() {
        let text = &ask("lorem")[0].text;
        assert!(text.starts_with("Lorem ipsum dolor sit amet, consectetur adipiscing elit."));
        assert!(!text.contains('\n'));
        assert!(text.ends_with('.'));
    }

    #[test]
    fn words_are_counted_exactly() {
        for many in [1, 5, 8, 20, 200] {
            let text = &ask(&format!("lorem {many} words"))[0].text;
            assert_eq!(text.split_whitespace().count(), many);
        }
        assert_eq!(ask("lorem 3 words")[0].text, "Lorem ipsum dolor");
    }

    #[test]
    fn paragraphs_are_separated_by_blank_lines() {
        let text = &ask("lorem 3 paragraphs")[0].text;
        assert_eq!(text.split("\n\n").count(), 3);
        assert_eq!(ask("lorem 3")[0].text.split("\n\n").count(), 3);
    }

    #[test]
    fn sentences_start_with_a_capital_and_end_with_a_full_stop() {
        let text = &ask("lorem 4 sentences")[0].text;
        assert_eq!(text.matches(". ").count() + 1, 4);
        assert!(text.ends_with('.'));
        for sentence in text.split(". ") {
            assert!(sentence.chars().next().is_some_and(char::is_uppercase));
        }
    }

    #[test]
    fn the_answer_says_how_much_there_is() {
        assert_eq!(ask("lorem 1 word")[0].detail, "Lorem ipsum · 1 word");
        assert_eq!(ask("lorem 2 p")[0].detail, "Lorem ipsum · 2 paragraphs");
    }

    #[test]
    fn what_is_too_much_or_unknown_is_not_asked_for() {
        for text in [
            "lorem 0 words",
            "lorem 21 paragraphs",
            "lorem many",
            "lorem 2 pages",
            "lorem 1 2 3",
        ] {
            assert!(ask(text).is_empty(), "{text}");
        }
    }
}
