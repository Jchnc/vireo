//! Markdown parsed into a small owned document model that the preview draws.
//!
//! GitHub-flavoured Markdown is read with `comrak` and flattened: inline
//! formatting becomes plain text plus styled byte ranges, so the preview can
//! lay text out without walking a syntax tree.
//!
//! Footnote references are written as `[n]`, numbered by first reference.
//! The definitions follow the last block as a [`Block::Rule`] and an ordered
//! [`Block::List`] with one item per footnote, in that numbering.

mod convert;

use std::borrow::Cow;
use std::ops::Range;

use comrak::{Arena, Options};

/// Parses `text` as GitHub-flavoured Markdown: tables, strikethrough, task
/// lists, autolinks, footnotes and alerts. YAML (`---`) and TOML (`+++`) front
/// matter at the very start is skipped. Any input is accepted.
pub fn parse(text: &str) -> Document {
    let source = blank_toml_front_matter(text);
    let arena = Arena::new();
    let root = comrak::parse_document(&arena, &source, &options());
    Document {
        blocks: convert::document(root),
    }
}

fn options() -> Options<'static> {
    let mut options = Options::default();
    options.extension.table = true;
    options.extension.strikethrough = true;
    options.extension.tasklist = true;
    options.extension.autolink = true;
    options.extension.footnotes = true;
    options.extension.alerts = true;
    options.extension.front_matter_delimiter = Some("---".to_owned());
    options
}

/// comrak only knows one front matter delimiter, so a `+++` block is replaced
/// by empty lines; that keeps every later line number unchanged.
fn blank_toml_front_matter(text: &str) -> Cow<'_, str> {
    fn body(line: &str) -> &str {
        line.trim_end_matches(['\r', '\n'])
    }
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next().filter(|l| body(l).trim_end() == "+++") else {
        return Cow::Borrowed(text);
    };
    let mut offset = first.len();
    let mut blanked = first[body(first).len()..].to_owned();
    for line in lines {
        offset += line.len();
        blanked.push_str(&line[body(line).len()..]);
        if body(line).trim_end() == "+++" {
            blanked.push_str(&text[offset..]);
            return Cow::Owned(blanked);
        }
    }
    // Never closed, so it is ordinary text.
    Cow::Borrowed(text)
}

/// A parsed Markdown document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Document {
    /// Top-level blocks in source order.
    pub blocks: Vec<Block>,
}

impl Document {
    /// Index of the last top-level block that starts at or before the
    /// zero-based source `line`, or `None` when `line` precedes every block.
    pub fn block_index_at_line(&self, line: usize) -> Option<usize> {
        // Block lines never decrease, so the answer is a binary search.
        self.blocks
            .partition_point(|block| block.line() <= line)
            .checked_sub(1)
    }

    /// The text of the document without formatting, one line per block or
    /// table row (cells separated by tabs); rules contribute nothing.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for block in &self.blocks {
            block.write_plain_text(&mut out);
        }
        out.pop();
        out
    }
}

/// One block of a document. `line` is the zero-based source line where the
/// block starts, for keeping the preview in step with the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// A heading of `level` 1 to 6.
    Heading {
        level: u8,
        content: Inline,
        line: usize,
    },
    /// A paragraph.
    Paragraph { content: Inline, line: usize },
    /// A fenced or indented code block; `language` is the info string's
    /// first word.
    Code {
        language: Option<String>,
        code: String,
        line: usize,
    },
    /// A block quote. `alert` is the GitHub alert kind (`note`, `tip`,
    /// `important`, `warning`, `caution`) when the quote is one.
    Quote {
        alert: Option<String>,
        blocks: Vec<Block>,
        line: usize,
    },
    /// A bullet list (`start` is `None`) or an ordered list from `start`.
    List {
        start: Option<u64>,
        items: Vec<ListItem>,
        line: usize,
    },
    /// A table with one alignment per column.
    Table {
        alignments: Vec<Align>,
        header: Vec<Inline>,
        rows: Vec<Vec<Inline>>,
        line: usize,
    },
    /// A thematic break.
    Rule { line: usize },
    /// Raw HTML, shown as source.
    Html { html: String, line: usize },
    /// An image alone in its paragraph.
    Image {
        url: String,
        alt: String,
        line: usize,
    },
}

impl Block {
    /// The zero-based source line where the block starts.
    pub fn line(&self) -> usize {
        match self {
            Block::Heading { line, .. }
            | Block::Paragraph { line, .. }
            | Block::Code { line, .. }
            | Block::Quote { line, .. }
            | Block::List { line, .. }
            | Block::Table { line, .. }
            | Block::Rule { line }
            | Block::Html { line, .. }
            | Block::Image { line, .. } => *line,
        }
    }

    /// Appends the block's text, each line ending in `\n`.
    fn write_plain_text(&self, out: &mut String) {
        fn line(out: &mut String, text: &str) {
            out.push_str(text);
            out.push('\n');
        }
        match self {
            Block::Heading { content, .. } | Block::Paragraph { content, .. } => {
                line(out, &content.text);
            }
            Block::Code { code: text, .. }
            | Block::Html { html: text, .. }
            | Block::Image { alt: text, .. } => line(out, text),
            Block::Table { header, rows, .. } => {
                for row in std::iter::once(header).chain(rows) {
                    let cells: Vec<&str> = row.iter().map(|cell| cell.text.as_str()).collect();
                    line(out, &cells.join("\t"));
                }
            }
            Block::Quote { blocks, .. } => {
                for block in blocks {
                    block.write_plain_text(out);
                }
            }
            Block::List { items, .. } => {
                for block in items.iter().flat_map(|item| &item.blocks) {
                    block.write_plain_text(out);
                }
            }
            Block::Rule { .. } => {}
        }
    }
}

/// One item of a [`Block::List`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    /// `Some(checked)` for task list items.
    pub task: Option<bool>,
    /// The item's content; a tight item still holds its text as a paragraph.
    pub blocks: Vec<Block>,
    /// Zero-based source line where the item starts.
    pub line: usize,
}

/// Column alignment of a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// No alignment given.
    None,
    /// Left aligned (`:---`).
    Left,
    /// Centered (`:---:`).
    Center,
    /// Right aligned (`---:`).
    Right,
}

/// Inline content as plain text plus styled ranges. Hard line breaks are
/// `\n` in `text`; soft breaks are spaces.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inline {
    /// The visible text.
    pub text: String,
    /// Disjoint, sorted byte ranges of `text` with their combined style.
    pub spans: Vec<Span>,
}

/// A styled range of [`Inline::text`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// Byte range into [`Inline::text`], never empty.
    pub range: Range<usize>,
    /// The formatting; never the default style, which has no span.
    pub style: Style,
}

/// Inline formatting; several can apply at once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent flags that combine freely"
)]
pub struct Style {
    /// Strong emphasis.
    pub bold: bool,
    /// Emphasis.
    pub italic: bool,
    /// Struck through.
    pub strikethrough: bool,
    /// Inline code.
    pub code: bool,
    /// Target of a link.
    pub link: Option<String>,
}

#[cfg(test)]
mod tests;
