//! Mistakes in the files that configure Vireo, with the place they are in the
//! text.
//!
//! Every such file (the settings, the key bindings, the tasks, the launch
//! configurations and the snippets) is read forgivingly: an entry that is wrong
//! is left out, with a [`Problem`] that says what is wrong with it and where.
//! A message tells it to a person in a sentence; the range of text is what an
//! editor underlines when the file is open.

use std::ops::Range;

use serde::de::DeserializeOwned;

use crate::json_tree::{self, Kind, Node};
use crate::jsonc::{lenient_json, line_and_column, offset_of};
use crate::suggest;

/// How serious a [`Problem`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// The file cannot be read at all: it is not JSON.
    Error,
    /// Something in the file is ignored, and the rest is used.
    Warning,
}

/// Something wrong in a configuration file, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Byte range of the key or value in the text.
    pub range: Range<usize>,
    /// Whether the file is rejected or the entry only left out.
    pub severity: Severity,
    /// What is wrong, in a sentence.
    pub message: String,
    /// The line where it starts, counted from 1.
    pub line: usize,
    /// The column where it starts, counted from 1 in characters.
    pub column: usize,
}

impl Problem {
    /// A problem at `range` of `text`.
    pub(crate) fn new(
        text: &str,
        range: Range<usize>,
        severity: Severity,
        message: String,
    ) -> Self {
        let (line, column) = line_and_column(text, range.start);
        Self {
            range,
            severity,
            message,
            line,
            column,
        }
    }

    /// The message with its place: `message at line 3 column 5`.
    pub fn located(&self) -> String {
        format!(
            "{} at line {} column {}",
            self.message, self.line, self.column
        )
    }
}

/// A mistake in one entry of a file, before the file is told which it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Located {
    /// What the message is about.
    pub range: Range<usize>,
    pub message: String,
}

impl Located {
    pub fn new(range: Range<usize>, message: impl Into<String>) -> Self {
        Self {
            range,
            message: message.into(),
        }
    }

    /// The mistake as a warning, as it is in `text`.
    pub fn warning(self, text: &str) -> Problem {
        Problem::new(text, self.range, Severity::Warning, self.message)
    }
}

/// The entry `node` of `clean` read as a `T`, or what is wrong with it and
/// where: the member whose value is of the wrong kind, the member `serde` did
/// not expect, or the entry itself when something is missing.
pub(crate) fn read_entry<T: DeserializeOwned>(clean: &str, node: &Node) -> Result<T, Located> {
    let text = &clean[node.span.clone()];
    serde_json::from_str(text).map_err(|err| {
        // `serde_json` stops at the end of what it found wrong.
        let at = node.span.start + offset_of(text, err.line(), err.column());
        let range = node.innermost(at);
        let range = if range == node.span {
            node.anchor()
        } else {
            range
        };
        Located::new(range, plain_message(&err.to_string()))
    })
}

/// The mistake that keeps `clean`, the text of a file as plain JSON, from
/// being read, as an error at the place `err` found it. `text` is the file as
/// it was written.
pub(crate) fn syntax_error(text: &str, clean: &str, err: &serde_json::Error) -> Problem {
    let at = offset_of(clean, err.line(), err.column());
    let end = clean[at..].chars().next().map_or(at, |c| at + c.len_utf8());
    Problem::new(
        text,
        at..end,
        Severity::Error,
        plain_message(&err.to_string()),
    )
}

/// The entries of a file that is an object with a list of them under a name,
/// as the tasks and the launch configurations are.
#[derive(Debug, Default)]
pub(crate) struct Entries {
    /// The file as plain JSON, which the entries' places are in.
    pub clean: String,
    pub items: Vec<Node>,
    /// What keeps the file or its list from being read, if anything.
    pub problems: Vec<Problem>,
}

/// Finds the entries in the list `name` of the object `text` holds. `what`
/// names what the list holds, for a message. Another member, such as the
/// `version` that files written for other tools have, is ignored.
pub(crate) fn entries_in(text: &str, name: &str, what: &str) -> Entries {
    let clean = lenient_json(text);
    let mut found = Entries::default();
    if !clean.trim().is_empty() {
        match serde_json::from_str::<serde_json::Value>(&clean) {
            Ok(serde_json::Value::Object(_)) => {
                let file = json_tree::parse(&clean);
                match file.field(name) {
                    Some(list) if matches!(list.value.kind, Kind::Array(_)) => {
                        found.items = list.value.items().to_vec();
                    }
                    Some(list) => {
                        let message = format!("`{name}` must be a list of {what}");
                        let range = list.value.anchor();
                        found
                            .problems
                            .push(Problem::new(text, range, Severity::Error, message));
                    }
                    None => {}
                }
            }
            Ok(_) => {
                let start = clean.len() - clean.trim_start().len();
                let message = format!("the file must hold an object with a list of {what}");
                found.problems.push(Problem::new(
                    text,
                    start..start + 1,
                    Severity::Error,
                    message,
                ));
            }
            Err(err) => found.problems.push(syntax_error(text, &clean, &err)),
        }
    }
    found.clean = clean;
    found
}

/// What `serde` says of a mistake, said short: `expected a number, found a
/// string`, with the place it ends with left out and a name that is near
/// one expected offered.
pub(crate) fn plain_message(message: &str) -> String {
    let message = message.split(" at line ").next().unwrap_or(message);
    if let Some(rest) = message.strip_prefix("invalid type: ")
        && let Some((found, expected)) = rest.split_once(", expected ")
    {
        return format!(
            "expected {}, found {}",
            expected_kind(expected),
            found_kind(found)
        );
    }
    if let Some(rest) = message.strip_prefix("invalid value: ")
        && let Some((found, expected)) = rest.split_once(", expected ")
    {
        let number = matches!(
            found.split_once(' ').map(|(kind, _)| kind),
            Some("integer" | "floating")
        );
        return if number && is_number(expected) {
            let literal = found.split('`').nth(1).unwrap_or(found);
            format!("{literal} is out of range")
        } else {
            format!(
                "expected {}, found {}",
                expected_kind(expected),
                found_kind(found)
            )
        };
    }
    for (prefix, noun) in [("unknown field `", "field"), ("unknown variant `", "value")] {
        if let Some(rest) = message.strip_prefix(prefix)
            && let Some((name, expected)) = rest.split_once('`')
        {
            return unknown_name(noun, name, expected);
        }
    }
    match message {
        "expected value" => "expected a value".to_owned(),
        "trailing characters" => "unexpected text after the end of the file".to_owned(),
        m if m.starts_with("EOF while parsing") => "unexpected end of file".to_owned(),
        m => m.to_owned(),
    }
}

/// The message about an unknown name, which offers the name it is near when
/// `expected` lists one.
fn unknown_name(noun: &str, name: &str, expected: &str) -> String {
    let known: Vec<&str> = expected.split('`').skip(1).step_by(2).collect();
    match suggest::closest(name, known.iter().copied()) {
        Some(near) => format!("unknown {noun} `{name}` (did you mean `{near}`?)"),
        None if noun == "value" && !known.is_empty() => format!(
            "unknown value `{name}`, expected one of {}",
            known
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        None => format!("unknown {noun} `{name}`"),
    }
}

/// Whether `serde` calls what it expected a number: `u16`, `f64`.
fn is_number(expected: &str) -> bool {
    matches!(
        expected,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "f32"
            | "f64"
    )
}

/// What a value was expected to be, in a person's words.
fn expected_kind(expected: &str) -> String {
    match expected {
        "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8" | "i16" | "i32" | "i64" | "i128"
        | "isize" => "a whole number".to_owned(),
        "f32" | "f64" => "a number".to_owned(),
        "a sequence" => "a list".to_owned(),
        "a map" => "an object".to_owned(),
        "a borrowed string" | "string" => "a string".to_owned(),
        "bool" => "a boolean".to_owned(),
        other if other.starts_with("struct ") => "an object".to_owned(),
        other => other.to_owned(),
    }
}

/// What a value turned out to be, in a person's words: `string "x"` is a
/// string.
fn found_kind(found: &str) -> String {
    let kind = found.split_once(' ').map_or(found, |(kind, _)| kind);
    match kind {
        "string" => "a string",
        "integer" | "floating" => "a number",
        "boolean" => "a boolean",
        "null" | "unit" => "null",
        "sequence" => "a list",
        "map" => "an object",
        _ => return found.to_owned(),
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;
    use crate::json_tree;

    #[test]
    fn a_wrong_type_is_told_short() {
        assert_eq!(
            plain_message("invalid type: string \"wide\", expected f64"),
            "expected a number, found a string"
        );
        assert_eq!(
            plain_message("invalid type: string \"4\", expected u8"),
            "expected a whole number, found a string"
        );
        assert_eq!(
            plain_message("invalid type: integer `5`, expected a string"),
            "expected a string, found a number"
        );
        assert_eq!(
            plain_message("invalid type: floating point `1.5`, expected a boolean"),
            "expected a boolean, found a number"
        );
        assert_eq!(
            plain_message("invalid type: map, expected a sequence at line 3 column 9"),
            "expected a list, found an object"
        );
        assert_eq!(
            plain_message("invalid type: sequence, expected struct Entry"),
            "expected an object, found a list"
        );
        assert_eq!(
            plain_message("invalid type: null, expected a string"),
            "expected a string, found null"
        );
    }

    #[test]
    fn a_number_out_of_range_names_the_number() {
        assert_eq!(
            plain_message("invalid value: integer `300`, expected u8"),
            "300 is out of range"
        );
        assert_eq!(
            plain_message("invalid value: integer `-1`, expected u32 at line 1 column 4"),
            "-1 is out of range"
        );
    }

    #[test]
    fn an_unknown_name_offers_the_name_it_is_near() {
        assert_eq!(
            plain_message("unknown field `arg`, expected one of `name`, `command`, `args`, `cwd`"),
            "unknown field `arg` (did you mean `args`?)"
        );
        assert_eq!(
            plain_message("unknown field `zzzzzz`, expected one of `name`, `command`"),
            "unknown field `zzzzzz`"
        );
        assert_eq!(
            plain_message("unknown field `x`, there are no fields"),
            "unknown field `x`"
        );
        assert_eq!(
            plain_message("unknown variant `ofn`, expected one of `off`, `on`"),
            "unknown value `ofn` (did you mean `off`?)"
        );
        assert_eq!(
            plain_message("unknown variant `sometimes`, expected `on` or `off`"),
            "unknown value `sometimes`, expected one of `on`, `off`"
        );
    }

    #[test]
    fn syntax_and_other_messages_lose_their_place_and_jargon() {
        assert_eq!(
            plain_message("expected value at line 1 column 3"),
            "expected a value"
        );
        assert_eq!(
            plain_message("EOF while parsing a list at line 4 column 0"),
            "unexpected end of file"
        );
        assert_eq!(
            plain_message("trailing characters at line 2 column 1"),
            "unexpected text after the end of the file"
        );
        assert_eq!(
            plain_message("missing field `command`"),
            "missing field `command`"
        );
        assert_eq!(
            plain_message("expected `,` or `]` at line 2 column 5"),
            "expected `,` or `]`"
        );
    }

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct Entry {
        name: String,
        size: Option<f64>,
        args: Option<Vec<String>>,
    }

    #[derive(Debug, Deserialize)]
    struct Needs {
        #[allow(dead_code)]
        command: String,
    }

    fn mistake(text: &str) -> (String, String) {
        let node = json_tree::parse(text);
        let found = read_entry::<Entry>(text, &node).expect_err("a mistake");
        (text[found.range].to_owned(), found.message)
    }

    #[test]
    fn a_mistake_in_an_entry_is_pointed_at_where_it_is_written() {
        assert_eq!(
            mistake(r#"{ "name": "a", "size": "wide" }"#),
            (
                "\"wide\"".to_owned(),
                "expected a number, found a string".to_owned()
            )
        );
        assert_eq!(
            mistake(r#"{ "name": "a", "args": 5 }"#),
            ("5".to_owned(), "expected a list, found a number".to_owned())
        );
        assert_eq!(
            mistake(r#"{ "name": "a", "args": ["x", 7] }"#),
            (
                "7".to_owned(),
                "expected a string, found a number".to_owned()
            )
        );
        assert_eq!(
            mistake(r#"{ "name": "a", "arg": [] }"#),
            (
                "\"arg\"".to_owned(),
                "unknown field `arg` (did you mean `args`?)".to_owned()
            )
        );
    }

    #[test]
    fn something_missing_is_pointed_at_the_name_or_the_brace_of_the_entry() {
        assert_eq!(
            mistake(r#"{ "size": 1 }"#),
            ("{".to_owned(), "missing field `name`".to_owned())
        );
        let text = r#"{ "name": "Serve" }"#;
        let found = read_entry::<Needs>(text, &json_tree::parse(text)).expect_err("missing");
        assert_eq!(&text[found.range], "\"Serve\"");
        assert_eq!(found.message, "missing field `command`");
    }

    #[test]
    fn a_syntax_error_is_an_error_at_its_place() {
        let text = "{\n  \"a\": ,\n}";
        let err = serde_json::from_str::<serde_json::Value>(text).expect_err("not json");
        let problem = syntax_error(text, text, &err);
        assert_eq!(problem.severity, Severity::Error);
        assert_eq!((problem.line, problem.column), (2, 8));
        assert_eq!(problem.message, "expected a value");
        assert_eq!(problem.located(), "expected a value at line 2 column 8");
    }
}
