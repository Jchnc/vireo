//! Abbreviations of declarations: `m10-20`, `bgc#fff`, `pos:a`, `dib`.
//!
//! An abbreviation is a property, short or whole, and the parts of its value. A number takes a
//! unit and a hyphen, a `#` or a colon starts the next part:
//!
//! - `10`, `1.5` and `-3` are lengths, in `px` when whole and in `em` when not, unless the
//!   property takes a bare number, and `p`, `e`, `x` and `r` after a number are `%`, `em`, `ex`
//!   and `rem`;
//! - `#` and up to six digits is a color, whose short forms are made whole: `#1` is `#111`, `#12`
//!   is `#121212`, and `.5` after it gives its opacity;
//! - letters are a keyword of the property, which may be written short: `ta:c` is
//!   `text-align: center`;
//! - `$name` and `@name` are variables, and a name with parentheses is written as it is;
//! - a `!` at the end is `!important`.
//!
//! Only the properties that are known are expanded, and keywords that are not found are an
//! error, so that a word that is not an abbreviation is left alone.

mod tables;

use vireo_language::web::{is_color_keyword, property_keywords};

use crate::Syntax;
use crate::error::Error;
use crate::output::Output;

use self::tables::{declaration, is_unitless, property_alias};

/// What every property takes.
const GLOBALS: [&str; 3] = ["inherit", "initial", "unset"];

/// Expands `abbreviation` to a declaration, written for `syntax`.
pub(crate) fn expand(syntax: Syntax, abbreviation: &str) -> Result<Output, Error> {
    let abbreviation = abbreviation.trim();
    if abbreviation.len() > crate::LONGEST_ABBREVIATION {
        return Err(Error::TooLarge);
    }
    if abbreviation.is_empty() {
        return Err(Error::Empty);
    }
    let (body, important) = match abbreviation.strip_suffix('!') {
        Some(body) => (body, true),
        None => (abbreviation, false),
    };
    let mut out = Output::new();
    if body.is_empty() {
        out.text("!important");
        return Ok(out);
    }
    let (property, values) = declaration_of(body)?;
    out.text(&property);
    out.text(": ");
    if values.is_empty() {
        out.stop("");
    } else {
        out.text(&values.join(" "));
    }
    if important {
        out.text(" !important");
    }
    if syntax != Syntax::Sass {
        out.text(";");
    }
    Ok(out)
}

/// The property of `body` and the parts of its value.
fn declaration_of(body: &str) -> Result<(String, Vec<String>), Error> {
    if let Some((property, value)) = declaration(body) {
        return Ok((property.to_owned(), vec![value.to_owned()]));
    }
    let (property, rest) = split_property(body)?;
    let rest = rest.strip_prefix(':').unwrap_or(rest);
    let offset = body.len() - rest.len();
    let values = values_of(&property, rest, offset)?;
    Ok((property, values))
}

/// The property that `body` starts with, the longest that is known, and what follows it. A
/// property is letters and hyphens, so `m-a` is `m` and `-a`.
fn split_property(body: &str) -> Result<(String, &str), Error> {
    let mut end = 0;
    let mut chars = body.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let letter = c.is_ascii_alphabetic();
        let hyphen = c == '-'
            && chars
                .peek()
                .is_some_and(|(_, next)| next.is_ascii_alphabetic());
        if !(letter || hyphen) {
            break;
        }
        end = at + 1;
    }
    let name = &body[..end];
    // The longest name that is a property, whole or short.
    for at in (1..=name.len()).rev() {
        let candidate = &name[..at];
        if let Some(property) = property_alias(candidate) {
            return Ok((property.to_owned(), &body[at..]));
        }
        if property_keywords(candidate).is_some() {
            return Ok((candidate.to_owned(), &body[at..]));
        }
    }
    Err(Error::Unexpected {
        at: 0,
        found: body.chars().next().unwrap_or_default(),
    })
}

/// The parts of the value that `text` writes for `property`; `offset` is where `text` is in the
/// abbreviation, for the errors.
fn values_of(property: &str, text: &str, offset: usize) -> Result<Vec<String>, Error> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut values = Vec::new();
    let mut at = 0;
    let unexpected = |at: usize| Error::Unexpected {
        at: offset + chars.get(at).map_or(text.len(), |(byte, _)| *byte),
        found: chars.get(at).map_or('\0', |(_, c)| *c),
    };
    while at < chars.len() {
        // A hyphen between two parts, but not the sign of a number that starts the next.
        let before_word = chars
            .get(at + 1)
            .is_some_and(|(_, c)| c.is_ascii_alphabetic());
        if chars[at].1 == '-' && (!values.is_empty() || before_word) {
            at += 1;
            if at >= chars.len() {
                return Err(Error::Incomplete);
            }
        }
        let (_, c) = chars[at];
        let rest = &text[chars[at].0..];
        let (value, length) = if c == '#' {
            color(rest).ok_or_else(|| unexpected(at))?
        } else if c == '-' || c == '.' || c.is_ascii_digit() {
            number(property, rest).ok_or_else(|| unexpected(at))?
        } else if c == '$' || c == '@' {
            variable(rest).ok_or_else(|| unexpected(at))?
        } else if c.is_ascii_alphabetic() {
            word(property, rest).ok_or_else(|| unexpected(at))?
        } else {
            return Err(unexpected(at));
        };
        values.push(value);
        at += rest[..length].chars().count();
    }
    Ok(values)
}

/// A color: `#`, hex digits and the opacity after a dot. Returns it written out and how many
/// bytes of `text` it took.
fn color(text: &str) -> Option<(String, usize)> {
    let digits: String = text[1..]
        .chars()
        .take_while(char::is_ascii_hexdigit)
        .collect();
    let mut length = 1 + digits.len();
    let hex = match digits.len() {
        0 => "000".to_owned(),
        1 | 2 => digits.repeat(3),
        3 | 4 | 6 | 8 => digits.clone(),
        _ => return None,
    };
    // The opacity: `#000.5`.
    let alpha = text[length..].strip_prefix('.').and_then(|after| {
        let alpha: String = after.chars().take_while(char::is_ascii_digit).collect();
        (!alpha.is_empty()).then_some(alpha)
    });
    if let Some(alpha) = alpha {
        let channels: Vec<u32> = match hex.len() {
            3 => hex
                .chars()
                .filter_map(|c| c.to_digit(16))
                .map(|d| d * 17)
                .collect(),
            6 => (0..3)
                .filter_map(|n| u32::from_str_radix(&hex[2 * n..2 * n + 2], 16).ok())
                .collect(),
            _ => return None,
        };
        length += 1 + alpha.len();
        return Some((
            format!(
                "rgba({}, {}, {}, 0.{alpha})",
                channels[0], channels[1], channels[2]
            ),
            length,
        ));
    }
    Some((format!("#{hex}"), length))
}

/// A number with its unit. Returns it written out and how many bytes of `text` it took.
fn number(property: &str, text: &str) -> Option<(String, usize)> {
    let mut length = 0;
    let negative = text.starts_with('-');
    if negative {
        length += 1;
    }
    let digits_from = length;
    let whole = text[length..]
        .chars()
        .take_while(char::is_ascii_digit)
        .count();
    length += whole;
    let mut fraction = 0;
    if text[length..].starts_with('.') {
        fraction = text[length + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .count();
        if fraction > 0 {
            length += 1 + fraction;
        }
    }
    if whole == 0 && fraction == 0 {
        return None;
    }
    let mut digits = text[digits_from..length].to_owned();
    if digits.starts_with('.') {
        digits.insert(0, '0');
    }
    let unit: String = text[length..]
        .chars()
        .take_while(|c| c.is_ascii_alphabetic() || *c == '%')
        .collect();
    length += unit.len();
    let sign = if negative { "-" } else { "" };
    let unit = match unit.as_str() {
        "p" => "%".to_owned(),
        "e" => "em".to_owned(),
        "x" => "ex".to_owned(),
        "r" => "rem".to_owned(),
        _ => unit,
    };
    let is_zero = digits.chars().all(|c| c == '0' || c == '.');
    let fractional = fraction > 0;
    let written = if !unit.is_empty() {
        format!("{sign}{digits}{unit}")
    } else if is_zero || is_unitless(property) || (fractional && property == "line-height") {
        format!("{sign}{digits}")
    } else if fractional {
        format!("{sign}{digits}em")
    } else {
        format!("{sign}{digits}px")
    };
    Some((written, length))
}

/// A variable of SCSS, Sass or Less.
fn variable(text: &str) -> Option<(String, usize)> {
    let mut chars = text.char_indices().skip(1).peekable();
    let mut end = 1;
    while let Some((at, c)) = chars.next() {
        let hyphen = c == '-'
            && chars
                .peek()
                .is_some_and(|(_, next)| next.is_ascii_alphabetic());
        if !(c.is_ascii_alphanumeric() || c == '_' || hyphen) {
            break;
        }
        end = at + 1;
    }
    (end > 1).then(|| (text[..end].to_owned(), end))
}

/// A keyword of `property`, or a function, or a color's name.
fn word(property: &str, text: &str) -> Option<(String, usize)> {
    let letters = text
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(text.len());
    if text[letters..].starts_with('(') {
        let mut depth = 0_usize;
        for (at, c) in text[letters..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        let end = letters + at + 1;
                        return Some((text[..end].to_owned(), end));
                    }
                }
                _ => {}
            }
        }
        return None;
    }
    let word = &text[..letters];
    if is_color_keyword(word) {
        return Some((word.to_owned(), letters));
    }
    keyword(property, word).map(|keyword| (keyword, letters))
}

/// The keyword that `typed` stands for among those of `property`: the one it is, the first
/// that starts with it, or else the shortest that has its letters in order from the same first
/// letter.
fn keyword(property: &str, typed: &str) -> Option<String> {
    let known = property_keywords(property).unwrap_or_default();
    let words: Vec<&str> = known.into_iter().chain(GLOBALS).collect();
    if let Some(word) = words.iter().find(|word| **word == typed) {
        return Some((*word).to_owned());
    }
    if let Some(word) = words.iter().find(|word| word.starts_with(typed)) {
        return Some((*word).to_owned());
    }
    let first = typed.chars().next()?;
    words
        .iter()
        .filter(|word| word.starts_with(first) && in_order(typed, word))
        .min_by_key(|word| word.len())
        .map(|word| (*word).to_owned())
}

/// Whether the letters of `typed` are in `word` in the same order.
fn in_order(typed: &str, word: &str) -> bool {
    let mut letters = word.chars();
    typed.chars().all(|c| letters.any(|letter| letter == c))
}

#[cfg(test)]
mod tests;
