//! How deep a new line is indented, from the nodes an indent query captures.

use ropey::Rope;
use tree_sitter::{self as ts, StreamingIterator};

use crate::{
    folds::indentation,
    query::{IndentQuery, IndentRole},
    syntax::RopeText,
};

/// The column a line made by breaking the text at `offset` is indented to.
///
/// The new line sits inside every captured `indent` node that starts before
/// `offset` and has not ended at it. The innermost one decides: its first line
/// is the line the construct opens on, and the new line is one level deeper
/// than that, unless the text that moves to the new line starts with a node
/// captured as `outdent`, which closes the construct and goes back to the level
/// of its first line. A node whose closing token comes before `offset` has
/// ended. `None` when no node holds the position.
pub(crate) fn column(
    query: &IndentQuery,
    tree: &ts::Tree,
    rope: &Rope,
    offset: usize,
    tab_width: usize,
) -> Option<usize> {
    let mut cursor = ts::QueryCursor::new();
    // Where the text that moves to the new line begins.
    let after = offset
        + rope
            .byte_slice(offset..rope.len_bytes())
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .count();
    cursor.set_byte_range(0..after + 1);
    let mut best: Option<ts::Node<'_>> = None;
    let mut closers: Vec<ts::Node<'_>> = Vec::new();
    let mut captures = cursor.captures(&query.query, tree.root_node(), RopeText(rope));
    while let Some((matched, index)) = captures.next() {
        let capture = matched.captures()[*index];
        match query.roles[capture.index as usize] {
            Some(IndentRole::Indent) => {
                let node = capture.node;
                let holds = node.start_byte() < offset && offset <= node.end_byte();
                let inner = best.is_none_or(|best| node.start_byte() >= best.start_byte());
                if holds && inner {
                    best = Some(node);
                }
            }
            Some(IndentRole::Outdent) => closers.push(capture.node),
            None => {}
        }
    }
    // A construct that was closed before the position does not hold it.
    let mut candidate = best;
    while let Some(node) = candidate {
        let closed = closers.iter().any(|closer| {
            closer.end_byte() <= offset && closer.parent() == Some(node) && !closer.is_missing()
        });
        if !closed {
            break;
        }
        candidate = enclosing_indent(query, tree, rope, node);
    }
    let node = candidate?;
    let line = rope.line(node.start_position().row);
    let level = indentation(line, tab_width).unwrap_or(0);
    let closing = closers.iter().any(|closer| closer.start_byte() == after);
    Some(if closing { level } else { level + tab_width })
}

/// The nearest captured `indent` node that holds `inside` and is not it.
fn enclosing_indent<'t>(
    query: &IndentQuery,
    tree: &'t ts::Tree,
    rope: &Rope,
    inside: ts::Node<'t>,
) -> Option<ts::Node<'t>> {
    let mut cursor = ts::QueryCursor::new();
    let mut captures = cursor.captures(&query.query, tree.root_node(), RopeText(rope));
    let mut best: Option<ts::Node<'t>> = None;
    while let Some((matched, index)) = captures.next() {
        let capture = matched.captures()[*index];
        if query.roles[capture.index as usize] != Some(IndentRole::Indent) {
            continue;
        }
        let node = capture.node;
        let holds = node.id() != inside.id()
            && node.start_byte() <= inside.start_byte()
            && inside.end_byte() <= node.end_byte();
        if holds && best.is_none_or(|best| node.start_byte() >= best.start_byte()) {
            best = Some(node);
        }
    }
    best
}
