//! JSON, formatted or minified with the order of its keys kept.

use serde::de::IgnoredAny;

use crate::args::{Input, after_keyword};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Json;

/// How a value is laid out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    /// One level of indentation per nesting, two spaces each.
    Pretty,
    /// No blanks at all.
    Minified,
}

/// The most text an indented document may come to. Indenting adds a line break and the blanks of
/// its depth for each comma, so a short document that is deep and long makes a very large one.
const LONGEST_RESULT: usize = 4 * 1024 * 1024;

/// Why `source` is not JSON, as the parser says it, with its place.
pub(crate) fn check(source: &str) -> Result<(), String> {
    serde_json::from_str::<IgnoredAny>(source)
        .map(|_| ())
        .map_err(|err| err.to_string())
}

/// `source` laid out again, when it is valid JSON. Only the blanks between
/// tokens change: the order of keys, the spelling of numbers and the
/// escapes of strings stay as written.
pub(crate) fn reformat(source: &str, layout: Layout) -> Result<String, String> {
    check(source)?;
    let mut out = String::with_capacity(source.len());
    let mut depth = 0usize;
    let mut chars = source.chars().peekable();
    let newline = |out: &mut String, depth: usize| {
        if layout == Layout::Pretty {
            out.push('\n');
            out.push_str(&"  ".repeat(depth));
        }
    };
    while let Some(c) = chars.next() {
        if out.len() > LONGEST_RESULT {
            return Err("the indented text would be too large to show".to_owned());
        }
        match c {
            '"' => {
                out.push(c);
                copy_string(&mut chars, &mut out);
            }
            '{' | '[' => {
                out.push(c);
                let close = if c == '{' { '}' } else { ']' };
                skip_blanks(&mut chars);
                if chars.peek() == Some(&close) {
                    // An empty object or array stays on one line.
                    out.push(chars.next().unwrap_or(close));
                } else {
                    depth += 1;
                    newline(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => {
                out.push(c);
                if layout == Layout::Pretty {
                    out.push(' ');
                }
            }
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    Ok(out)
}

fn skip_blanks(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while chars.next_if(|c| c.is_whitespace()).is_some() {}
}

/// Copies the rest of a string, up to its closing quote.
fn copy_string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, out: &mut String) {
    while let Some(c) = chars.next() {
        out.push(c);
        match c {
            '\\' => out.extend(chars.next()),
            '"' => return,
            _ => {}
        }
    }
}

impl PaletteTool for Json {
    fn name(&self) -> &'static str {
        "JSON"
    }

    fn about(&self) -> &'static str {
        "Format and minify JSON"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Braces
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[Usage::new("json", "<json>", "json {\"a\":[1,2]}")];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let text = request.text.trim();
        let (rest, asked) = match after_keyword(text, &["json", "jsonfmt", "minify"]) {
            Some(rest) => (rest, true),
            // A document typed out is JSON before anybody says so.
            None if text.starts_with(['{', '[']) => (text, false),
            None => return Vec::new(),
        };
        let Some(input) = Input::of(request, rest) else {
            return Vec::new();
        };
        let source = input.text();
        match reformat(source, Layout::Pretty) {
            Ok(pretty) => {
                let mut answers = vec![Answer::new(
                    Glyph::Braces,
                    input.describe("Formatted"),
                    pretty,
                )];
                if let Ok(minified) = reformat(source, Layout::Minified)
                    && minified != source
                {
                    answers.push(Answer::new(
                        Glyph::Braces,
                        input.describe("Minified"),
                        minified,
                    ));
                }
                answers
            }
            Err(message) if asked => {
                let title = if check(source).is_ok() {
                    "Too large to indent"
                } else {
                    "Not valid JSON"
                };
                vec![Answer::new(Glyph::Braces, title, message)]
            }
            Err(_) => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{ask, ask_with};

    #[test]
    fn a_document_is_indented_with_its_keys_in_order() {
        let pretty =
            reformat(r#"{"b":1,"a":[1,2,{"c":null}],"e":{}}"#, Layout::Pretty).expect("json");
        assert_eq!(
            pretty,
            "{\n  \"b\": 1,\n  \"a\": [\n    1,\n    2,\n    {\n      \"c\": null\n    }\n  ],\n  \"e\": {}\n}"
        );
    }

    #[test]
    fn minifying_drops_every_blank_outside_strings() {
        let source = "{ \"a b\" : [ 1 , 2.50 , \"x  y\" ] ,\n \"c\" : \"q\\\"uote\" }";
        assert_eq!(
            reformat(source, Layout::Minified).expect("json"),
            r#"{"a b":[1,2.50,"x  y"],"c":"q\"uote"}"#
        );
    }

    #[test]
    fn numbers_and_escapes_keep_their_spelling() {
        let out = reformat(r#"[1e10, 0.10, "é\n"]"#, Layout::Minified).expect("json");
        assert_eq!(out, r#"[1e10,0.10,"é\n"]"#);
        assert_eq!(reformat("[]", Layout::Pretty).as_deref(), Ok("[]"));
        assert_eq!(reformat("  7 ", Layout::Pretty).as_deref(), Ok("7"));
    }

    #[test]
    fn a_document_that_indents_into_far_more_text_is_refused() {
        // Every comma of a list a hundred levels down is a line break and two hundred blanks.
        let source = format!(
            "{}{}0{}",
            "[".repeat(100),
            "0,".repeat(300_000),
            "]".repeat(100)
        );

        assert!(reformat(&source, Layout::Pretty).is_err());
        assert!(reformat(&source, Layout::Minified).is_ok());
        let answers = ask(&format!("json {source}"));
        assert_eq!(answers[0].detail, "Too large to indent");
    }

    #[test]
    fn what_is_not_json_says_where() {
        let message = reformat("{\"a\":}", Layout::Pretty).expect_err("invalid");
        assert!(message.contains("line 1"), "{message}");
        assert!(reformat("{} x", Layout::Pretty).is_err());
        assert!(reformat("{'a':1}", Layout::Pretty).is_err());
    }

    #[test]
    fn a_typed_document_is_formatted_without_a_keyword() {
        let answers = ask(r#"{"a":1}"#);
        assert_eq!(answers[0].detail, "Formatted");
        assert_eq!(answers[0].text, "{\n  \"a\": 1\n}");
        // Already minified: nothing to offer but the formatted one.
        assert_eq!(answers.len(), 1);
        assert_eq!(ask("json { \"a\" : 1 }")[1].text, r#"{"a":1}"#);
        // A broken one is left alone unless JSON was asked for.
        assert!(ask("{not json").is_empty());
        assert_eq!(ask("json {not json")[0].detail, "Not valid JSON");
    }

    #[test]
    fn the_selection_is_formatted_when_nothing_is_typed() {
        let answers = ask_with("json", Some("[1,2]"), false);
        assert_eq!(answers[0].detail, "Formatted · selection");
        assert!(answers[0].text.contains("\n  1,"));
    }
}
