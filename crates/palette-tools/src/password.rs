//! Random passwords and PINs, drawn from the system's secure source.

use crate::args::{after_keyword, count};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

const LOWER: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &[u8] = b"0123456789";
/// Symbols that a shell, a URL or a quoted string does not mistake for syntax.
const SYMBOLS: &[u8] = b"!@#$%^&*()-_=+[]{};:,.?";

const DEFAULT: usize = 20;
const DEFAULT_PIN: usize = 6;
const SHORTEST: usize = 4;
const LONGEST: usize = 128;

pub(crate) struct Password;

/// The kind of characters a password is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Letters, digits and symbols.
    Symbols,
    /// Letters and digits.
    Alphanumeric,
    /// Digits only.
    Pin,
}

impl Kind {
    /// The sets of characters, each of which a password has one of.
    fn sets(self) -> &'static [&'static [u8]] {
        match self {
            Self::Symbols => &[LOWER, UPPER, DIGITS, SYMBOLS],
            Self::Alphanumeric => &[LOWER, UPPER, DIGITS],
            Self::Pin => &[DIGITS],
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Symbols => "with symbols",
            Self::Alphanumeric => "letters and digits",
            Self::Pin => "digits",
        }
    }
}

/// A password of `length` characters: drawn from all the sets of `kind`, and
/// drawn again while it lacks a character of one, as most sites ask.
fn make(rng: &mut dyn Rng, kind: Kind, length: usize) -> String {
    let sets = kind.sets();
    let alphabet: Vec<u8> = sets.concat();
    loop {
        let password: Vec<u8> = (0..length).map(|_| *rng.pick(&alphabet)).collect();
        let complete = length < sets.len()
            || sets
                .iter()
                .all(|set| password.iter().any(|byte| set.contains(byte)));
        if complete {
            return password.into_iter().map(char::from).collect();
        }
    }
}

impl PaletteTool for Password {
    fn name(&self) -> &'static str {
        "Password"
    }

    fn remembers_request(&self) -> bool {
        true
    }

    fn about(&self) -> &'static str {
        "Generate passwords and PINs"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Key
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[
            Usage::new("password", "[length] [simple]", "password 20"),
            Usage::new("pin", "[digits]", "pin 6"),
        ];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, rng: &mut dyn Rng) -> Vec<Answer> {
        let (pin, rest) = match after_keyword(request.text, &["pin"]) {
            Some(rest) => (true, rest),
            None => match after_keyword(request.text, &["password", "passwd", "pw"]) {
                Some(rest) => (false, rest),
                None => return Vec::new(),
            },
        };
        let Some((kinds, length)) = read(rest, pin) else {
            return Vec::new();
        };
        kinds
            .into_iter()
            .map(|kind| {
                let detail = format!("{} characters, {}", length, kind.name());
                Answer::new(Glyph::Key, detail, make(rng, kind, length)).fresh()
            })
            .collect()
    }
}

/// The kinds of password and the length asked for by the words after the
/// keyword, which are a length and what to leave out.
fn read(rest: &str, pin: bool) -> Option<(Vec<Kind>, usize)> {
    let mut kind = pin.then_some(Kind::Pin);
    let mut length = if pin { DEFAULT_PIN } else { DEFAULT };
    for word in rest.split_whitespace() {
        match word.to_ascii_lowercase().as_str() {
            "symbols" => kind = Some(Kind::Symbols),
            "simple" | "alnum" | "nosymbols" | "letters" => kind = Some(Kind::Alphanumeric),
            "pin" | "digits" | "numeric" => kind = Some(Kind::Pin),
            number => {
                let min = if kind == Some(Kind::Pin) { 1 } else { SHORTEST };
                length = count(number, LONGEST).filter(|length| *length >= min)?;
            }
        }
    }
    let kinds = match kind {
        Some(kind) => vec![kind],
        None => vec![Kind::Symbols, Kind::Alphanumeric],
    };
    Some((kinds, length))
}

#[cfg(test)]
mod tests {
    use crate::tests::ask;

    #[test]
    fn a_bare_keyword_offers_a_strong_and_a_plain_password() {
        let answers = ask("password");
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0].text.len(), 20);
        assert!(answers[0].detail.contains("with symbols"));
        assert!(answers[1].text.chars().all(|c| c.is_ascii_alphanumeric()));
    }

    #[test]
    fn a_password_has_a_character_of_every_kind() {
        for length in [4, 8, 24, 64] {
            let text = &ask(&format!("password {length}"))[0].text;
            assert_eq!(text.len(), length);
            assert!(text.chars().any(|c| c.is_ascii_lowercase()), "{text}");
            assert!(text.chars().any(|c| c.is_ascii_uppercase()), "{text}");
            assert!(text.chars().any(|c| c.is_ascii_digit()), "{text}");
            assert!(text.chars().any(|c| !c.is_ascii_alphanumeric()), "{text}");
        }
    }

    #[test]
    fn options_leave_out_symbols_or_draw_a_pin() {
        let answers = ask("pw 12 simple");
        assert_eq!(answers.len(), 1);
        assert!(answers[0].text.chars().all(|c| c.is_ascii_alphanumeric()));
        let pin = &ask("pin")[0].text;
        assert_eq!(pin.len(), 6);
        assert!(pin.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(ask("pin 4")[0].text.len(), 4);
    }

    #[test]
    fn lengths_out_of_range_are_not_asked_for() {
        assert!(ask("password 3").is_empty());
        assert!(ask("password 129").is_empty());
        assert!(ask("password please").is_empty());
    }
}
