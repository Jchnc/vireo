//! What a character is made of: its code point, its bytes and the ways to
//! write it in code.

use std::fmt::Write as _;

use crate::args::{Input, after_keyword};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Unicode;

/// The most characters of a text that are taken apart.
const MOST: usize = 64;

/// The character `U+1F600`, `u+e9` or `0xe9` names, when it is one.
fn from_code_point(text: &str) -> Option<char> {
    let lower = text.trim().to_ascii_lowercase();
    let digits = lower
        .strip_prefix("u+")
        .or_else(|| lower.strip_prefix("0x"))
        .or_else(|| {
            lower
                .strip_prefix("\\u{")
                .and_then(|rest| rest.strip_suffix('}'))
        })?;
    u32::from_str_radix(digits, 16)
        .ok()
        .and_then(char::from_u32)
}

/// `chars` as code points: `U+00E9 U+0041`.
fn code_points(chars: &[char]) -> String {
    let words: Vec<String> = chars
        .iter()
        .map(|c| format!("U+{:04X}", u32::from(*c)))
        .collect();
    words.join(" ")
}

/// The bytes of `text` in UTF-8, in hex.
fn utf8(text: &str) -> String {
    let words: Vec<String> = text.bytes().map(|byte| format!("{byte:02X}")).collect();
    words.join(" ")
}

/// `text` in UTF-16, as hex words.
fn utf16(text: &str) -> String {
    let words: Vec<String> = text
        .encode_utf16()
        .map(|unit| format!("{unit:04X}"))
        .collect();
    words.join(" ")
}

/// `chars` as the escapes of Rust and JavaScript: `\u{e9}`.
fn escapes(chars: &[char]) -> String {
    chars.iter().fold(String::new(), |mut text, c| {
        let _ = write!(text, "\\u{{{:x}}}", u32::from(*c));
        text
    })
}

/// `chars` as HTML entities: `&#233;`.
fn entities(chars: &[char]) -> String {
    chars.iter().fold(String::new(), |mut text, c| {
        let _ = write!(text, "&#{};", u32::from(*c));
        text
    })
}

/// What kind of character a single one is, in a word.
fn kind(c: char) -> &'static str {
    if c.is_ascii_control() || c.is_control() {
        "Control character"
    } else if c.is_alphabetic() {
        if c.is_uppercase() {
            "Uppercase letter"
        } else if c.is_lowercase() {
            "Lowercase letter"
        } else {
            "Letter"
        }
    } else if c.is_numeric() {
        "Number"
    } else if c.is_whitespace() {
        "Space"
    } else {
        "Symbol or punctuation"
    }
}

impl PaletteTool for Unicode {
    fn name(&self) -> &'static str {
        "Unicode"
    }

    fn about(&self) -> &'static str {
        "Code points, bytes and escapes of a character"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Text
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[Usage::new("unicode", "<character | U+1F600>", "unicode é")];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let Some(rest) = after_keyword(request.text, &["unicode", "char", "codepoint"]) else {
            return Vec::new();
        };
        let Some(input) = Input::of(request, rest) else {
            return Vec::new();
        };
        let named;
        let text = match from_code_point(input.text()) {
            Some(c) => {
                named = c.to_string();
                named.as_str()
            }
            None => input.text().trim_matches(['\r', '\n']),
        };
        let chars: Vec<char> = text.chars().take(MOST).collect();
        if chars.is_empty() {
            return Vec::new();
        }
        let shown: String = chars.iter().collect();
        let row = |label: &str, text: String| Answer::new(Glyph::Text, input.describe(label), text);
        let mut answers = Vec::new();
        if let [c] = chars[..] {
            answers.push(
                Answer::new(Glyph::Text, kind(c), code_points(&chars)).titled(format!(
                    "{}  {}",
                    code_points(&chars),
                    if c.is_control() || c.is_whitespace() {
                        String::new()
                    } else {
                        c.to_string()
                    }
                )),
            );
        } else {
            answers.push(row("Code points", code_points(&chars)));
        }
        answers.push(row("UTF-8 bytes", utf8(&shown)));
        answers.push(row("UTF-16", utf16(&shown)));
        answers.push(row("Escape", escapes(&chars)));
        answers.push(row("HTML entity", entities(&chars)));
        answers
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::{ask, ask_with};

    fn texts(request: &str) -> Vec<String> {
        ask(request).into_iter().map(|answer| answer.text).collect()
    }

    #[test]
    fn a_character_is_taken_apart() {
        assert_eq!(
            texts("unicode é"),
            ["U+00E9", "C3 A9", "00E9", "\\u{e9}", "&#233;"]
        );
    }

    #[test]
    fn a_code_point_names_its_character() {
        let answers = ask("unicode U+1F600");
        assert_eq!(answers[0].text, "U+1F600");
        assert!(answers[0].title.ends_with('😀'));
        assert_eq!(answers[1].text, "F0 9F 98 80");
        assert_eq!(answers[2].text, "D83D DE00");
        assert_eq!(texts("char 0x41")[0], "U+0041");
    }

    #[test]
    fn a_text_is_listed_code_point_by_code_point() {
        let answers = ask("unicode hi");
        assert_eq!(answers[0].text, "U+0068 U+0069");
        assert_eq!(answers[0].detail, "Code points");
        assert_eq!(answers[4].text, "&#104;&#105;");
    }

    #[test]
    fn the_kind_of_a_single_character_is_said() {
        assert_eq!(ask("unicode A")[0].detail, "Uppercase letter");
        assert_eq!(ask("unicode 7")[0].detail, "Number");
        assert_eq!(ask("unicode !")[0].detail, "Symbol or punctuation");
    }

    #[test]
    fn the_selection_is_taken_apart_when_nothing_is_typed() {
        let answers = ask_with("unicode", Some("ñ"), false);
        assert_eq!(answers[0].text, "U+00F1");
        assert_eq!(answers[1].detail, "UTF-8 bytes · selection");
    }

    #[test]
    fn what_is_not_a_character_asks_nothing() {
        assert!(ask("unicode").is_empty());
        assert!(ask("unicode U+110000X")[0].text.starts_with("U+0055"));
    }
}
