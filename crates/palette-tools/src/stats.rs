//! How much text there is: characters, words, lines and bytes.

use crate::args::{Input, after_keyword};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Stats;

/// The counts of a text.
#[derive(Debug, PartialEq, Eq)]
struct Counts {
    characters: usize,
    words: usize,
    lines: usize,
    bytes: usize,
}

fn count(text: &str) -> Counts {
    Counts {
        characters: text.chars().count(),
        words: text.split_whitespace().count(),
        lines: text.lines().count(),
        bytes: text.len(),
    }
}

/// `1234567` as `1,234,567`.
pub(crate) fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn plural(number: usize, word: &str) -> String {
    let s = if number == 1 { "" } else { "s" };
    format!("{} {word}{s}", grouped(number))
}

impl PaletteTool for Stats {
    fn name(&self) -> &'static str {
        "Text statistics"
    }

    fn about(&self) -> &'static str {
        "Count the characters, words and lines of the selection"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Counter
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[Usage::new("count", "<text>", "count the quick brown fox")];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let Some(rest) = after_keyword(request.text, &["count", "wc", "stats", "length", "len"])
        else {
            return Vec::new();
        };
        let Some(input) = Input::of(request, rest) else {
            return Vec::new();
        };
        let counts = count(input.text());
        let summary = [
            plural(counts.characters, "character"),
            plural(counts.words, "word"),
            plural(counts.lines, "line"),
            plural(counts.bytes, "byte"),
        ];
        let text = summary.join(", ");
        vec![
            Answer::new(Glyph::Counter, input.describe("Text statistics"), text)
                .titled(summary[..3].join(" · ")),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{ask, ask_with};

    #[test]
    fn a_text_is_counted_four_ways() {
        assert_eq!(
            count("héllo wörld\nsecond line"),
            Counts {
                characters: 23,
                words: 4,
                lines: 2,
                bytes: 25
            }
        );
        assert_eq!(
            count(""),
            Counts {
                characters: 0,
                words: 0,
                lines: 0,
                bytes: 0
            }
        );
    }

    #[test]
    fn numbers_are_grouped_by_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }

    #[test]
    fn the_answer_reads_as_a_sentence() {
        let answer = &ask("count the quick fox")[0];
        assert_eq!(answer.title, "13 characters · 3 words · 1 line");
        assert_eq!(answer.text, "13 characters, 3 words, 1 line, 13 bytes");
    }

    #[test]
    fn the_selection_is_counted_when_nothing_is_typed() {
        let answer = &ask_with("wc", Some("a\nb\nc"), false)[0];
        assert_eq!(answer.detail, "Text statistics · selection");
        assert!(answer.title.ends_with("3 lines"));
        assert!(ask("wc").is_empty());
    }
}
