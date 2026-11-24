//! Finding the values of a dotenv file, which editors hide while the file is
//! only being read.
//!
//! The scan follows the dotenv format closely enough to know where a value
//! stops: an unquoted one ends at the line end or at ` #`; a quoted one, which
//! may run over several lines such as a private key does, ends at its closing
//! quote. Text the scan cannot place is treated as secret rather than shown,
//! so a quote that is never closed hides the rest of the file. A line that
//! comments out an assignment keeps its value hidden too.

use std::ops::Range;

/// A value, or the part of one that is on one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Secret {
    /// Line the part is on, counted from 0.
    pub line: usize,
    /// Byte columns of the part in its line. For a quoted value these are the
    /// columns between the quotes, so the quotes stay readable.
    pub columns: Range<usize>,
}

/// The values of the dotenv text made of `lines`, with their line ends
/// optionally still on, ordered by line. Lines without a value, such as
/// comments and `KEY=`, give nothing.
pub fn secrets<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<Secret> {
    let mut found = Vec::new();
    // The quote of the value that is still open.
    let mut open: Option<char> = None;
    for (line, text) in lines.into_iter().enumerate() {
        let text = text.trim_end_matches(['\n', '\r']);
        let (columns, still_open) = match open {
            Some(quote) => continued(text, quote),
            None => assignment(text),
        };
        if let Some(columns) = columns.filter(|columns| !columns.is_empty()) {
            found.push(Secret { line, columns });
        }
        open = still_open;
    }
    found
}

/// The value of a line that starts a new assignment, and the quote that is
/// still open at the end of the line. A commented-out assignment still holds
/// the value it held, so it counts, but its quotes do not run on.
fn assignment(text: &str) -> (Option<Range<usize>>, Option<char>) {
    let indent = text.len() - text.trim_start().len();
    let Some(comment) = text[indent..].strip_prefix('#') else {
        return value_after(text, indent);
    };
    let start = text.len() - comment.trim_start().len();
    if !names_a_variable(&text[start..]) {
        return (None, None);
    }
    (value_after(text, start).0, None)
}

/// Whether `text` begins with `KEY=`, which tells a commented-out assignment
/// from a sentence.
fn names_a_variable(text: &str) -> bool {
    let Some((key, _)) = text.split_once('=') else {
        return false;
    };
    let key = key.trim_end();
    let key = key.strip_prefix("export ").unwrap_or(key).trim_start();
    !key.is_empty()
        && key
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '.' | '-'))
}

/// The value of the assignment that starts at byte `from` of `text`.
fn value_after(text: &str, from: usize) -> (Option<Range<usize>>, Option<char>) {
    let body = &text[from..];
    if body.is_empty() {
        return (None, None);
    }
    let after_export = body
        .strip_prefix("export")
        .filter(|rest| rest.starts_with([' ', '\t']))
        .map_or(0, |rest| body.len() - rest.trim_start().len());
    let Some(equals) = body[after_export..].find('=') else {
        return (None, None);
    };
    if body[after_export..after_export + equals].trim().is_empty() {
        return (None, None);
    }
    let after_equals = after_export + equals + 1;
    let value = &body[after_equals..];
    let start = from + after_equals + (value.len() - value.trim_start().len());
    let value = value.trim_start();
    match value.chars().next() {
        None => (None, None),
        Some(quote @ ('"' | '\'' | '`')) => {
            // Past the opening quote, which stays visible.
            let inner = start + 1;
            let (columns, open) = continued(&text[inner..], quote);
            (
                columns.map(|columns| inner + columns.start..inner + columns.end),
                open,
            )
        }
        Some(_) => {
            let end = [" #", "\t#"]
                .iter()
                .filter_map(|comment| value.find(comment))
                .min()
                .unwrap_or(value.len());
            (Some(start..start + value[..end].trim_end().len()), None)
        }
    }
}

/// The part of `text` inside a quoted value that is open at its start, and
/// whether it is still open at its end. Double quotes honor backslashes.
fn continued(text: &str, quote: char) -> (Option<Range<usize>>, Option<char>) {
    let mut escaped = false;
    for (at, ch) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' && quote == '"' {
            escaped = true;
        } else if ch == quote {
            return (Some(0..at), None);
        }
    }
    (Some(0..text.len()), Some(quote))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(line, text of the secret part)` of each secret in `text`.
    fn hidden(text: &str) -> Vec<(usize, &str)> {
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        secrets(lines.iter().copied())
            .into_iter()
            .map(|secret| (secret.line, &lines[secret.line][secret.columns]))
            .collect()
    }

    #[test]
    fn plain_values_are_found() {
        assert_eq!(
            hidden("A=1\nB = two words\nexport C=\"x\"\n"),
            [(0, "1"), (1, "two words"), (2, "x")]
        );
    }

    #[test]
    fn comments_blank_lines_and_empty_values_hide_nothing() {
        assert_eq!(
            hidden("# a note\n\n   \nB=\nC=   \nNOEQUALS\n=orphan\n# see x?a=b\n# note: a=b\n"),
            []
        );
    }

    #[test]
    fn a_commented_out_assignment_keeps_its_value_hidden() {
        assert_eq!(
            hidden("# OLD_KEY=abc\n#TOKEN = \"x y\"\n  # export P=1 # c\n# Sentence with = sign\n"),
            [(0, "abc"), (1, "x y"), (2, "1")]
        );
        // A quote in a comment does not run on into the lines below.
        assert_eq!(hidden("# A=\"open\nB\n"), [(0, "open")]);
    }

    #[test]
    fn an_unquoted_value_ends_at_a_comment() {
        assert_eq!(
            hidden("A=abc # note\nB=abc\t#note\nC=abc#kept\n"),
            [(0, "abc"), (1, "abc"), (2, "abc#kept")]
        );
    }

    #[test]
    fn trailing_space_and_line_ends_are_not_hidden() {
        assert_eq!(hidden("A=abc  \r\nB=d\r\n"), [(0, "abc"), (1, "d")]);
    }

    #[test]
    fn quotes_stay_visible_and_text_after_them_too() {
        assert_eq!(
            hidden("A=\"a b\" # c\nB='x=y'\nC=`z`\nD=\"\"\n"),
            [(0, "a b"), (1, "x=y"), (2, "z")]
        );
    }

    #[test]
    fn double_quotes_honor_escapes_and_single_quotes_do_not() {
        assert_eq!(
            hidden("A=\"a\\\"b\" rest\nB='a\\' rest\n"),
            [(0, "a\\\"b"), (1, "a\\")]
        );
    }

    #[test]
    fn a_quoted_value_runs_over_lines() {
        let found = secrets(
            "KEY=\"-----BEGIN-----\nMIIE\n\n-----END-----\"\nNEXT=1\n".split_inclusive('\n'),
        );
        let parts: Vec<_> = found.iter().map(|s| (s.line, s.columns.clone())).collect();
        // The empty line holds nothing to hide.
        assert_eq!(parts, [(0, 5..20), (1, 0..4), (3, 0..13), (4, 5..6)]);
    }

    #[test]
    fn an_unclosed_quote_hides_the_rest() {
        assert_eq!(
            hidden("A=\"open\nB=1\n# not a comment here\n"),
            [(0, "open"), (1, "B=1"), (2, "# not a comment here")]
        );
    }

    #[test]
    fn multibyte_text_keeps_columns_on_boundaries() {
        assert_eq!(hidden("é=ü ö\nB=\"ñ\"\n"), [(0, "ü ö"), (1, "ñ")]);
    }
}
