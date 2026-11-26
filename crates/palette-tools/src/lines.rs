//! Lines of text put in order: sorted, without repeats, reversed. They are
//! the lines of the selection, or the words typed after the keyword.

use crate::args::{Input, split_word};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Lines;

/// What is done to the lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Sort,
    Unique,
    Reverse,
}

impl Action {
    fn named(word: &str) -> Option<Self> {
        Some(match word.to_ascii_lowercase().as_str() {
            "sort" => Self::Sort,
            "uniq" | "unique" | "dedupe" => Self::Unique,
            "reverse" => Self::Reverse,
            _ => return None,
        })
    }
}

/// How lines are compared when sorted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Order {
    descending: bool,
    /// By the number a line starts with, as `10` comes after `9`.
    numeric: bool,
    /// Without telling capitals from small letters.
    folded: bool,
}

/// The number a line starts with, for the lines that have one.
fn leading_number(line: &str) -> Option<f64> {
    let line = line.trim_start();
    let end = line
        .char_indices()
        .find(|&(at, c)| !(c.is_ascii_digit() || c == '.' || (at == 0 && c == '-')))
        .map_or(line.len(), |(at, _)| at);
    line[..end].parse().ok()
}

fn sorted(mut lines: Vec<&str>, order: Order) -> Vec<&str> {
    if order.numeric {
        // Lines without a number come first, in the order they had.
        lines.sort_by(|a, b| {
            let (a, b) = (leading_number(a), leading_number(b));
            a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
        });
    } else if order.folded {
        lines.sort_by_key(|line| line.to_lowercase());
    } else {
        lines.sort_unstable();
    }
    if order.descending {
        lines.reverse();
    }
    lines
}

/// `lines` without a line that came before, in the order they came.
fn unique(lines: Vec<&str>) -> Vec<&str> {
    let mut seen = std::collections::HashSet::new();
    lines
        .into_iter()
        .filter(|line| seen.insert(*line))
        .collect()
}

/// The flags among the words typed after `sort`, and the words left.
fn flags<'a>(words: &[&'a str]) -> (Order, Vec<&'a str>) {
    let mut order = Order::default();
    let mut rest = Vec::new();
    for word in words {
        match word.to_ascii_lowercase().as_str() {
            "desc" | "descending" | "-r" => order.descending = true,
            "num" | "numeric" | "-n" => order.numeric = true,
            "nocase" | "-i" => order.folded = true,
            _ => rest.push(*word),
        }
    }
    (order, rest)
}

impl PaletteTool for Lines {
    fn name(&self) -> &'static str {
        "Lines"
    }

    fn about(&self) -> &'static str {
        "Sort, deduplicate or reverse the lines of the selection"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Text
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[
            Usage::new(
                "sort",
                "[desc] [num] [nocase] [words]",
                "sort pear apple fig",
            ),
            Usage::new("uniq", "[words]", "uniq a b a c b"),
            Usage::new("reverse", "[words]", "reverse one two three"),
        ];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let (word, rest) = split_word(request.text);
        let Some(action) = Action::named(word) else {
            return Vec::new();
        };
        let (order, rest) = match action {
            Action::Sort => {
                let words: Vec<&str> = rest.split_whitespace().collect();
                let (order, left) = flags(&words);
                (order, left.join(" "))
            }
            Action::Unique | Action::Reverse => (Order::default(), rest.to_owned()),
        };
        let Some(input) = Input::of(request, &rest) else {
            return Vec::new();
        };
        // Typed words are the lines; a selection has its own.
        let (lines, joiner): (Vec<&str>, &str) = match input {
            Input::Typed(text) => (text.split_whitespace().collect(), " "),
            Input::Selection(text) => (text.lines().collect(), "\n"),
        };
        let (label, lines) = match action {
            Action::Sort => (
                match (order.numeric, order.descending) {
                    (true, true) => "Sorted by number, descending",
                    (true, false) => "Sorted by number",
                    (false, true) => "Sorted, descending",
                    (false, false) => "Sorted",
                },
                sorted(lines, order),
            ),
            Action::Unique => ("Without repeats", unique(lines)),
            Action::Reverse => ("Reversed", lines.into_iter().rev().collect()),
        };
        let count = lines.len();
        let s = if count == 1 { "" } else { "s" };
        vec![Answer::new(
            Glyph::Text,
            input.describe(&format!("{label} · {count} line{s}")),
            lines.join(joiner),
        )]
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::{ask, ask_with};

    fn text(request: &str) -> String {
        ask(request).remove(0).text
    }

    #[test]
    fn words_are_put_in_order() {
        assert_eq!(text("sort pear apple fig"), "apple fig pear");
        assert_eq!(text("sort desc pear apple fig"), "pear fig apple");
        assert_eq!(text("sort nocase b A c"), "A b c");
        assert_eq!(text("sort B a"), "B a");
    }

    #[test]
    fn numbers_are_sorted_by_value() {
        assert_eq!(text("sort num 10 9 100 1"), "1 9 10 100");
        assert_eq!(text("sort num desc 10 9 100 1"), "100 10 9 1");
    }

    #[test]
    fn repeats_and_order_are_dealt_with() {
        assert_eq!(text("uniq a b a c b"), "a b c");
        assert_eq!(text("reverse one two three"), "three two one");
    }

    #[test]
    fn the_lines_of_the_selection_are_the_lines() {
        let answers = ask_with("sort", Some("b line\na line\nc line"), false);
        assert_eq!(answers[0].text, "a line\nb line\nc line");
        assert_eq!(answers[0].detail, "Sorted · 3 lines · selection");
        let answers = ask_with("uniq", Some("x\nx\ny"), false);
        assert_eq!(answers[0].text, "x\ny");
    }

    #[test]
    fn nothing_to_put_in_order_asks_nothing() {
        assert!(ask("sort").is_empty());
        assert!(ask("sorted things").is_empty());
        assert!(ask("reverse").is_empty());
    }

    #[test]
    fn a_line_says_how_many_there_are() {
        assert_eq!(ask("uniq a")[0].detail, "Without repeats · 1 line");
    }
}
