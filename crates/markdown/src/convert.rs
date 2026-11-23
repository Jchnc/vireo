//! Conversion from comrak's syntax tree to the document model.

use comrak::Node;
use comrak::nodes::{AlertType, ListType, NodeList, NodeValue, TableAlignment};

use crate::{Align, Block, Inline, ListItem, Span, Style};

/// Nesting beyond this is dropped so hostile input cannot exhaust the stack;
/// real documents stay far below it.
const MAX_DEPTH: usize = 48;

pub(crate) fn document(root: Node<'_>) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut notes = Vec::new();
    children(root, 0, &mut blocks, &mut notes);
    append_footnotes(&mut blocks, notes);
    blocks
}

/// Footnote definitions come last, in order of first reference, so the
/// number printed at a reference is the item's position in this list.
fn append_footnotes(blocks: &mut Vec<Block>, notes: Vec<ListItem>) {
    let Some(first) = notes.first() else { return };
    // Never earlier than the last block, so top-level lines stay sorted.
    let line = blocks
        .last()
        .map_or(first.line, |b| b.line().max(first.line));
    blocks.push(Block::Rule { line });
    blocks.push(Block::List {
        start: Some(1),
        items: notes,
        line,
    });
}

fn children(parent: Node<'_>, depth: usize, out: &mut Vec<Block>, notes: &mut Vec<ListItem>) {
    if depth > MAX_DEPTH {
        return;
    }
    for child in parent.children() {
        block(child, depth, out, notes);
    }
}

fn line_of(node: Node<'_>) -> usize {
    node.data().sourcepos.start.line.saturating_sub(1)
}

fn block(node: Node<'_>, depth: usize, out: &mut Vec<Block>, notes: &mut Vec<ListItem>) {
    let line = line_of(node);
    let data = node.data();
    match &data.value {
        NodeValue::Paragraph => out.push(paragraph(node, line)),
        NodeValue::Heading(heading) => out.push(Block::Heading {
            level: heading.level.clamp(1, 6),
            content: inline_of(node),
            line,
        }),
        NodeValue::CodeBlock(code) => out.push(Block::Code {
            language: language(&code.info),
            code: trim_line_end(&code.literal).to_owned(),
            line,
        }),
        NodeValue::BlockQuote => out.push(quote(node, None, None, depth, line, notes)),
        NodeValue::Alert(alert) => {
            let kind = alert_name(alert.alert_type);
            out.push(quote(
                node,
                Some(kind),
                alert.title.clone(),
                depth,
                line,
                notes,
            ));
        }
        NodeValue::List(list) => out.push(self::list(node, list, depth, line, notes)),
        NodeValue::Table(table) => out.push(self::table(node, &table.alignments, line)),
        NodeValue::ThematicBreak(_) => out.push(Block::Rule { line }),
        NodeValue::HtmlBlock(html) => {
            out.push(Block::Html {
                html: trim_line_end(&html.literal).to_owned(),
                line,
            });
        }
        NodeValue::FootnoteDefinition(_) => {
            let mut blocks = Vec::new();
            children(node, depth + 1, &mut blocks, notes);
            notes.push(ListItem {
                task: None,
                blocks,
                line,
            });
        }
        // Front matter is metadata, not content. Anything else is an
        // extension that is switched off.
        _ => {}
    }
}

fn quote(
    node: Node<'_>,
    alert: Option<&str>,
    title: Option<String>,
    depth: usize,
    line: usize,
    notes: &mut Vec<ListItem>,
) -> Block {
    let mut blocks = Vec::new();
    if let Some(title) = title.filter(|t| !t.is_empty()) {
        let style = Style {
            bold: true,
            ..Style::default()
        };
        let mut builder = Builder::default();
        builder.push(&title, &style);
        blocks.push(Block::Paragraph {
            content: builder.finish(),
            line,
        });
    }
    children(node, depth + 1, &mut blocks, notes);
    Block::Quote {
        alert: alert.map(str::to_owned),
        blocks,
        line,
    }
}

fn alert_name(kind: AlertType) -> &'static str {
    match kind {
        AlertType::Tip => "tip",
        AlertType::Important => "important",
        AlertType::Warning => "warning",
        AlertType::Caution => "caution",
        // `AlertType` is non-exhaustive; a plain note is the safe reading.
        _ => "note",
    }
}

fn list(
    node: Node<'_>,
    list: &NodeList,
    depth: usize,
    line: usize,
    notes: &mut Vec<ListItem>,
) -> Block {
    let start = (list.list_type == ListType::Ordered).then_some(list.start as u64);
    let mut items = Vec::new();
    for item in node.children() {
        let task = match &item.data().value {
            NodeValue::TaskItem(task) => Some(task.symbol.is_some()),
            NodeValue::Item(_) => None,
            _ => continue,
        };
        let mut blocks = Vec::new();
        children(item, depth + 1, &mut blocks, notes);
        items.push(ListItem {
            task,
            blocks,
            line: line_of(item),
        });
    }
    Block::List { start, items, line }
}

fn table(node: Node<'_>, alignments: &[TableAlignment], line: usize) -> Block {
    let mut header = Vec::new();
    let mut rows = Vec::new();
    for row in node.children() {
        let is_header = match &row.data().value {
            NodeValue::TableRow(r) => r.header,
            _ => continue,
        };
        let cells: Vec<Inline> = row.children().map(inline_of).collect();
        if is_header {
            header = cells;
        } else {
            rows.push(cells);
        }
    }
    let alignments = alignments
        .iter()
        .map(|a| match a {
            TableAlignment::Left => Align::Left,
            TableAlignment::Center => Align::Center,
            TableAlignment::Right => Align::Right,
            TableAlignment::None => Align::None,
        })
        .collect();
    Block::Table {
        alignments,
        header,
        rows,
        line,
    }
}

fn paragraph(node: Node<'_>, line: usize) -> Block {
    if let Some(only) = node
        .first_child()
        .filter(|first| first.next_sibling().is_none())
        && let NodeValue::Image(image) = &only.data().value
    {
        let mut alt = Builder::default();
        inlines(only, &Style::default(), 0, &mut alt);
        return Block::Image {
            url: image.url.clone(),
            alt: alt.text,
            line,
        };
    }
    Block::Paragraph {
        content: inline_of(node),
        line,
    }
}

/// The first word of the info string, without the `{.lang}` decoration that
/// some renderers accept.
fn language(info: &str) -> Option<String> {
    let word = info.split_whitespace().next()?;
    let word = word.trim_matches(['{', '}']).trim_start_matches('.');
    (!word.is_empty()).then(|| word.to_owned())
}

/// Drops one trailing line ending, which comrak keeps on literals.
fn trim_line_end(literal: &str) -> &str {
    let literal = literal.strip_suffix('\n').unwrap_or(literal);
    literal.strip_suffix('\r').unwrap_or(literal)
}

fn inline_of(node: Node<'_>) -> Inline {
    let mut builder = Builder::default();
    inlines(node, &Style::default(), 0, &mut builder);
    builder.finish()
}

/// Accumulates text and the styled ranges over it.
#[derive(Default)]
struct Builder {
    text: String,
    spans: Vec<Span>,
}

impl Builder {
    fn push(&mut self, piece: &str, style: &Style) {
        if piece.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(piece);
        if *style == Style::default() {
            return;
        }
        let end = self.text.len();
        match self.spans.last_mut() {
            Some(last) if last.range.end == start && last.style == *style => last.range.end = end,
            _ => self.spans.push(Span {
                range: start..end,
                style: style.clone(),
            }),
        }
    }

    fn finish(self) -> Inline {
        Inline {
            text: self.text,
            spans: self.spans,
        }
    }
}

fn inlines(parent: Node<'_>, style: &Style, depth: usize, out: &mut Builder) {
    for child in parent.children() {
        inline(child, style, depth, out);
    }
}

fn inline(node: Node<'_>, style: &Style, depth: usize, out: &mut Builder) {
    if depth > MAX_DEPTH {
        // Too deep to keep structure; keep the words.
        out.push(&node.collect_text(), style);
        return;
    }
    match &node.data().value {
        NodeValue::Text(text) => out.push(text, style),
        NodeValue::Code(code) => out.push(
            &code.literal,
            &Style {
                code: true,
                ..style.clone()
            },
        ),
        NodeValue::SoftBreak => out.push(" ", style),
        NodeValue::LineBreak => out.push("\n", style),
        NodeValue::HtmlInline(html) => out.push(html, style),
        NodeValue::Emph(_) => {
            inlines(
                node,
                &Style {
                    italic: true,
                    ..style.clone()
                },
                depth + 1,
                out,
            );
        }
        NodeValue::Strong(_) => {
            inlines(
                node,
                &Style {
                    bold: true,
                    ..style.clone()
                },
                depth + 1,
                out,
            );
        }
        NodeValue::Strikethrough(_) => {
            inlines(
                node,
                &Style {
                    strikethrough: true,
                    ..style.clone()
                },
                depth + 1,
                out,
            );
        }
        NodeValue::Link(link) => {
            let linked = Style {
                link: Some(link.url.clone()),
                ..style.clone()
            };
            inlines(node, &linked, depth + 1, out);
        }
        NodeValue::Image(image) => {
            // An image inside a link keeps pointing at the link, as a badge does.
            let linked = Style {
                link: Some(image.url.clone()),
                ..style.clone()
            };
            let target = if style.link.is_some() { style } else { &linked };
            let before = out.text.len();
            inlines(node, target, depth + 1, out);
            if out.text.len() == before {
                // No alt text: show the address instead of nothing.
                out.push(&image.url, target);
            }
        }
        NodeValue::FootnoteReference(reference) => {
            out.push(&format!("[{}]", reference.ix), style);
        }
        _ => inlines(node, style, depth + 1, out),
    }
}
