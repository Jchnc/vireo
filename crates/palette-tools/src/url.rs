//! Percent-encoding, as URLs spell characters.

use std::fmt::Write as _;

use crate::args::{Input, after_keyword, split_word};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Url;

/// `text` with every byte that is not a letter, digit or one of `-._~`
/// written as `%` and two hex digits.
fn encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn hex_digit(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|digit| digit as u8)
}

/// `text` with its `%XX` sequences turned into the bytes they stand for,
/// and `+` into a space when `form` is set, as a query string has it. `None`
/// when what comes out is not text.
fn decode(text: &str, form: bool) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'%' => {
                let high = bytes.get(at + 1).copied().and_then(hex_digit)?;
                let low = bytes.get(at + 2).copied().and_then(hex_digit)?;
                decoded.push(high * 16 + low);
                at += 3;
            }
            b'+' if form => {
                decoded.push(b' ');
                at += 1;
            }
            byte => {
                decoded.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(decoded).ok()
}

/// Whether `text` has a percent sequence in it.
fn has_escape(text: &str) -> bool {
    text.as_bytes().windows(3).any(|window| {
        window[0] == b'%' && hex_digit(window[1]).is_some() && hex_digit(window[2]).is_some()
    })
}

/// What was asked of the text.
enum Direction {
    Encode,
    Decode,
    Both,
}

impl PaletteTool for Url {
    fn name(&self) -> &'static str {
        "URL encoding"
    }

    fn about(&self) -> &'static str {
        "Percent-encode and decode URLs"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Link
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[
            Usage::new("urlencode", "<text>", "urlencode a b&c"),
            Usage::new("urldecode", "<text>", "urldecode a%20b%26c"),
        ];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let (direction, rest) = if let Some(rest) = after_keyword(request.text, &["urlencode"]) {
            (Direction::Encode, rest)
        } else if let Some(rest) = after_keyword(request.text, &["urldecode"]) {
            (Direction::Decode, rest)
        } else if let Some(rest) = after_keyword(request.text, &["url", "uri"]) {
            let (word, after) = split_word(rest);
            match word.to_ascii_lowercase().as_str() {
                "encode" => (Direction::Encode, after),
                "decode" => (Direction::Decode, after),
                _ => (Direction::Both, rest),
            }
        } else if request.text.starts_with("http") && has_escape(request.text) {
            // A link full of escapes is read before it is asked about.
            (Direction::Decode, request.text)
        } else {
            return Vec::new();
        };
        let Some(input) = Input::of(request, rest) else {
            return Vec::new();
        };
        let text = input.text();
        let mut answers = Vec::new();
        if matches!(direction, Direction::Encode | Direction::Both) {
            answers.push(Answer::new(
                Glyph::Link,
                input.describe("URL encoded"),
                encode(text),
            ));
        }
        if matches!(direction, Direction::Decode)
            || (matches!(direction, Direction::Both) && has_escape(text))
        {
            match decode(text, false) {
                Some(decoded) => {
                    answers.push(Answer::new(
                        Glyph::Link,
                        input.describe("URL decoded"),
                        decoded,
                    ));
                }
                None => answers.push(Answer::new(
                    Glyph::Link,
                    "Not a valid escape",
                    text.to_owned(),
                )),
            }
            if text.contains('+') {
                answers.extend(decode(text, true).map(|decoded| {
                    Answer::new(Glyph::Link, input.describe("Decoded as a form"), decoded)
                }));
            }
        }
        answers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{ask, ask_with};

    #[test]
    fn everything_but_unreserved_characters_is_escaped() {
        assert_eq!(encode("a b&c=d/é"), "a%20b%26c%3Dd%2F%C3%A9");
        assert_eq!(encode("AZaz09-._~"), "AZaz09-._~");
        assert_eq!(encode(""), "");
    }

    #[test]
    fn escapes_decode_to_utf8_or_not_at_all() {
        assert_eq!(decode("a%20b%C3%A9", false).as_deref(), Some("a bé"));
        assert_eq!(decode("a+b", false).as_deref(), Some("a+b"));
        assert_eq!(decode("a+b", true).as_deref(), Some("a b"));
        assert_eq!(decode("%zz", false), None);
        assert_eq!(decode("%2", false), None);
        assert_eq!(decode("%FF", false), None);
    }

    #[test]
    fn the_keywords_choose_the_direction() {
        assert_eq!(ask("urlencode a b")[0].text, "a%20b");
        assert_eq!(ask("url encode a b")[0].text, "a%20b");
        assert_eq!(ask("urldecode a%20b")[0].text, "a b");
        assert_eq!(ask("url decode a%20b")[0].text, "a b");
        // Plain text is encoded, and decoded as well when it has escapes.
        assert_eq!(ask("url a b").len(), 1);
        let both = ask("url a%20b");
        assert_eq!(both.len(), 2);
        assert_eq!(both[1].text, "a b");
    }

    #[test]
    fn a_form_decoding_is_offered_for_a_plus() {
        let answers = ask("urldecode a+b%20c");
        assert_eq!(answers[0].text, "a+b c");
        assert_eq!(answers[1].text, "a b c");
    }

    #[test]
    fn a_link_with_escapes_is_decoded_unasked() {
        assert_eq!(ask("https://x.test/a%20b")[0].text, "https://x.test/a b");
        assert!(ask("https://x.test/a").is_empty());
    }

    #[test]
    fn the_selection_is_used_when_nothing_is_typed() {
        assert_eq!(ask_with("urlencode", Some("a b"), false)[0].text, "a%20b");
    }
}
