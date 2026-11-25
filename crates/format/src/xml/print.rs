use super::parse::{Element, Node};
use crate::Options;
use crate::text::{columns, line_indent, move_block};

pub fn print(text: &str, nodes: &[Node], options: &Options) -> String {
    let mut printer = Printer {
        text,
        options,
        unit: options.indent_unit(),
        out: String::with_capacity(text.len() + text.len() / 8),
    };
    printer.block(nodes, 0, true);
    if !printer.out.is_empty() {
        printer.out.push('\n');
    }
    printer.out
}

/// What is inside an element, which decides how it is laid out.
#[derive(PartialEq, Eq)]
enum Content {
    /// Nothing, or whitespace.
    Empty,
    /// Elements, comments and instructions, with only whitespace between them.
    Markup,
    /// Text, or character data, with nothing else.
    Text,
    /// Both, where every space may matter.
    Mixed,
}

struct Printer<'a> {
    text: &'a str,
    options: &'a Options,
    unit: String,
    out: String,
}

impl Printer<'_> {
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

    fn content(&self, element: &Element) -> Content {
        let (mut text, mut markup) = (false, false);
        for child in &element.children {
            match child {
                Node::Text(range) => text |= !self.text[range.clone()].trim().is_empty(),
                Node::CData(_) => text = true,
                Node::Element(_) | Node::Comment(_) | Node::Instruction(_) | Node::Doctype(_) => {
                    markup = true;
                }
            }
        }
        match (text, markup) {
            (false, false) => Content::Empty,
            (false, true) => Content::Markup,
            (true, false) => Content::Text,
            (true, true) => Content::Mixed,
        }
    }

    /// The nodes one to a line at `level`; a blank line between two stays, one at most, and a
    /// comment written on the line of the node before it stays there.
    fn block(&mut self, nodes: &[Node], level: usize, document: bool) {
        let (mut printed, mut breaks) = (false, 0);
        for node in nodes {
            if let Node::Text(range) = node {
                breaks = self.text[range.clone()].matches('\n').count();
                continue;
            }
            if printed && breaks == 0 && matches!(node, Node::Comment(_)) {
                self.out.push(' ');
            } else {
                if printed || !document {
                    self.out.push('\n');
                }
                if printed && breaks >= 2 {
                    self.out.push('\n');
                }
                self.indent(level);
            }
            match node {
                Node::Element(element) => self.element(element, level),
                Node::Comment(range) => {
                    let comment = &self.text[range.clone()];
                    let written = line_indent(self.text, range.start);
                    let moved = move_block(comment, written, &self.unit.repeat(level));
                    self.out.push_str(&moved);
                }
                Node::Instruction(range) | Node::Doctype(range) | Node::CData(range) => {
                    self.out.push_str(&self.text[range.clone()]);
                }
                Node::Text(_) => {}
            }
            printed = true;
            breaks = 0;
        }
    }

    fn element(&mut self, element: &Element, level: usize) {
        self.start_tag(element, level);
        if element.self_closing {
            return;
        }
        let content = &self.text[element.content.clone()];
        let content_kind = if element.preserve {
            Content::Mixed
        } else {
            self.content(element)
        };
        match content_kind {
            Content::Empty if content.contains('\n') => {}
            Content::Empty | Content::Mixed => self.out.push_str(content),
            Content::Markup => {
                self.block(&element.children, level + 1, false);
                self.out.push('\n');
                self.indent(level);
            }
            Content::Text => self.text_content(content, level),
        }
        self.out.push_str("</");
        self.out.push_str(&self.text[element.name.clone()]);
        self.out.push('>');
    }

    /// The text of an element that has nothing else. It stays where it is written unless it was
    /// set apart by line breaks, in which case it gets a line of its own and keeps its own
    /// indentation relative to the first line.
    fn text_content(&mut self, content: &str, level: usize) {
        let body = content.trim();
        let leading = &content[..content.len() - content.trim_start().len()];
        let trailing = &content[content.trim_end().len()..];
        if !leading.contains('\n') && !trailing.contains('\n') {
            self.out.push_str(content);
            return;
        }
        self.out.push('\n');
        self.indent(level + 1);
        if body.contains("<![CDATA[") {
            // Whitespace inside character data counts.
            self.out.push_str(body);
        } else {
            let mut lines = body.split('\n');
            self.out
                .push_str(lines.next().unwrap_or_default().trim_end());
            let rest: Vec<&str> = lines.collect();
            let own = |line: &str| line.len() - line.trim_start_matches([' ', '\t']).len();
            let mut base = rest
                .iter()
                .filter(|line| !line.trim().is_empty())
                .map(|line| own(line))
                .min()
                .unwrap_or(0);
            if leading.contains('\n') {
                base = base.min(leading.rsplit('\n').next().map_or(0, str::len));
            }
            for line in rest {
                self.out.push('\n');
                if !line.trim().is_empty() {
                    self.indent(level + 1);
                    self.out.push_str(line[base.min(own(line))..].trim_end());
                }
            }
        }
        self.out.push('\n');
        self.indent(level);
    }

    /// `<name attributes>`, on a line if that fits or when there are none to spread, else with
    /// an attribute to a line.
    fn start_tag(&mut self, element: &Element, level: usize) {
        let name = &self.text[element.name.clone()];
        let closer = match (element.self_closing, element.space_before_slash) {
            (false, _) => ">",
            (true, true) => " />",
            (true, false) => "/>",
        };
        let attributes: Vec<String> = element
            .attributes
            .iter()
            .map(|attribute| {
                format!(
                    "{}={quote}{}{quote}",
                    &self.text[attribute.name.clone()],
                    &self.text[attribute.value.clone()],
                    quote = attribute.quote
                )
            })
            .collect();
        let mut line = format!("<{name}");
        for attribute in &attributes {
            line.push(' ');
            line.push_str(attribute);
        }
        line.push_str(closer);
        let spread_out = attributes.iter().any(|attribute| attribute.contains('\n'));
        let fits =
            self.column() + columns(&line, self.options.tab_width) <= self.options.print_width;
        if attributes.len() < 2 || (fits && !spread_out) {
            self.out.push_str(&line);
            return;
        }
        self.out.push('<');
        self.out.push_str(name);
        for attribute in &attributes {
            self.out.push('\n');
            self.indent(level + 1);
            self.out.push_str(attribute);
        }
        self.out.push_str(closer);
    }
}
