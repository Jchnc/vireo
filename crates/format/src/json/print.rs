use std::ops::Range;

use super::parse::{Comment, Document, Entry, Item, List, Node, items};
use crate::text::{columns, line_indent, move_block};
use crate::{Options, TrailingCommas};

pub fn print(text: &str, document: &Document, commas: bool, options: &Options) -> String {
    let mut printer = Printer {
        text,
        options,
        commas,
        unit: options.indent_unit(),
        out: String::with_capacity(text.len() + text.len() / 8),
    };
    printer.document(document);
    printer.out
}

/// A list written on one line, with the columns it takes counted as it is written: measuring the
/// whole line again after each item takes time that grows with the square of its length.
struct Flat {
    text: String,
    width: usize,
    tab_width: usize,
}

impl Flat {
    fn new(tab_width: usize) -> Self {
        Self {
            text: String::new(),
            width: 0,
            tab_width,
        }
    }

    fn push_str(&mut self, text: &str) {
        self.width += columns(text, self.tab_width);
        self.text.push_str(text);
    }

    fn push(&mut self, ch: char) {
        self.push_str(ch.encode_utf8(&mut [0; 4]));
    }
}

struct Printer<'a> {
    text: &'a str,
    options: &'a Options,
    commas: bool,
    unit: String,
    out: String,
}

impl Printer<'_> {
    fn document(&mut self, document: &Document) {
        for comment in &document.before {
            self.comment_line(comment, 0);
        }
        if let Some(root) = &document.root {
            if !document.before.is_empty() {
                self.out.push('\n');
            }
            self.node(root, 0, 0);
        }
        let mut line_comment_open = false;
        for comment in &document.after {
            if comment.trailing && !line_comment_open {
                self.out.push(' ');
                let text = self.comment_text(&comment.range, 0);
                self.out.push_str(&text);
                line_comment_open = text.starts_with("//");
            } else {
                // What follows a line comment cannot stay on its line.
                self.comment_line(comment, 0);
                line_comment_open = false;
            }
        }
        if !self.out.is_empty() {
            self.out.push('\n');
        }
    }

    /// The columns written on the current line.
    fn column(&self) -> usize {
        let line = self.out.rsplit('\n').next().unwrap_or_default();
        columns(line, self.options.tab_width)
    }

    fn indent(&mut self, level: usize) {
        for _ in 0..level {
            self.out.push_str(&self.unit);
        }
    }

    /// Starts a line at `level`, after a blank one when `blank`.
    fn new_line(&mut self, level: usize, blank: bool) {
        if blank {
            self.out.push('\n');
        }
        self.out.push('\n');
        self.indent(level);
    }

    /// A comment on a line of its own, below what is written.
    fn comment_line(&mut self, comment: &Comment, level: usize) {
        if self.out.is_empty() {
            self.indent(level);
        } else {
            self.new_line(level, comment.blank_before);
        }
        let text = self.comment_text(&comment.range, level);
        self.out.push_str(&text);
    }

    /// A comment as it is written at `level`: a block of several lines moves with it.
    fn comment_text(&self, range: &Range<usize>, level: usize) -> String {
        let comment = &self.text[range.clone()];
        if comment.starts_with("//") {
            comment.trim_end().to_owned()
        } else if comment.contains('\n') {
            let written = line_indent(self.text, range.start);
            move_block(comment, written, &self.unit.repeat(level))
        } else {
            comment.to_owned()
        }
    }

    fn node(&mut self, node: &Node, level: usize, reserve: usize) {
        match node {
            Node::Scalar(range) => self.out.push_str(&self.text[range.clone()]),
            Node::Array(list) | Node::Object(list) => {
                let object = matches!(node, Node::Object(_));
                if list.entries.is_empty() {
                    self.out.push_str(if object { "{}" } else { "[]" });
                    return;
                }
                if let Some(only) = self.only_block_comments(list) {
                    let (open, close) = if object { ('{', '}') } else { ('[', ']') };
                    self.out.push(open);
                    self.out.push(' ');
                    self.out.push_str(&only);
                    self.out.push(' ');
                    self.out.push(close);
                    return;
                }
                let budget = self
                    .options
                    .print_width
                    .saturating_sub(self.column() + reserve);
                let mut flat = Flat::new(self.options.tab_width);
                if self.flat(node, &mut flat, budget) {
                    self.out.push_str(&flat.text);
                } else {
                    self.expanded(list, object, level);
                }
            }
        }
    }

    /// The comments of `list` on one line, when it holds nothing but block comments that are.
    fn only_block_comments(&self, list: &List) -> Option<String> {
        let mut comments = Vec::new();
        for entry in &list.entries {
            let Entry::Comment(comment) = entry else {
                return None;
            };
            let text = &self.text[comment.range.clone()];
            if text.starts_with("//") || text.contains('\n') {
                return None;
            }
            comments.push(text);
        }
        Some(comments.join(" "))
    }

    /// Whether `list` may be written on one line: it has no comment between its items and its
    /// author did not spread it out.
    fn may_be_flat(list: &List, object: bool) -> bool {
        if list
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::Comment(_)))
        {
            return false;
        }
        if object {
            return !list.open_break;
        }
        let nested = items(list).any(|item| {
            matches!(&item.value, Node::Array(inner) | Node::Object(inner) if !inner.entries.is_empty())
        });
        !nested || !list.spread
    }

    /// Writes `node` on one line into `out`; false if that is not allowed or longer than
    /// `budget` columns.
    fn flat(&self, node: &Node, out: &mut Flat, budget: usize) -> bool {
        match node {
            Node::Scalar(range) => out.push_str(&self.text[range.clone()]),
            Node::Array(list) | Node::Object(list) => {
                let object = matches!(node, Node::Object(_));
                if !Self::may_be_flat(list, object) {
                    return false;
                }
                if list.entries.is_empty() {
                    out.push_str(if object { "{}" } else { "[]" });
                    return true;
                }
                let spaced = object && self.options.bracket_spacing;
                out.push(if object { '{' } else { '[' });
                if spaced {
                    out.push(' ');
                }
                for (index, item) in items(list).enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    for comment in &item.inline {
                        out.push_str(&self.text[comment.clone()]);
                        out.push(' ');
                    }
                    if let Some(key) = &item.key {
                        out.push_str(&self.text[key.clone()]);
                        out.push_str(": ");
                    }
                    if !self.flat(&item.value, out, budget) {
                        return false;
                    }
                    if out.width > budget {
                        return false;
                    }
                }
                if spaced {
                    out.push(' ');
                }
                out.push(if object { '}' } else { ']' });
            }
        }
        out.width <= budget
    }

    /// Whether a comma follows the last item of `list`, if it is written over several lines.
    fn trailing_comma(&self, list: &List) -> bool {
        self.commas
            && match self.options.trailing_commas {
                TrailingCommas::All | TrailingCommas::Es5 => true,
                TrailingCommas::None => false,
                TrailingCommas::Auto => list.trailing_comma,
            }
    }

    fn expanded(&mut self, list: &List, object: bool, level: usize) {
        self.out.push(if object { '{' } else { '[' });
        let trailing = self.trailing_comma(list);
        let count = items(list).count();
        let mut entries = list.entries.iter().peekable();
        // Comments on the line of the bracket.
        self.trailing_comments(&mut entries, level + 1);
        if !object && self.is_numbers(list) {
            self.numbers(list, level + 1, trailing);
        } else {
            let (mut first, mut seen) = (true, 0);
            while let Some(entry) = entries.next() {
                match entry {
                    Entry::Comment(comment) => {
                        self.new_line(level + 1, comment.blank_before && !first);
                        let text = self.comment_text(&comment.range, level + 1);
                        self.out.push_str(&text);
                    }
                    Entry::Item(item) => {
                        seen += 1;
                        self.new_line(level + 1, item.blank_before && !first);
                        self.item(item, level + 1, seen < count || trailing);
                        self.trailing_comments(&mut entries, level + 1);
                    }
                }
                first = false;
            }
        }
        self.new_line(level, false);
        self.out.push(if object { '}' } else { ']' });
    }

    /// Writes the comments that follow on the line of what was just written.
    fn trailing_comments(&mut self, entries: &mut Entries<'_>, level: usize) {
        let mut line_comment_open = false;
        while let Some(Entry::Comment(comment)) =
            entries.next_if(|entry| matches!(entry, Entry::Comment(comment) if comment.trailing))
        {
            // What follows a line comment cannot stay on its line.
            if line_comment_open {
                self.new_line(level, false);
            } else {
                self.out.push(' ');
            }
            let text = self.comment_text(&comment.range, level);
            self.out.push_str(&text);
            line_comment_open = text.starts_with("//");
        }
    }

    fn item(&mut self, item: &Item, level: usize, comma: bool) {
        for comment in &item.inline {
            self.out.push_str(&self.text[comment.clone()]);
            self.out.push(' ');
        }
        if let Some(key) = &item.key {
            self.out.push_str(&self.text[key.clone()]);
            self.out.push_str(": ");
        }
        self.node(&item.value, level, usize::from(comma));
        if comma {
            self.out.push(',');
        }
    }

    /// Whether `list` is only numbers, which are gathered along the lines.
    fn is_numbers(&self, list: &List) -> bool {
        let numbers = items(list).filter(|item| {
            !item.blank_before
                && item.inline.is_empty()
                && matches!(&item.value, Node::Scalar(range) if !self.text[range.clone()].starts_with(['"', 't', 'f', 'n']))
        });
        list.entries
            .iter()
            .all(|entry| matches!(entry, Entry::Item(_)))
            && numbers.count() == list.entries.len()
            && list.entries.len() > 1
    }

    fn numbers(&mut self, list: &List, level: usize, trailing: bool) {
        let count = list.entries.len();
        let indent = level * self.options.indent_columns();
        let tab = self.options.tab_width;
        // The columns written on the line after its indent.
        let mut used = 0;
        for (index, item) in items(list).enumerate() {
            let Node::Scalar(range) = &item.value else {
                continue;
            };
            let mut piece = self.text[range.clone()].to_owned();
            if index + 1 < count || trailing {
                piece.push(',');
            }
            let wide = columns(&piece, tab);
            if used > 0 && indent + used + 1 + wide <= self.options.print_width {
                self.out.push(' ');
                used += 1 + wide;
            } else {
                self.new_line(level, false);
                used = wide;
            }
            self.out.push_str(&piece);
        }
    }
}

type Entries<'a> = std::iter::Peekable<std::slice::Iter<'a, Entry>>;
