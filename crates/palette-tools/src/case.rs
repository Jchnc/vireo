//! Changing the case of identifiers and phrases: `camelCase`, `snake_case`,
//! `kebab-case` and the rest.

use crate::args::{Input, split_word};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Case;

/// A way of writing words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    Camel,
    Pascal,
    Snake,
    Kebab,
    Constant,
    Dot,
    Title,
    Sentence,
    Upper,
    Lower,
}

impl Style {
    /// The styles, in the order `case` lists them.
    const ALL: [Self; 10] = [
        Self::Camel,
        Self::Pascal,
        Self::Snake,
        Self::Kebab,
        Self::Constant,
        Self::Dot,
        Self::Title,
        Self::Sentence,
        Self::Upper,
        Self::Lower,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Camel => "camelCase",
            Self::Pascal => "PascalCase",
            Self::Snake => "snake_case",
            Self::Kebab => "kebab-case",
            Self::Constant => "CONSTANT_CASE",
            Self::Dot => "dot.case",
            Self::Title => "Title Case",
            Self::Sentence => "Sentence case",
            Self::Upper => "UPPER CASE",
            Self::Lower => "lower case",
        }
    }

    /// The style a word of the query names.
    fn named(word: &str) -> Option<Self> {
        Some(match word.to_ascii_lowercase().as_str() {
            "camel" | "camelcase" => Self::Camel,
            "pascal" | "pascalcase" => Self::Pascal,
            "snake" | "snake_case" => Self::Snake,
            "kebab" | "kebab-case" | "dash" => Self::Kebab,
            "constant" | "screaming" | "constant_case" => Self::Constant,
            "dot" | "dotcase" => Self::Dot,
            "title" | "titlecase" => Self::Title,
            "sentence" => Self::Sentence,
            "upper" | "uppercase" => Self::Upper,
            "lower" | "lowercase" => Self::Lower,
            _ => return None,
        })
    }

    /// `words` written in the style.
    fn write(self, words: &[String]) -> String {
        let capital = |word: &str| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect::<String>())
                .unwrap_or_default()
        };
        match self {
            Self::Camel => words
                .iter()
                .enumerate()
                .map(|(at, word)| if at == 0 { word.clone() } else { capital(word) })
                .collect(),
            Self::Pascal => words.iter().map(|word| capital(word)).collect(),
            Self::Snake => words.join("_"),
            Self::Kebab => words.join("-"),
            Self::Constant => words.join("_").to_uppercase(),
            Self::Dot => words.join("."),
            Self::Title => words
                .iter()
                .map(|word| capital(word))
                .collect::<Vec<_>>()
                .join(" "),
            Self::Sentence => capital(&words.join(" ")),
            Self::Upper => words.join(" ").to_uppercase(),
            Self::Lower => words.join(" "),
        }
    }
}

/// The lowercase words of `text`: split at anything that is not a letter or
/// digit, between a lowercase letter and a capital, and where a run of
/// capitals ends before a word, so `XMLHttpRequest` is `xml http request`.
fn words(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    for (at, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            continue;
        }
        let before = at.checked_sub(1).map(|before| chars[before]);
        let after = chars.get(at + 1).copied();
        let starts = c.is_uppercase()
            && !word.is_empty()
            && (before.is_some_and(|b| b.is_lowercase() || b.is_ascii_digit())
                || (before.is_some_and(char::is_uppercase)
                    && after.is_some_and(char::is_lowercase)));
        if starts {
            words.push(std::mem::take(&mut word));
        }
        word.extend(c.to_lowercase());
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// `text` in `style`, line by line.
fn convert(text: &str, style: Style) -> String {
    text.lines()
        .map(|line| style.write(&words(line)))
        .collect::<Vec<_>>()
        .join("\n")
}

impl PaletteTool for Case {
    fn name(&self) -> &'static str {
        "Case"
    }

    fn about(&self) -> &'static str {
        "camelCase, snake_case, kebab-case and more"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Case
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[
            Usage::new("case", "<text>", "case Hello World"),
            Usage::new("snake", "<text>", "snake getUserName"),
            Usage::new("camel", "<text>", "camel user_name"),
            Usage::new("kebab", "<text>", "kebab Hello World"),
        ];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let (word, rest) = split_word(request.text);
        let styles = if word.eq_ignore_ascii_case("case") {
            Style::ALL.to_vec()
        } else if let Some(style) = Style::named(word) {
            vec![style]
        } else {
            return Vec::new();
        };
        let Some(input) = Input::of(request, rest) else {
            return Vec::new();
        };
        styles
            .into_iter()
            .map(|style| {
                Answer::new(
                    Glyph::Case,
                    input.describe(style.name()),
                    convert(input.text(), style),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{ask, ask_with};

    fn all(text: &str) -> Vec<String> {
        Style::ALL
            .iter()
            .map(|&style| convert(text, style))
            .collect()
    }

    #[test]
    fn identifiers_split_into_words_wherever_they_are_written() {
        for text in [
            "getUserName",
            "get_user_name",
            "get-user-name",
            "GetUserName",
            "get user name",
            "GET_USER_NAME",
        ] {
            assert_eq!(words(text), ["get", "user", "name"], "{text}");
        }
    }

    #[test]
    fn runs_of_capitals_and_digits_stay_together_as_words() {
        assert_eq!(words("XMLHttpRequest"), ["xml", "http", "request"]);
        assert_eq!(words("parseHTML"), ["parse", "html"]);
        assert_eq!(words("utf8Decoder"), ["utf8", "decoder"]);
        assert_eq!(words("  --a__b  "), ["a", "b"]);
        assert!(words("").is_empty());
    }

    #[test]
    fn every_style_writes_the_words_its_way() {
        assert_eq!(
            all("get user name"),
            [
                "getUserName",
                "GetUserName",
                "get_user_name",
                "get-user-name",
                "GET_USER_NAME",
                "get.user.name",
                "Get User Name",
                "Get user name",
                "GET USER NAME",
                "get user name",
            ]
        );
    }

    #[test]
    fn a_style_keyword_gives_one_answer_and_case_gives_all() {
        assert_eq!(ask("snake getUserName")[0].text, "get_user_name");
        assert_eq!(ask("Camel get_user_name")[0].text, "getUserName");
        assert_eq!(ask("constant fooBar")[0].text, "FOO_BAR");
        assert_eq!(ask("case Hello World").len(), 10);
        assert!(ask("snake").is_empty());
    }

    #[test]
    fn a_selection_of_several_lines_is_converted_line_by_line() {
        let answers = ask_with("snake", Some("fooBar\nbazQux"), false);
        assert_eq!(answers[0].text, "foo_bar\nbaz_qux");
        assert_eq!(answers[0].detail, "snake_case · selection");
    }

    #[test]
    fn words_that_name_no_style_are_ignored() {
        assert!(ask("snakes alive").is_empty());
        assert!(ask("cases").is_empty());
    }
}
