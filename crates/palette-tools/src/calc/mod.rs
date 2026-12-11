//! The calculator: arithmetic with precedence, parentheses, percentages,
//! powers, functions and constants, numbers in hex, binary and octal, bitwise
//! operators, whole numbers of 128 bits, and conversions between units.
//!
//! The expression is read and evaluated by a small hand-written parser; no
//! text is ever run as code.

mod eval;
mod funcs;
mod lex;
mod num;
mod quantity;
mod units;

use eval::{Outcome, evaluate};
use lex::{Token, lex};
use num::{Radix, text};
use quantity::Quantity;

use crate::args::split_word;
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Calculator;

/// Whether `text` is a date such as `2024-11-24`, which is no sum.
fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 10
        && bytes[..10].iter().enumerate().all(|(at, byte)| {
            if at == 4 || at == 7 {
                *byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
}

/// Whether the tokens are a calculation rather than a word or a number that
/// somebody typed for another reason: an operator between values, a call of a
/// function, a conversion, or parentheses.
fn looks_like_math(tokens: &[Token]) -> bool {
    // A number, a constant or a function to work on: units and names alone
    // are not calculations.
    let operands = tokens
        .iter()
        .filter(|token| match token {
            Token::Number(..) => true,
            Token::Word(word) => funcs::constant(word).is_some() || funcs::is_function(word),
            _ => false,
        })
        .count();
    let operator = tokens.iter().enumerate().any(|(at, token)| match token {
        // A sign in front is no operator.
        Token::Plus | Token::Minus => at > 0,
        Token::Star
        | Token::Slash
        | Token::Percent
        | Token::Caret
        | Token::Amp
        | Token::Pipe
        | Token::Shl
        | Token::Shr
        | Token::Open
        | Token::Bang => true,
        Token::Word(word) => ["in", "to", "as", "mod", "xor", "of"]
            .iter()
            .any(|keyword| word.eq_ignore_ascii_case(keyword)),
        Token::Number(..) | Token::Tilde | Token::Close | Token::Comma => false,
    });
    operator && operands > 0
}

/// The calculator's own words, which ask for it by name.
fn keyword(text: &str) -> Option<&str> {
    let (word, rest) = split_word(text);
    ["calc", "calculate", "convert", "math"]
        .iter()
        .any(|keyword| word.eq_ignore_ascii_case(keyword))
        .then_some(rest)
}

/// The text of a value: its number, grouped, then its unit.
fn value_text(value: Quantity, grouping: bool) -> String {
    let number = text(value.num, grouping);
    match value.unit {
        Some(unit) if unit.symbol == "°" => format!("{number}°"),
        Some(unit) => format!("{number} {}", unit.symbol),
        None => number,
    }
}

/// The answers for a calculation that worked out.
fn answers(outcome: &Outcome, input: &str, forced: bool) -> Vec<Answer> {
    let Outcome { value, radix, seen } = outcome;
    let glyph = if value.unit.is_some() {
        Glyph::Ruler
    } else {
        Glyph::Calculator
    };
    let whole = value.num.whole().filter(|_| value.unit.is_none());
    let mut answers = Vec::new();
    match (radix, whole) {
        (Some(radix), Some(n)) => {
            let shown = radix.text(n, true);
            let copied = radix.text(n, false);
            answers.push(Answer::new(glyph, input, copied).titled(shown));
        }
        (Some(_), None) => {
            return vec![Answer::new(
                Glyph::Calculator,
                "Only whole numbers can be written in another base",
                input,
            )];
        }
        (None, _) => {
            let shown = value_text(*value, true);
            answers.push(Answer::new(glyph, input, value_text(*value, false)).titled(shown));
        }
    }
    let lone_number = forced && input.trim().parse::<i128>().is_ok();
    let in_bases = radix.is_some() || seen.based || seen.bitwise || lone_number;
    if let (true, Some(n)) = (in_bases, whole) {
        for other in [Radix::Decimal, Radix::Hex, Radix::Binary, Radix::Octal] {
            if Some(other) != *radix && !(other == Radix::Decimal && radix.is_none()) {
                answers.push(
                    Answer::new(Glyph::Calculator, other.name(), other.text(n, false))
                        .titled(other.text(n, true)),
                );
            }
        }
    }
    if forced && radix.is_none() {
        answers.extend(conversions(*value, input));
    }
    answers
}

/// The same value in the units worth knowing, when only a value with a unit
/// was asked about.
fn conversions(value: Quantity, input: &str) -> Vec<Answer> {
    let Some(unit) = value.unit else {
        return Vec::new();
    };
    // Only for a value alone: a sum or a conversion has been answered.
    let alone = input.split_whitespace().count() <= 2 && !input.contains(['+', '-', '*', '/']);
    if !alone {
        return Vec::new();
    }
    units::popular(unit)
        .into_iter()
        .filter_map(|other| value.to_unit(other).ok())
        .map(|converted| {
            Answer::new(Glyph::Ruler, "Conversion", value_text(converted, false))
                .titled(value_text(converted, true))
        })
        .collect()
}

impl PaletteTool for Calculator {
    fn name(&self) -> &'static str {
        "Calculator"
    }

    fn remembers_request(&self) -> bool {
        true
    }

    fn about(&self) -> &'static str {
        "Math, bases, bitwise operators and unit conversions"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Calculator
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[
            Usage::new("", "<expression>", "2 + 3 * 4"),
            Usage::new("", "<number> in hex|bin|oct", "255 in hex"),
            Usage::new("", "<value> <unit> in <unit>", "5 GiB in MB"),
            Usage::new("", "<percent>% of <number>", "15% of 80"),
        ];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let typed = request.text.trim();
        let (input, forced) = match keyword(typed) {
            Some(rest) => (rest, true),
            None => (typed, request.forced),
        };
        if input.is_empty() || is_date(input) {
            return Vec::new();
        }
        let tokens = match lex(input) {
            Ok(tokens) => tokens,
            Err(failure) if forced => {
                return vec![Answer::new(Glyph::Calculator, "Cannot calculate", failure)];
            }
            Err(_) => return Vec::new(),
        };
        if !forced && !looks_like_math(&tokens) {
            return Vec::new();
        }
        match evaluate(&tokens) {
            Ok(outcome) => answers(&outcome, input, forced),
            Err(failure) if forced => {
                vec![Answer::new(Glyph::Calculator, "Cannot calculate", failure)]
            }
            Err(_) => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::{ask, ask_with};

    fn first(text: &str) -> String {
        ask(text)
            .first()
            .map(|a| a.text.clone())
            .unwrap_or_default()
    }

    #[test]
    fn a_sum_typed_into_the_box_is_answered() {
        let answers = ask("2 + 3 * 4");
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].title, "14");
        assert_eq!(answers[0].detail, "2 + 3 * 4");
        assert_eq!(answers[0].text, "14");
    }

    #[test]
    fn big_numbers_are_grouped_to_read_and_plain_to_copy() {
        let answer = &ask("2 ^ 40")[0];
        assert_eq!(answer.title, "1,099,511,627,776");
        assert_eq!(answer.text, "1099511627776");
        assert_eq!(first("1000 * 1000"), "1000000");
    }

    #[test]
    fn units_come_with_their_symbol() {
        let answer = &ask("5 GiB in MB")[0];
        assert_eq!(answer.title, "5,368.70912 MB");
        assert_eq!(answer.text, "5368.70912 MB");
        assert_eq!(first("72 f in c"), "22.2222222222 °C");
        assert_eq!(first("180 deg in rad"), "3.14159265359 rad");
    }

    #[test]
    fn a_base_asked_for_is_the_answer() {
        let answers = ask("255 in hex");
        assert_eq!(answers[0].text, "0xff");
        assert_eq!(answers[0].title, "0xff");
        let texts: Vec<_> = answers.iter().map(|a| a.text.as_str()).collect();
        assert_eq!(texts, ["0xff", "255", "0b11111111", "0o377"]);
        assert_eq!(ask("255 in binary")[0].title, "0b1111_1111");
        assert_eq!(ask("255 in binary")[0].text, "0b11111111");
        assert!(ask("2.5 in hex")[0].detail.contains("whole numbers"));
    }

    #[test]
    fn a_result_of_bitwise_work_or_hex_input_is_shown_in_every_base() {
        let answers = ask("0xff & 0x0f");
        let texts: Vec<_> = answers.iter().map(|a| a.text.as_str()).collect();
        assert_eq!(texts, ["15", "0xf", "0b1111", "0o17"]);
        assert_eq!(ask("0xff + 1").len(), 4);
        assert_eq!(ask("1 << 4").len(), 4);
        assert_eq!(ask("2 + 2").len(), 1);
    }

    #[test]
    fn what_is_not_a_calculation_is_left_to_the_files() {
        for text in [
            "42",
            "-5",
            "pi",
            "e",
            "main.rs",
            "src/lib.rs",
            "foo-bar",
            "v1.2",
            "a + b",
            "5 apples",
            "km",
            "go to line",
            "x/y",
        ] {
            assert!(ask(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn a_failed_calculation_is_silent_unless_math_was_asked_for() {
        assert!(ask("1 / 0").is_empty());
        assert!(ask("2 +").is_empty());
        let asked = ask_with("1 / 0", None, true);
        assert_eq!(asked[0].detail, "Cannot calculate");
        assert_eq!(asked[0].text, "Division by zero");
        assert_eq!(ask("calc foo")[0].text, "Unknown name 'foo'");
    }

    #[test]
    fn a_lone_number_or_value_is_expanded_when_math_was_asked_for() {
        let numbers: Vec<_> = ask_with("255", None, true)
            .into_iter()
            .filter(|a| a.tool == "Calculator")
            .map(|a| a.text)
            .collect();
        assert_eq!(numbers, ["255", "0xff", "0b11111111", "0o377"]);
        let lengths: Vec<_> = ask_with("5 km", None, true)
            .into_iter()
            .map(|a| a.title)
            .collect();
        assert_eq!(lengths[0], "5 km");
        assert_eq!(lengths[1], "5,000,000 mm");
        assert!(ask_with("pi", None, true)[0].title.starts_with("3.14159"));
    }

    #[test]
    fn the_keyword_asks_for_the_calculator() {
        assert_eq!(first("calc 2^8"), "256");
        assert_eq!(first("calculate 7 * 6"), "42");
        assert_eq!(first("convert 1 km to m"), "1000 m");
        assert_eq!(first("calc 100"), "100");
    }

    #[test]
    fn dates_are_not_sums() {
        let calculated = |forced| {
            ask_with("2024-11-24", None, forced)
                .iter()
                .any(|a| a.tool == "Calculator")
        };
        assert!(!calculated(false));
        assert!(!calculated(true));
    }
}
