//! Base64, in the standard alphabet and the URL-safe one.

use crate::args::{Input, after_keyword, split_word};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL_SAFE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub(crate) struct Base64;

/// `bytes` in base64; the URL-safe alphabet comes without padding.
pub(crate) fn encode(bytes: &[u8], url_safe: bool) -> String {
    let alphabet = if url_safe { URL_SAFE } else { STANDARD };
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = chunk.iter().enumerate().fold(0u32, |all, (at, byte)| {
            all | (u32::from(*byte) << (16 - 8 * at))
        });
        // A chunk of n bytes makes n + 1 characters, then padding to four.
        for at in 0..=chunk.len() {
            text.push(char::from(
                alphabet[((group >> (18 - 6 * at)) & 63) as usize],
            ));
        }
        if !url_safe {
            text.extend(std::iter::repeat_n('=', 3 - chunk.len()));
        }
    }
    text
}

/// The bytes `text` stands for, in either alphabet, with or without
/// padding and with blanks anywhere.
pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    let mut values = Vec::with_capacity(text.len());
    let mut padding = 0;
    for byte in text.bytes().filter(|byte| !byte.is_ascii_whitespace()) {
        if byte == b'=' {
            padding += 1;
            continue;
        }
        // Nothing but padding may follow padding.
        if padding > 0 {
            return None;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        values.push(value);
    }
    // One character left over holds less than a byte.
    if values.len() % 4 == 1 || padding > 2 {
        return None;
    }
    let mut bytes = Vec::with_capacity(values.len() * 3 / 4);
    for chunk in values.chunks(4) {
        let group = chunk.iter().enumerate().fold(0u32, |all, (at, value)| {
            all | (u32::from(*value) << (18 - 6 * at))
        });
        for at in 0..chunk.len() - 1 {
            bytes.push((group >> (16 - 8 * at)) as u8);
        }
    }
    Some(bytes)
}

/// Whether `text` could be base64 of some text: long enough, in the alphabet,
/// and decoding to valid UTF-8.
fn decodes_to_text(text: &str) -> Option<String> {
    let looks_encoded = text.len() >= 4
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+/=-_".contains(&byte));
    looks_encoded
        .then(|| decode(text))
        .flatten()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
}

/// What to do with the text.
enum Direction {
    Encode,
    Decode,
    /// Encode it, and decode it too when it looks encoded.
    Both,
}

impl PaletteTool for Base64 {
    fn name(&self) -> &'static str {
        "Base64"
    }

    fn about(&self) -> &'static str {
        "Encode and decode Base64"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Binary
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[
            Usage::new("base64", "[decode] <text>", "base64 hello world"),
            Usage::new("b64d", "<base64>", "b64d aGVsbG8gd29ybGQ="),
        ];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let (direction, rest) =
            if let Some(rest) = after_keyword(request.text, &["unbase64", "b64d"]) {
                (Direction::Decode, rest)
            } else if let Some(rest) = after_keyword(request.text, &["base64", "b64"]) {
                let (word, after) = split_word(rest);
                match word.to_ascii_lowercase().as_str() {
                    "decode" | "d" | "-d" => (Direction::Decode, after),
                    "encode" | "e" | "-e" => (Direction::Encode, after),
                    _ => (Direction::Both, rest),
                }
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
                Glyph::Binary,
                input.describe("Base64"),
                encode(text.as_bytes(), false),
            ));
            let url_safe = encode(text.as_bytes(), true);
            if url_safe != answers[0].text.trim_end_matches('=') {
                answers.push(Answer::new(
                    Glyph::Binary,
                    input.describe("Base64 URL-safe"),
                    url_safe,
                ));
            }
        }
        match (direction, decodes_to_text(text)) {
            (Direction::Encode, _) | (Direction::Both, None) => {}
            (_, Some(decoded)) => answers.push(Answer::new(
                Glyph::Binary,
                input.describe("Decoded"),
                decoded,
            )),
            (Direction::Decode, None) => answers.push(Answer::new(
                Glyph::Binary,
                "Not Base64 of text",
                text.to_owned(),
            )),
        }
        answers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{ask, ask_with};

    #[test]
    fn the_rfc_vectors_encode() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(encode(plain.as_bytes(), false), encoded);
            assert_eq!(decode(encoded), Some(plain.as_bytes().to_vec()));
        }
    }

    #[test]
    fn the_url_safe_alphabet_has_no_padding_and_decodes_either_way() {
        assert_eq!(encode(&[0xfb, 0xff, 0xfe], false), "+//+");
        assert_eq!(encode(&[0xfb, 0xff, 0xfe], true), "-__-");
        assert_eq!(decode("-__-"), Some(vec![0xfb, 0xff, 0xfe]));
        assert_eq!(decode("Zg"), Some(b"f".to_vec()));
        assert_eq!(decode("Zm9v\nYmFy"), Some(b"foobar".to_vec()));
    }

    #[test]
    fn what_is_not_base64_does_not_decode() {
        assert_eq!(decode("Z"), None);
        assert_eq!(decode("Zg==Zg"), None);
        assert_eq!(decode("Zm9v!"), None);
        assert_eq!(decode("Zg==="), None);
    }

    #[test]
    fn text_is_encoded_and_decoded_when_it_looks_encoded() {
        let answers = ask("base64 hello world");
        assert_eq!(answers[0].text, "aGVsbG8gd29ybGQ=");
        assert_eq!(answers.len(), 1);
        // Characters that differ between the alphabets add the URL-safe one.
        let answers = ask("base64 ???>>>");
        assert_eq!(answers[0].text, "Pz8/Pj4+");
        assert_eq!(answers[1].text, "Pz8_Pj4-");
        assert_eq!(answers[1].detail, "Base64 URL-safe");
        let answers = ask("b64 aGVsbG8=");
        assert!(
            answers
                .iter()
                .any(|a| a.text == "hello" && a.detail == "Decoded")
        );
    }

    #[test]
    fn the_direction_can_be_asked_for() {
        assert_eq!(ask("base64 decode aGVsbG8=")[0].text, "hello");
        assert_eq!(ask("unbase64 aGVsbG8=")[0].text, "hello");
        assert_eq!(ask("base64 encode aGVsbG8=")[0].text, "YUdWc2JHOD0=");
        assert_eq!(ask("base64 decode ???")[0].detail, "Not Base64 of text");
    }

    #[test]
    fn the_selection_is_used_when_nothing_is_typed() {
        let answers = ask_with("base64", Some("hello"), false);
        assert_eq!(answers[0].text, "aGVsbG8=");
        assert_eq!(answers[0].detail, "Base64 · selection");
        assert!(ask("base64").is_empty());
    }
}
