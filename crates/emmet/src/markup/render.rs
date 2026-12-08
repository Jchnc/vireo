//! Writing the elements out: the tags, their attributes and where the lines break.

use super::tags::{is_inline, is_void};
use super::tree::{Attr, Item, Setting, Tag};
use crate::Syntax;
use crate::output::Output;

/// How many inline elements side by side start a line each.
const INLINE_BREAK: usize = 3;

/// The text of `items`, one on each line.
pub(super) fn render(items: &[Item], syntax: Syntax) -> Output {
    let mut out = Output::new();
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.text("\n");
        }
        write(&mut out, item, 0, syntax);
    }
    out
}

fn indent(out: &mut Output, depth: usize) {
    for _ in 0..depth {
        out.text("\t");
    }
}

fn write(out: &mut Output, item: &Item, depth: usize, syntax: Syntax) {
    match item {
        Item::Text(text) => {
            for (index, line) in text.split('\n').enumerate() {
                if index > 0 {
                    out.text("\n");
                    indent(out, depth);
                }
                out.text(line);
            }
        }
        Item::Tag(tag) => write_tag(out, tag, depth, syntax),
    }
}

fn write_tag(out: &mut Output, tag: &Tag, depth: usize, syntax: Syntax) {
    out.text("<");
    out.text(&tag.name);
    for attr in &tag.attrs {
        write_attr(out, attr, syntax);
    }
    let void = syntax != Syntax::Xml && is_void(&tag.name);
    if void || (syntax == Syntax::Xml && tag.children.is_empty()) {
        out.text(match syntax {
            Syntax::Html => ">",
            Syntax::Jsx => " />",
            _ => "/>",
        });
        return;
    }
    out.text(">");
    if tag.children.is_empty() {
        out.stop("");
    } else if flat(tag) {
        for child in &tag.children {
            write(out, child, depth, syntax);
        }
    } else {
        for child in &tag.children {
            out.text("\n");
            indent(out, depth + 1);
            write(out, child, depth + 1, syntax);
        }
        out.text("\n");
        indent(out, depth);
    }
    out.text("</");
    out.text(&tag.name);
    out.text(">");
}

/// Whether the content of `tag` stays on the line of its tags: a text and a few inline
/// elements, each of which does the same.
fn flat(tag: &Tag) -> bool {
    let inline = tag
        .children
        .iter()
        .filter(|child| matches!(child, Item::Tag(_)))
        .count();
    inline < INLINE_BREAK
        && tag.children.iter().all(|child| match child {
            Item::Text(text) => !text.contains('\n'),
            Item::Tag(child) => is_inline(&child.name) && flat(child),
        })
}

fn write_attr(out: &mut Output, attr: &Attr, syntax: Syntax) {
    out.text(" ");
    out.text(&attr.name);
    match &attr.setting {
        Setting::Bare => {}
        Setting::Empty => {
            out.text("=\"");
            out.stop("");
            out.text("\"");
        }
        Setting::Expression(value) if syntax == Syntax::Jsx => {
            out.text("=");
            out.text(value);
        }
        Setting::Text(value) | Setting::Expression(value) => {
            out.text("=");
            quote(out, value);
        }
    }
}

/// Writes `value` in quotes: double ones, or single when it holds a double and no single.
fn quote(out: &mut Output, value: &str) {
    if value.contains('"') && !value.contains('\'') {
        out.text(&format!("'{value}'"));
    } else {
        out.text(&format!("\"{}\"", value.replace('"', "&quot;")));
    }
}
