//! Random numbers, dice and coins.

use crate::args::{after_keyword, split_word};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

/// The most dice rolled at once, and the most sides one has.
const MOST_DICE: u32 = 100;
const MOST_SIDES: u32 = 1000;

/// What a lone `random` draws between.
const DEFAULT_HIGH: i64 = 100;

pub(crate) struct Random;

/// What to draw.
#[derive(Debug, PartialEq)]
enum Draw {
    /// A whole number from `low` to `high`.
    Whole(i64, i64),
    /// A number with decimals from `low` to `high`.
    Decimal(f64, f64),
    /// Dice: how many, with how many sides.
    Dice(u32, u32),
    Coin,
}

/// `2d6` or `d20` as dice, when `text` is that and nothing else.
fn dice(text: &str) -> Option<Draw> {
    let (many, sides) = text
        .to_ascii_lowercase()
        .split_once('d')
        .map(|(many, sides)| (many.to_owned(), sides.to_owned()))?;
    let many = if many.is_empty() {
        1
    } else {
        many.parse().ok()?
    };
    let sides = sides.parse().ok()?;
    ((1..=MOST_DICE).contains(&many) && (2..=MOST_SIDES).contains(&sides))
        .then_some(Draw::Dice(many, sides))
}

/// The two ends of a range as `1-100`, `1..100`, `1 100`, `1 to 100`, `1, 100`
/// or the single end `100`, which starts at 1.
fn range(text: &str) -> Option<Draw> {
    let spaced = text
        .replace("..", " ")
        .replace(',', " ")
        .replace(" to ", " ");
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let (low, high) = match words.as_slice() {
        [] => return Some(Draw::Whole(1, DEFAULT_HIGH)),
        [one] => match one.char_indices().skip(1).find(|&(_, c)| c == '-') {
            Some((at, _)) => (&one[..at], &one[at + 1..]),
            None => ("1", *one),
        },
        [low, high] => (*low, *high),
        _ => return None,
    };
    if let (Ok(low), Ok(high)) = (low.parse::<i64>(), high.parse::<i64>()) {
        return Some(Draw::Whole(low, high));
    }
    let (low, high) = (low.parse::<f64>().ok()?, high.parse::<f64>().ok()?);
    (low.is_finite() && high.is_finite()).then_some(Draw::Decimal(low, high))
}

/// What the request asks to draw.
fn parse(text: &str) -> Option<Draw> {
    if let Some(draw) = dice(text.trim()) {
        return Some(draw);
    }
    let (word, rest) = split_word(text);
    match word.to_ascii_lowercase().as_str() {
        "coin" | "flip" | "toss" if rest.is_empty() => Some(Draw::Coin),
        "random" | "rand" => range(rest),
        "roll" | "dice" => dice(rest).or_else(|| rest.is_empty().then_some(Draw::Dice(1, 6))),
        _ => None,
    }
}

impl PaletteTool for Random {
    fn name(&self) -> &'static str {
        "Random"
    }

    fn remembers_request(&self) -> bool {
        true
    }

    fn about(&self) -> &'static str {
        "Random numbers, dice and coin flips"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Dice
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[
            Usage::new("random", "[min]-[max]", "random 1-100"),
            Usage::new("roll", "[count]d[sides]", "roll 2d6"),
            Usage::new("flip", "", "flip"),
        ];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, rng: &mut dyn Rng) -> Vec<Answer> {
        let Some(draw) = parse(request.text) else {
            return Vec::new();
        };
        let answer = match draw {
            Draw::Whole(low, high) => {
                let (low, high) = (low.min(high), low.max(high));
                let mut answers = vec![answer(
                    format!("Random number from {low} to {high}"),
                    rng.between(low, high).to_string(),
                )];
                // A lone `random` offers a fraction as well.
                if after_keyword(request.text, &["random", "rand"]) == Some("") {
                    answers.push(answer(
                        "Random number from 0 to 1".into(),
                        fraction(rng.unit()),
                    ));
                }
                return answers;
            }
            Draw::Decimal(low, high) => {
                let (low, high) = (low.min(high), low.max(high));
                let value = low + rng.unit() * (high - low);
                answer(
                    format!("Random number from {low} to {high}"),
                    fraction(value),
                )
            }
            Draw::Dice(many, sides) => roll(rng, many, sides),
            Draw::Coin => {
                let side = if rng.below(2) == 0 { "Heads" } else { "Tails" };
                answer("Coin flip".into(), side.to_owned())
            }
        };
        vec![answer]
    }
}

fn answer(detail: String, text: String) -> Answer {
    Answer::new(Glyph::Dice, detail, text).fresh()
}

/// `value` with at most six decimals, and none that are zeros.
fn fraction(value: f64) -> String {
    let text = format!("{value:.6}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The sum of `many` dice of `sides` sides, with the throws as the detail.
fn roll(rng: &mut dyn Rng, many: u32, sides: u32) -> Answer {
    let throws: Vec<u64> = (0..many).map(|_| rng.below(u64::from(sides)) + 1).collect();
    let sum: u64 = throws.iter().sum();
    let detail = if many == 1 {
        format!("{many}d{sides}")
    } else {
        let list: Vec<String> = throws.iter().map(u64::to_string).collect();
        format!("{many}d{sides} · {}", list.join(" + "))
    };
    answer(detail, sum.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::ask;

    fn number(text: &str) -> i64 {
        ask(text)[0].text.parse().expect("a number")
    }

    #[test]
    fn a_range_is_drawn_from_in_every_spelling() {
        for text in [
            "random 10-20",
            "random 10..20",
            "random 10 20",
            "random 10 to 20",
            "random 10, 20",
        ] {
            assert!((10..=20).contains(&number(text)), "{text}");
        }
        assert!((1..=6).contains(&number("random 6")));
        assert!((-10..=-5).contains(&number("random -10 -5")));
        assert!((-5..=5).contains(&number("random -5 5")));
        assert!((1..=100).contains(&number("random")));
    }

    #[test]
    fn a_lone_keyword_also_offers_a_fraction() {
        let answers = ask("random");
        assert_eq!(answers.len(), 2);
        let fraction: f64 = answers[1].text.parse().expect("a number");
        assert!((0.0..1.0).contains(&fraction));
        assert_eq!(ask("random 5").len(), 1);
    }

    #[test]
    fn decimals_are_drawn_when_an_end_has_them() {
        let value: f64 = ask("random 0.5 1.5")[0].text.parse().expect("a number");
        assert!((0.5..1.5).contains(&value));
    }

    #[test]
    fn dice_sum_their_throws() {
        let answer = &ask("roll 3d6")[0];
        let sum: i64 = answer.text.parse().expect("a number");
        assert!((3..=18).contains(&sum));
        let throws: Vec<i64> = answer
            .detail
            .split(" · ")
            .nth(1)
            .expect("throws")
            .split(" + ")
            .map(|n| n.parse().expect("a number"))
            .collect();
        assert_eq!(throws.len(), 3);
        assert_eq!(throws.iter().sum::<i64>(), sum);
        assert!((1..=20).contains(&number("d20")));
        assert!((2..=12).contains(&number("2d6")));
        assert!((1..=6).contains(&number("roll")));
    }

    #[test]
    fn a_coin_lands_on_a_side() {
        assert!(["Heads", "Tails"].contains(&ask("flip")[0].text.as_str()));
        assert!(ask("flip it").is_empty());
    }

    #[test]
    fn what_is_not_a_draw_is_left_alone() {
        for text in ["random banana", "d1", "0d6", "101d6", "2d1001", "ad6", "dd"] {
            assert!(ask(text).is_empty(), "{text}");
        }
        assert_eq!(dice("3d8"), Some(Draw::Dice(3, 8)));
    }
}
