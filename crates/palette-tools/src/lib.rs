//! The tools the command palette answers with, as Spotlight does: a
//! calculator, generators of ids, passwords and text, and converters for the
//! text developers keep reshaping.
//!
//! Every tool is a [`PaletteTool`] of its own module, listed in [`tools`]. A
//! tool reads what was typed, and the selection of the editor when it has
//! work for one, and answers with rows to show; the palette copies the text
//! of the row that is chosen. The tools are pure: the clock and the source of
//! randomness come with the request, so every answer can be tested.

#![warn(missing_docs)]
#![cfg_attr(
    test,
    allow(
        clippy::assert_is_empty,
        reason = "an answer that is empty is how a tool says the request is not for it"
    )
)]
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "the tools convert between numeric types on purpose, with their limits checked"
)]

mod args;
mod base64;
mod calc;
mod case;
mod chmod;
mod cidr;
mod color;
mod cron;
mod hash;
mod http;
mod json;
mod jwt;
mod lines;
mod lorem;
mod nanoid;
mod password;
mod pattern;
mod random;
mod rng;
mod stats;
mod suggest;
mod time;
mod ulid;
mod unicode;
mod url;
mod uuid;

pub use rng::{OsRng, Rng};
pub use suggest::{Suggestion, suggest};

/// What is asked of the tools.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// What was typed, without the `=` that asks for tools alone.
    pub text: &'a str,
    /// The text selected in the editor, for the tools that work on one.
    pub selection: Option<&'a str>,
    /// Whether tools were asked for, with `=`: the tools then answer what
    /// they would otherwise leave to the files and commands, such as a lone
    /// number.
    pub forced: bool,
    /// The time now, in milliseconds since 1970 (UTC).
    pub now_ms: i64,
}

/// The kind of picture to draw before an answer; the palette maps each to an
/// icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    /// Arithmetic and conversions.
    Calculator,
    /// A measure in a unit.
    Ruler,
    /// An identifier.
    Fingerprint,
    /// A password.
    Key,
    /// A random draw.
    Dice,
    /// Running text.
    Text,
    /// A color.
    Palette,
    /// Encoded text.
    Binary,
    /// A link.
    Link,
    /// JSON.
    Braces,
    /// The case of words.
    Case,
    /// A digest.
    Hash,
    /// A date and time.
    Clock,
    /// How much text.
    Counter,
    /// A pattern.
    Regex,
    /// What a status code means.
    Info,
    /// Permissions.
    Lock,
    /// A signed token.
    Shield,
}

/// One row of what the tools answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The name of the tool that gave it.
    pub tool: &'static str,
    /// The picture before it.
    pub glyph: Glyph,
    /// The result in one line, as it is shown.
    pub title: String,
    /// What the result is, such as `SHA-256` or the sum that gave it.
    pub detail: String,
    /// What is copied or put in the editor: the whole result.
    pub text: String,
    /// The color it stands for, drawn as a swatch in place of the picture.
    pub swatch: Option<[u8; 3]>,
    /// Whether it was drawn at random: asking again gives another.
    pub fresh: bool,
}

/// The most characters of a result shown in a row.
const TITLE_LIMIT: usize = 120;

impl Answer {
    /// An answer whose title is the first line of `text`.
    pub fn new(glyph: Glyph, detail: impl Into<String>, text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            tool: "",
            glyph,
            title: one_line(&text),
            detail: detail.into(),
            text,
            swatch: None,
            fresh: false,
        }
    }

    /// Shows `title` in place of the result's first line.
    #[must_use]
    pub fn titled(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Draws the color `rgb` before the answer.
    #[must_use]
    pub fn swatch(mut self, rgb: [u8; 3]) -> Self {
        self.swatch = Some(rgb);
        self
    }

    /// Marks the answer as drawn at random.
    #[must_use]
    pub fn fresh(mut self) -> Self {
        self.fresh = true;
        self
    }
}

/// `text` on one line: its first line, cut short when long and marked when
/// there is more.
pub fn one_line(text: &str) -> String {
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let first = lines.next().unwrap_or_default().trim();
    let more = lines.next().is_some();
    let mut shown: String = first.chars().take(TITLE_LIMIT).collect();
    if more || first.chars().count() > TITLE_LIMIT {
        shown.push('…');
    }
    shown
}

/// One way of asking a tool, as the palette teaches it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    /// The word a request starts with: empty for what the tool knows by its
    /// shape, such as a color or a sum.
    pub keyword: &'static str,
    /// What follows the keyword, as `[length] [simple]`: `[...]` is optional
    /// and `<...>` is to be given.
    pub args: &'static str,
    /// A whole request that the tool answers, which the palette puts in the
    /// box to start from.
    pub example: &'static str,
}

impl Usage {
    /// A usage of a tool.
    pub const fn new(keyword: &'static str, args: &'static str, example: &'static str) -> Self {
        Self {
            keyword,
            args,
            example,
        }
    }

    /// The whole of it as it is typed: `password [length] [simple]`.
    pub fn syntax(&self) -> String {
        match (self.keyword.is_empty(), self.args.is_empty()) {
            (_, true) => self.keyword.to_owned(),
            (true, false) => self.args.to_owned(),
            (false, false) => format!("{} {}", self.keyword, self.args),
        }
    }
}

/// A tool of the palette.
pub trait PaletteTool: Sync {
    /// The name shown for it.
    fn name(&self) -> &'static str;

    /// What it does, in a few words.
    fn about(&self) -> &'static str;

    /// The picture of the tool.
    fn glyph(&self) -> Glyph;

    /// The ways to ask it, the first of them the best to start from. The
    /// palette teaches these: it lists them, completes their keywords and
    /// shows what they make as the keyword is typed.
    fn usage(&self) -> &'static [Usage];

    /// Whether the palette may keep what was typed to ask it, to offer it again. Not for a tool
    /// that takes what a person pastes, such as a token or a document: what is typed would stay
    /// on disk and come back on the screen. It is for the tools whose requests are a word and a
    /// parameter, such as `password 20`.
    fn remembers_request(&self) -> bool {
        false
    }

    /// What it makes of the request: nothing when the request is not for it.
    fn answer(&self, request: &Request<'_>, rng: &mut dyn Rng) -> Vec<Answer>;
}

/// Every tool, in the order their answers are listed.
pub fn tools() -> &'static [&'static dyn PaletteTool] {
    &[
        &calc::Calculator,
        &password::Password,
        &uuid::Uuid,
        &color::Color,
        &time::Time,
        &random::Random,
        &lorem::Lorem,
        &base64::Base64,
        &url::Url,
        &json::Json,
        &case::Case,
        &hash::Hash,
        &jwt::Jwt,
        &cron::Cron,
        &lines::Lines,
        &unicode::Unicode,
        &cidr::Cidr,
        &ulid::Ulid,
        &nanoid::Nanoid,
        &stats::Stats,
        &pattern::Pattern,
        &http::Http,
        &chmod::Chmod,
    ]
}

/// The most rows all the tools answer with together.
const MOST_ANSWERS: usize = 12;

/// What the tools answer to `request`, in the order of [`tools`].
pub fn answer(request: &Request<'_>, rng: &mut dyn Rng) -> Vec<Answer> {
    let mut answers = Vec::new();
    if request.text.trim().is_empty() && request.selection.is_none() {
        return answers;
    }
    for tool in tools() {
        for mut answer in tool.answer(request, rng) {
            answer.tool = tool.name();
            answers.push(answer);
        }
    }
    answers.truncate(MOST_ANSWERS);
    answers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Seeded;

    pub(crate) fn ask(text: &str) -> Vec<Answer> {
        ask_with(text, None, false)
    }

    pub(crate) fn ask_with(text: &str, selection: Option<&str>, forced: bool) -> Vec<Answer> {
        let request = Request {
            text,
            selection,
            forced,
            now_ms: 1_732_450_000_000,
        };
        answer(&request, &mut Seeded::new(7))
    }

    #[test]
    fn what_is_pasted_into_a_tool_is_not_for_the_palette_to_keep() {
        let remembered: Vec<_> = tools()
            .iter()
            .filter(|tool| tool.remembers_request())
            .map(|tool| tool.name())
            .collect();

        for tool in ["JWT", "Base64", "Hash", "URL encoding", "JSON"] {
            assert!(!remembered.contains(&tool), "{tool}");
        }
        assert!(remembered.contains(&"Password"));
    }

    #[test]
    fn the_tools_have_names_and_usages_of_their_own() {
        let names: Vec<_> = tools().iter().map(|tool| tool.name()).collect();
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), names.len());
        for tool in tools() {
            assert!(!tool.usage().is_empty(), "{}", tool.name());
            assert!(!tool.about().is_empty(), "{}", tool.name());
        }
    }

    #[test]
    fn every_usage_is_answered_by_its_tool_and_starts_with_its_keyword() {
        for tool in tools() {
            for usage in tool.usage() {
                let example = usage.example;
                let request = Request {
                    text: example,
                    selection: Some("sample text"),
                    forced: true,
                    now_ms: 1_732_450_000_000,
                };
                let answers = tool.answer(&request, &mut Seeded::new(1));
                assert!(!answers.is_empty(), "{}: {example}", tool.name());
                assert!(
                    example
                        .to_ascii_lowercase()
                        .starts_with(&usage.keyword.to_ascii_lowercase()),
                    "{}: {example}",
                    tool.name()
                );
            }
        }
    }

    #[test]
    fn a_keyword_is_taught_by_one_usage_only() {
        let mut keywords: Vec<_> = tools()
            .iter()
            .flat_map(|tool| tool.usage())
            .map(|usage| usage.keyword)
            .filter(|keyword| !keyword.is_empty())
            .collect();
        let all = keywords.len();
        keywords.sort_unstable();
        keywords.dedup();
        assert_eq!(keywords.len(), all);
    }

    #[test]
    fn a_usage_reads_as_it_is_typed() {
        assert_eq!(
            Usage::new("password", "[length]", "password 20").syntax(),
            "password [length]"
        );
        assert_eq!(Usage::new("now", "", "now").syntax(), "now");
        assert_eq!(
            Usage::new("", "<expression>", "2+2").syntax(),
            "<expression>"
        );
    }

    #[test]
    fn nothing_typed_asks_nothing() {
        assert!(ask("").is_empty());
        assert!(ask("   ").is_empty());
    }

    #[test]
    fn a_title_is_the_first_line_and_says_when_there_is_more() {
        assert_eq!(one_line("one"), "one");
        assert_eq!(one_line("one\ntwo"), "one…");
        assert_eq!(one_line(&"x".repeat(300)).chars().count(), TITLE_LIMIT + 1);
    }

    #[test]
    fn words_that_are_nobody_s_tool_get_no_answer() {
        assert!(ask("main.rs").is_empty());
        assert!(ask("src/lib").is_empty());
        assert!(ask("parser").is_empty());
        assert!(ask("e").is_empty());
        assert!(ask("pi").is_empty());
        assert!(ask("2024").is_empty());
    }
}
