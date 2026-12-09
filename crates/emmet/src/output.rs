//! What an expansion writes: text with the places to type in it.

use std::fmt::Write as _;

/// One piece of an expansion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    /// Text that is inserted as it is.
    Text(String),
    /// A place to type, holding `default` until something is typed.
    Stop(String),
}

/// The text an abbreviation expands to, with the places to type in it. Lines are
/// separated by `\n` and nested ones indented with `\t`, which the editor turns into
/// the indentation of the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    pieces: Vec<Piece>,
}

impl Output {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Appends `text`, joining it to the text before it.
    pub(crate) fn text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.pieces.last_mut() {
            Some(Piece::Text(last)) => last.push_str(text),
            _ => self.pieces.push(Piece::Text(text.to_owned())),
        }
    }

    /// Appends a place to type.
    pub(crate) fn stop(&mut self, default: &str) {
        self.pieces.push(Piece::Stop(default.to_owned()));
    }

    /// The pieces, in order.
    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// How many places there are to type in.
    pub fn stops(&self) -> usize {
        self.pieces
            .iter()
            .filter(|piece| matches!(piece, Piece::Stop(_)))
            .count()
    }

    /// The text with its places to type written as a snippet: `${1:default}`, numbered in the
    /// order they are in, and `$0` after the last of the text when there are any, so that Tab
    /// leaves the expansion after the last one.
    pub fn snippet(&self) -> String {
        let mut written = String::new();
        let mut number = 0;
        for piece in &self.pieces {
            match piece {
                Piece::Text(text) => escape(text, &mut written),
                Piece::Stop(default) => {
                    number += 1;
                    if default.is_empty() {
                        let _ = write!(written, "${{{number}}}");
                    } else {
                        let _ = write!(written, "${{{number}:");
                        escape(default, &mut written);
                        written.push('}');
                    }
                }
            }
        }
        if number > 0 {
            written.push_str("$0");
        }
        written
    }

    /// The text as it reads once the places to type hold their defaults.
    pub fn plain(&self) -> String {
        self.pieces
            .iter()
            .map(|piece| match piece {
                Piece::Text(text) | Piece::Stop(text) => text.as_str(),
            })
            .collect()
    }
}

/// Writes `text` into a snippet, with the characters that a snippet reads as its own escaped.
fn escape(text: &str, into: &mut String) {
    for c in text.chars() {
        if matches!(c, '$' | '}' | '\\') {
            into.push('\\');
        }
        into.push(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_are_numbered_in_order_and_end_with_zero() {
        let mut output = Output::new();
        output.text("<a href=\"");
        output.stop("");
        output.text("\">");
        output.stop("link");
        output.text("</a>");
        assert_eq!(output.snippet(), "<a href=\"${1}\">${2:link}</a>$0");
        assert_eq!(output.plain(), "<a href=\"\">link</a>");
        assert_eq!(output.stops(), 2);
    }

    #[test]
    fn text_without_stops_has_no_end_stop() {
        let mut output = Output::new();
        output.text("<br>");
        assert_eq!(output.snippet(), "<br>");
    }

    #[test]
    fn what_a_snippet_reads_as_its_own_is_escaped() {
        let mut output = Output::new();
        output.text("cost: $5 {x} \\");
        output.stop("a}b");
        assert_eq!(output.snippet(), "cost: \\$5 {x\\} \\\\${1:a\\}b}$0");
    }
}
