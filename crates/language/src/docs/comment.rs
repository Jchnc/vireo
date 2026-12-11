//! Doc comments as Markdown: the markers taken off, `JSDoc` tags and links
//! rewritten the way language servers show them.

use std::fmt::Write as _;

/// Scheme of the links made for `{@link Foo}` and ``[`Foo`]``: the rest is
/// the byte offset of the name in the text, which a go to definition can
/// start from.
pub const SYMBOL_LINK: &str = "symbol:";

/// How a language writes its doc comments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    /// `///` and `/** */`, in Markdown.
    Rust,
    /// `/** */` with `@tags` and `{@link}`, as `JSDoc` and Javadoc write them.
    JsDoc,
    /// Runs of `#` lines, and docstrings in Python.
    Hash,
    /// Runs of `//` lines and `/* */` blocks.
    Slashes,
    /// Runs of `--` lines.
    Dashes,
}

impl Style {
    pub(crate) fn of(language: &str) -> Option<Self> {
        match language {
            "Rust" => Some(Self::Rust),
            "JavaScript" | "TypeScript" | "TSX" | "Java" | "Kotlin" => Some(Self::JsDoc),
            "Python" | "Bash" => Some(Self::Hash),
            "Go" | "C" | "C++" => Some(Self::Slashes),
            "Lua" | "Luau" => Some(Self::Dashes),
            _ => None,
        }
    }

    /// Whether `@param`-like tags are written in this style's comments.
    fn has_tags(self) -> bool {
        matches!(self, Self::JsDoc | Self::Slashes)
    }
}

/// One line of a comment with its markers removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub text: String,
    /// Where `text` starts in the document.
    pub offset: usize,
}

/// The lines of the comment `text`, which starts at `start` in the document;
/// `None` when it is not a doc comment of `style`.
pub(crate) fn lines(style: Style, text: &str, start: usize) -> Option<Vec<Line>> {
    let text = text.trim_end_matches(['\n', '\r']);
    if text.starts_with("/*") {
        return block(style, text, start);
    }
    let marker = line_marker(style, text)?;
    let rest = &text[marker..];
    let space = usize::from(rest.starts_with(' '));
    Some(vec![Line {
        text: rest[space..].trim_end().to_owned(),
        offset: start + marker + space,
    }])
}

/// Length of what opens a doc comment line, if `text` is one.
fn line_marker(style: Style, text: &str) -> Option<usize> {
    match style {
        Style::Rust => (text.starts_with("///") && !text.starts_with("////")).then_some(3),
        Style::Slashes => {
            let slashes = text.bytes().take_while(|b| *b == b'/').count();
            // `//go:generate` and the like are for tools.
            let directive = text[slashes..].split_once(':').is_some_and(|(name, _)| {
                !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase())
            });
            ((2..=3).contains(&slashes) && !text.starts_with("//!") && !directive)
                .then_some(slashes)
        }
        Style::Hash => (text.starts_with('#') && !text.starts_with("#!"))
            .then(|| text.bytes().take_while(|b| *b == b'#').count()),
        Style::Dashes => (text.starts_with("--") && !text.starts_with("--[["))
            .then(|| text.bytes().take_while(|b| *b == b'-').count().min(3)),
        Style::JsDoc => None,
    }
}

fn block(style: Style, text: &str, start: usize) -> Option<Vec<Line>> {
    let doc = text.starts_with("/**") && !text.starts_with("/**/") && !text.starts_with("/***");
    let open = match style {
        Style::JsDoc | Style::Rust if doc => 3,
        Style::Slashes if doc || text.starts_with("/*!") => 3,
        Style::Slashes => 2,
        _ => return None,
    };
    let end = if text.ends_with("*/") && text.len() >= open + 2 {
        text.len() - 2
    } else {
        text.len()
    };
    let mut out = Vec::new();
    let mut at = open;
    for raw in text.get(open..end)?.split_inclusive('\n') {
        let lead = raw.len() - raw.trim_start().len();
        let mut line = &raw[lead..];
        let mut skipped = lead;
        // Each line of a block comment may start with its own `*`.
        if let Some(after) = line.strip_prefix('*') {
            let space = usize::from(after.starts_with(' '));
            skipped += 1 + space;
            line = &after[space..];
        }
        out.push(Line {
            text: line.trim_end().to_owned(),
            offset: start + at + skipped,
        });
        at += raw.len();
    }
    Some(out)
}

/// The Markdown for the lines of a doc comment. `fence` names the language
/// of code in `@example` tags.
pub(crate) fn markdown(style: Style, lines: &[Line], fence: &str) -> String {
    let mut out = String::new();
    let mut fenced = false;
    let mut example = false;
    for line in lines {
        let trimmed = line.text.trim_start();
        if trimmed.starts_with("```") {
            fenced = !fenced;
            push_line(&mut out, &line.text);
            continue;
        }
        if fenced {
            push_line(&mut out, &line.text);
            continue;
        }
        let rewritten = rewrite_links(style, &line.text, line.offset);
        let tag = style.has_tags().then(|| split_tag(&rewritten)).flatten();
        if let Some((tag, rest)) = tag {
            if std::mem::take(&mut example) {
                push_line(&mut out, "```");
            }
            separate(&mut out);
            push_line(&mut out, &format_tag(tag, rest));
            if tag == "example" {
                // The example's code follows on the lines after the tag.
                example = true;
                separate(&mut out);
                push_line(&mut out, &format!("```{fence}"));
            }
        } else {
            push_line(&mut out, &rewritten);
        }
    }
    if example {
        push_line(&mut out, "```");
    }
    out.trim().to_owned()
}

fn push_line(out: &mut String, line: &str) {
    out.push_str(line);
    out.push('\n');
}

/// Starts a new paragraph.
fn separate(out: &mut String) {
    if !out.is_empty() && !out.ends_with("\n\n") {
        out.push('\n');
    }
}

/// `@tag rest`, when `line` is one.
fn split_tag(line: &str) -> Option<(&str, &str)> {
    let body = line.trim_start().strip_prefix('@')?;
    let end = body
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(body.len());
    let (tag, rest) = body.split_at(end);
    (!tag.is_empty() && (rest.is_empty() || rest.starts_with(char::is_whitespace)))
        .then_some((tag, rest.trim()))
}

/// A tag the way language servers show it: `*@param* `name` — what it is`.
fn format_tag(tag: &str, rest: &str) -> String {
    let (kind, rest) = match tag {
        "return" => ("returns", rest),
        other => (other, rest),
    };
    let (typed, rest) = split_braced(rest);
    match kind {
        "param" | "arg" | "argument" | "typeparam" | "template" | "prop" | "property" => {
            let (name, what) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let name = name.trim_matches(['[', ']']);
            let name = name.split('=').next().unwrap_or(name);
            describe(kind, Some(name).filter(|name| !name.is_empty()), what)
        }
        _ => describe(kind, typed, rest),
    }
}

/// `*@tag* `subject` — what`, leaving out what is empty.
fn describe(tag: &str, subject: Option<&str>, what: &str) -> String {
    let what = what.trim().trim_start_matches('-').trim_start();
    let mut out = format!("*@{tag}*");
    if let Some(subject) = subject {
        let _ = write!(out, " `{subject}`");
        if !what.is_empty() {
            out.push_str(" \u{2014}");
        }
    }
    if !what.is_empty() {
        out.push(' ');
        out.push_str(what);
    }
    out
}

/// A leading `{type}` and what follows it.
fn split_braced(text: &str) -> (Option<&str>, &str) {
    let Some(inner) = text.strip_prefix('{') else {
        return (None, text);
    };
    let mut depth = 1_usize;
    for (at, c) in inner.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return (Some(inner[..at].trim()), inner[at + 1..].trim_start());
                }
            }
            _ => {}
        }
    }
    (None, text)
}

/// `{@link Foo}` and ``[`Foo`]`` as links that go to the symbol. `offset` is
/// where `line` starts in the document.
fn rewrite_links(style: Style, line: &str, offset: usize) -> String {
    match style {
        Style::JsDoc | Style::Slashes if line.contains("{@link") => inline_links(line, offset),
        Style::Rust if line.contains("[`") => reference_links(line, offset),
        _ => line.to_owned(),
    }
}

fn inline_links(line: &str, offset: usize) -> String {
    let mut out = String::with_capacity(line.len() + 16);
    let mut at = 0;
    while let Some(open) = line[at..].find("{@link").map(|found| found + at) {
        let after = open + "{@link".len();
        // `{@linkcode Foo}` and `{@linkplain Foo}` are the same to us.
        let kind_end = line[after..]
            .find(|c: char| !c.is_ascii_alphabetic())
            .map_or(line.len(), |found| found + after);
        let Some(close) = line[kind_end..].find('}').map(|found| found + kind_end) else {
            break;
        };
        out.push_str(&line[at..open]);
        let inner = &line[kind_end..close];
        let lead = inner.len() - inner.trim_start().len();
        let target_len = inner[lead..]
            .find(|c: char| c.is_whitespace() || c == '|')
            .unwrap_or(inner.len() - lead);
        let target = &inner[lead..lead + target_len];
        let label = inner[lead + target_len..]
            .trim_start_matches(|c: char| c.is_whitespace() || c == '|')
            .trim();
        if target.is_empty() {
            out.push_str(&line[open..=close]);
        } else if target.contains("://") {
            let _ = write!(out, "[{}]({target})", or(label, target));
        } else {
            let name_at = offset + kind_end + lead;
            let _ = write!(out, "[`{}`]({SYMBOL_LINK}{name_at})", or(label, target));
        }
        at = close + 1;
    }
    out.push_str(&line[at..]);
    out
}

fn or<'a>(label: &'a str, fallback: &'a str) -> &'a str {
    if label.is_empty() { fallback } else { label }
}

fn reference_links(line: &str, offset: usize) -> String {
    let mut out = String::with_capacity(line.len() + 16);
    let mut at = 0;
    // The first "`]" from the last place one was looked for, `Some(None)` when there is none
    // left: the next "[`" has the same closing as the one before unless it is past it, so a line
    // of many openings is not searched to its end for each.
    let mut closing: Option<Option<usize>> = None;
    while let Some(open) = line[at..].find("[`").map(|found| found + at) {
        let name_start = open + 2;
        let found = match closing {
            Some(None) => None,
            Some(Some(close)) if close >= name_start => Some(close),
            _ => line[name_start..]
                .find("`]")
                .map(|found| found + name_start),
        };
        closing = Some(found);
        let close = found.filter(|close| *close > name_start);
        // A target or a label for one follows real links.
        let reference = close.filter(|close| !line[close + 2..].starts_with(['(', '[', ':']));
        let Some(close) = reference else {
            out.push_str(&line[at..name_start]);
            at = name_start;
            continue;
        };
        out.push_str(&line[at..open]);
        let _ = write!(
            out,
            "[`{}`]({SYMBOL_LINK}{})",
            &line[name_start..close],
            offset + name_start
        );
        at = close + 2;
    }
    out.push_str(&line[at..]);
    out
}

/// The text of a Python string literal used as a docstring, unquoted and
/// with the indentation of its continuation lines removed.
pub(crate) fn docstring(literal: &str) -> Option<String> {
    let body = literal.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let quote = if body.starts_with("\"\"\"") || body.starts_with("'''") {
        3
    } else if body.starts_with(['"', '\'']) {
        1
    } else {
        return None;
    };
    let inner = body.get(quote..body.len().checked_sub(quote)?)?;
    let mut lines = inner.lines();
    let first = lines.next().unwrap_or_default().trim();
    let rest: Vec<&str> = lines.collect();
    let indent = rest
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut out = first.to_owned();
    for line in rest {
        out.push('\n');
        out.push_str(line.get(indent..).unwrap_or("").trim_end());
    }
    Some(out.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(style: Style, comment: &str) -> String {
        let lines = lines(style, comment, 0).expect("a doc comment");
        markdown(style, &lines, "ts")
    }

    #[test]
    fn rust_line_docs_lose_their_markers() {
        assert_eq!(text(Style::Rust, "///   Indented code"), "Indented code");
        let line = &lines(Style::Rust, "/// Text", 10).expect("doc")[0];
        assert_eq!((line.text.as_str(), line.offset), ("Text", 14));
        assert!(lines(Style::Rust, "// not docs", 0).is_none());
        assert!(lines(Style::Rust, "//// not docs", 0).is_none());
        assert!(lines(Style::Rust, "//! inner", 0).is_none());
        assert!(lines(Style::Rust, "/* plain */", 0).is_none());
    }

    #[test]
    fn jsdoc_blocks_lose_their_stars() {
        let comment = "/**\n * A request's address.\n *\n * - one\n * - two\n */";
        assert_eq!(
            text(Style::JsDoc, comment),
            "A request's address.\n\n- one\n- two"
        );
        assert_eq!(text(Style::JsDoc, "/** Short. */"), "Short.");
        assert!(lines(Style::JsDoc, "/* plain */", 0).is_none());
        assert!(lines(Style::JsDoc, "/**/", 0).is_none());
        assert!(lines(Style::JsDoc, "// line", 0).is_none());
    }

    #[test]
    fn offsets_point_into_the_document() {
        let comment = "/**\n * See {@link Foo}.\n */";
        let found = lines(Style::JsDoc, comment, 100).expect("doc");
        let see = found
            .iter()
            .find(|l| l.text.starts_with("See"))
            .expect("line");
        assert_eq!(see.offset, 100 + comment.find("See").expect("see"));
    }

    #[test]
    fn jsdoc_tags_read_like_a_language_server_shows_them() {
        let comment = "/**\n * Adds.\n * @param {number} a - the first\n * @param [b=2] the second\n * @returns the sum\n * @deprecated use plus\n */";
        assert_eq!(
            text(Style::JsDoc, comment),
            "Adds.\n\n*@param* `a` \u{2014} the first\n\n*@param* `b` \u{2014} the second\n\n*@returns* the sum\n\n*@deprecated* use plus"
        );
        assert_eq!(
            text(Style::JsDoc, "/** @throws {Error} when empty */"),
            "*@throws* `Error` \u{2014} when empty"
        );
        assert_eq!(text(Style::JsDoc, "/** @param x */"), "*@param* `x`");
    }

    #[test]
    fn examples_become_code_blocks() {
        let comment = "/**\n * @example\n * add(1, 2)\n * @returns 3\n */";
        assert_eq!(
            text(Style::JsDoc, comment),
            "*@example*\n\n```ts\nadd(1, 2)\n```\n\n*@returns* 3"
        );
        let comment = "/**\n * @example\n * add(1, 2)\n */";
        assert!(text(Style::JsDoc, comment).ends_with("```"));
    }

    #[test]
    fn fenced_code_is_left_alone() {
        let comment = "/**\n * ```ts\n * @not a tag {@link X}\n * ```\n */";
        assert_eq!(
            text(Style::JsDoc, comment),
            "```ts\n@not a tag {@link X}\n```"
        );
    }

    #[test]
    fn jsdoc_links_point_at_the_symbol() {
        let comment = "/** See {@link Foo} and {@link Bar|the bar} or {@link https://x.y docs}. */";
        let found = lines(Style::JsDoc, comment, 0).expect("doc");
        let foo = found[0].offset + found[0].text.find("Foo").expect("foo");
        let bar = found[0].offset + found[0].text.find("Bar").expect("bar");
        assert_eq!(
            markdown(Style::JsDoc, &found, "ts"),
            format!(
                "See [`Foo`](symbol:{foo}) and [`the bar`](symbol:{bar}) or [docs](https://x.y)."
            )
        );
        // An unfinished link stays as it was written.
        assert_eq!(text(Style::JsDoc, "/** {@link Foo */"), "{@link Foo");
    }

    #[test]
    fn rust_references_become_links_to_the_symbol() {
        let found = lines(
            Style::Rust,
            "/// Like [`Vec::push`] but [`x`](y) and [`z`][w].",
            0,
        )
        .expect("doc");
        let at = found[0].offset + found[0].text.find("Vec").expect("vec");
        assert_eq!(
            markdown(Style::Rust, &found, "rust"),
            format!("Like [`Vec::push`](symbol:{at}) but [`x`](y) and [`z`][w].")
        );
    }

    #[test]
    fn a_line_of_many_openings_is_read_in_one_pass() {
        // Each "[`" went looking for a "`]" to the end of the line.
        let comment = format!("/// {}", "[`".repeat(200_000));
        let found = lines(Style::Rust, &comment, 0).expect("doc");
        assert_eq!(markdown(Style::Rust, &found, "rust").len(), 400_000);
        let comment = format!("/// {}`](x)", "[`".repeat(200_000));
        let found = lines(Style::Rust, &comment, 0).expect("doc");
        assert_eq!(markdown(Style::Rust, &found, "rust").len(), 400_005);
    }

    #[test]
    fn hash_and_dash_runs_lose_their_markers() {
        assert_eq!(text(Style::Hash, "# Adds."), "Adds.");
        assert_eq!(text(Style::Hash, "## Heading"), "Heading");
        assert!(lines(Style::Hash, "#!/bin/sh", 0).is_none());
        assert_eq!(text(Style::Dashes, "--- Adds."), "Adds.");
        assert_eq!(text(Style::Dashes, "-- Adds."), "Adds.");
        assert!(lines(Style::Dashes, "--[[ block ]]", 0).is_none());
    }

    #[test]
    fn slash_comments_skip_directives() {
        assert_eq!(text(Style::Slashes, "// Adds."), "Adds.");
        assert_eq!(text(Style::Slashes, "/// Adds."), "Adds.");
        assert_eq!(text(Style::Slashes, "/* Adds. */"), "Adds.");
        assert!(lines(Style::Slashes, "//go:generate stringer", 0).is_none());
        assert!(lines(Style::Slashes, "//nolint:errcheck", 0).is_none());
        assert_eq!(
            text(Style::Slashes, "// Note: this works"),
            "Note: this works"
        );
    }

    #[test]
    fn docstrings_are_unquoted_and_dedented() {
        let literal = "\"\"\"Adds two numbers.\n\n    Args:\n        a: first\n    \"\"\"";
        assert_eq!(
            docstring(literal).as_deref(),
            Some("Adds two numbers.\n\nArgs:\n    a: first")
        );
        assert_eq!(docstring("r'raw'").as_deref(), Some("raw"));
        assert_eq!(docstring("'''  one  '''").as_deref(), Some("one"));
        assert_eq!(docstring("f(x)"), None);
    }
}
