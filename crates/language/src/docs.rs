//! Documentation found in the source: the declaration at a position, or the
//! one the identifier there refers to in the same file, with the comment
//! block above it.
//!
//! This is what a hover can show when no language server answers or the
//! server's answer has no documentation.

mod comment;

use std::ops::Range;

use ropey::Rope;
use tree_sitter as ts;

pub use self::comment::SYMBOL_LINK;
use self::comment::{Line, Style};
use crate::folds::starts_line;

/// Nodes looked at when searching a file for a definition.
const SCAN_BUDGET: usize = 200_000;
const MAX_SIGNATURE_LINES: usize = 6;
const MAX_SIGNATURE_BYTES: usize = 400;

/// What the source says about a declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Documentation {
    /// The declaration up to its body, such as `export const f = (a: string) =>`.
    pub signature: String,
    /// The comment above it, as Markdown; empty when the declaration has none.
    pub markdown: String,
    /// Where the declared name is.
    pub name: Range<usize>,
}

/// Kinds of nodes that declare something with a name, across the languages
/// that have doc comments here.
const DECLARATIONS: &[&str] = &[
    // Rust
    "function_item",
    "function_signature_item",
    "struct_item",
    "enum_item",
    "enum_variant",
    "union_item",
    "trait_item",
    "mod_item",
    "const_item",
    "static_item",
    "type_item",
    "macro_definition",
    "field_declaration",
    "associated_type",
    // JavaScript and TypeScript
    "function_declaration",
    "generator_function_declaration",
    "class_declaration",
    "abstract_class_declaration",
    "method_definition",
    "public_field_definition",
    "field_definition",
    "interface_declaration",
    "type_alias_declaration",
    "enum_declaration",
    "variable_declarator",
    "function_signature",
    "method_signature",
    "property_signature",
    "abstract_method_signature",
    "internal_module",
    // Java
    "constructor_declaration",
    "record_declaration",
    "annotation_type_declaration",
    // Kotlin
    "object_declaration",
    "secondary_constructor",
    // Python and Bash
    "function_definition",
    "class_definition",
    "assignment",
    // Go
    "method_declaration",
    "type_spec",
    "type_alias",
    "var_spec",
    "const_spec",
    "method_spec",
    // C and C++
    "declaration",
    "struct_specifier",
    "enum_specifier",
    "union_specifier",
    "class_specifier",
    "namespace_definition",
    "type_definition",
    "preproc_def",
    "preproc_function_def",
    "enumerator",
];

/// Nodes that wrap a declaration and take the comment above it.
const WRAPPERS: &[&str] = &[
    "export_statement",
    "lexical_declaration",
    "variable_declaration",
    "decorated_definition",
    "template_declaration",
    "expression_statement",
    "type_declaration",
    "const_declaration",
    "var_declaration",
];

/// Nodes that can sit between a doc comment and what it documents.
const ATTRIBUTES: &[&str] = &["attribute_item"];

/// Kinds of nodes that hold a member or a qualified name.
const MEMBER_ACCESS: &[&str] = &[
    "member_expression",
    "field_expression",
    "attribute",
    "selector_expression",
];
const QUALIFIED: &[&str] = &[
    "scoped_identifier",
    "scoped_type_identifier",
    "qualified_identifier",
    "dot_index_expression",
    "method_index_expression",
];

/// Kinds of nodes that hold their members.
const CONTAINERS: &[&str] = &[
    "impl_item",
    "trait_item",
    "mod_item",
    "class_declaration",
    "abstract_class_declaration",
    "interface_declaration",
    "enum_declaration",
    "record_declaration",
    "object_declaration",
    "class_definition",
    "class_specifier",
    "struct_specifier",
    "namespace_definition",
];

/// The documentation of the declaration at `offset`, or of the definition in
/// the same file of the identifier there.
pub(crate) fn documentation_at(
    tree: &ts::Tree,
    rope: &Rope,
    language: &str,
    offset: usize,
) -> Option<Documentation> {
    let style = Style::of(language)?;
    let root = tree.root_node();
    let at = root.descendant_for_byte_range(offset, offset)?;
    if !is_identifier(at) {
        return None;
    }
    let (name, owner) = match owner_of(at) {
        Some(owner) => (at, owner),
        None => definition(root, rope, at, offset)?,
    };
    let owner = outermost(owner);
    // A declaration nobody commented is still worth showing: its signature says what it is.
    let markdown =
        documentation_of(rope, style, &language.to_lowercase(), owner).unwrap_or_default();
    Some(Documentation {
        signature: signature(rope, owner),
        markdown,
        name: name.byte_range(),
    })
}

/// Where the definition of `name` in the same file starts, as seen from
/// `near`. `None` when there is none or several that cannot be told apart.
pub(crate) fn definition_of(
    tree: &ts::Tree,
    rope: &Rope,
    name: &str,
    near: usize,
) -> Option<usize> {
    let found = candidates(tree.root_node(), rope, name);
    pick(found, None, near, rope).map(|(name, _)| name.start_byte())
}

fn is_identifier(node: ts::Node<'_>) -> bool {
    let kind = node.kind();
    kind.contains("identifier") || kind == "word"
}

fn text(rope: &Rope, node: ts::Node<'_>) -> String {
    rope.byte_slice(node.byte_range()).to_string()
}

/// The declaration that `name` names, if it is the name of one: the
/// outermost node reached by following `name`, `declarator` and `left`
/// fields upward.
fn owner_of(name: ts::Node<'_>) -> Option<ts::Node<'_>> {
    let mut child = name;
    while let Some(parent) = child.parent() {
        let is_field = |field: &str| {
            parent
                .child_by_field_name(field)
                .is_some_and(|node| node.id() == child.id())
        };
        let named = is_field("name")
            || is_field("declarator")
            || (parent.kind() == "assignment" && is_field("left"))
            || (QUALIFIED.contains(&parent.kind()) && is_field("field"));
        if !named {
            break;
        }
        child = parent;
    }
    (child.id() != name.id() && DECLARATIONS.contains(&child.kind())).then_some(child)
}

/// `owner` with the nodes around it that comments are written above, such
/// as the `export` of an exported function.
fn outermost(owner: ts::Node<'_>) -> ts::Node<'_> {
    let mut node = owner;
    while let Some(parent) = node.parent() {
        let alone = match parent.kind() {
            // A group of declarations shares the comment above it.
            "type_declaration" | "const_declaration" | "var_declaration" => {
                parent.named_child_count() == 1
            }
            kind => WRAPPERS.contains(&kind),
        };
        if !alone {
            break;
        }
        node = parent;
    }
    node
}

type Found<'t> = (ts::Node<'t>, ts::Node<'t>);

/// Every declaration of `name` in the file, within the scan budget.
fn candidates<'t>(root: ts::Node<'t>, rope: &Rope, name: &str) -> Vec<Found<'t>> {
    let mut found = Vec::new();
    let mut cursor = root.walk();
    let mut budget = SCAN_BUDGET;
    loop {
        let node = cursor.node();
        budget -= 1;
        if node.end_byte() - node.start_byte() == name.len()
            && is_identifier(node)
            && text(rope, node) == name
            && let Some(owner) = owner_of(node)
        {
            found.push((node, owner));
        }
        if budget > 0 && cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if budget == 0 || !cursor.goto_parent() {
                return found;
            }
        }
    }
}

/// The definition of the identifier `at` in the same file.
fn definition<'t>(
    root: ts::Node<'t>,
    rope: &Rope,
    at: ts::Node<'t>,
    offset: usize,
) -> Option<Found<'t>> {
    let found = candidates(root, rope, &text(rope, at));
    pick(
        found,
        qualifier(at).map(|base| text(rope, base)),
        offset,
        rope,
    )
}

/// What `at` is a member of, when it is used as one: `list` in `list.push`.
fn qualifier(at: ts::Node<'_>) -> Option<ts::Node<'_>> {
    let parent = at.parent()?;
    if !MEMBER_ACCESS.contains(&parent.kind()) && !QUALIFIED.contains(&parent.kind()) {
        return None;
    }
    let base = [
        "object", "value", "operand", "argument", "path", "scope", "table",
    ]
    .iter()
    .find_map(|field| parent.child_by_field_name(field))?;
    (base.id() != at.id()).then_some(base)
}

/// The candidate a use most likely refers to. A name used on something else
/// (`list.push`) is not taken for a method of the same name defined here.
fn pick<'t>(
    mut found: Vec<Found<'t>>,
    base: Option<String>,
    offset: usize,
    rope: &Rope,
) -> Option<Found<'t>> {
    if let Some(base) = base {
        let last = base.rsplit(['.', ':']).next().unwrap_or(&base);
        let own = matches!(last, "this" | "self" | "cls" | "Self");
        found.retain(|(_, owner)| own || container_name(rope, *owner).as_deref() == Some(last));
        return found.into_iter().next();
    }
    if found.len() == 1 {
        return found.pop();
    }
    // Of several, the one declared in the innermost scope around the use.
    found
        .into_iter()
        .filter_map(|(name, owner)| {
            let scope = outermost(owner).parent()?;
            (scope.start_byte() <= offset && offset <= scope.end_byte())
                .then_some(((name, owner), scope.end_byte() - scope.start_byte()))
        })
        .min_by_key(|(_, size)| *size)
        .map(|(found, _)| found)
}

/// The name of the class, impl or module `owner` is a member of.
fn container_name(rope: &Rope, owner: ts::Node<'_>) -> Option<String> {
    // `function M.add()` in Lua belongs to `M`.
    if let Some(name) = owner.child_by_field_name("name")
        && QUALIFIED.contains(&name.kind())
    {
        let table = name.child_by_field_name("table")?;
        return Some(text(rope, table));
    }
    let mut node = owner.parent();
    while let Some(parent) = node {
        if CONTAINERS.contains(&parent.kind()) {
            let named = parent
                .child_by_field_name("name")
                .or_else(|| parent.child_by_field_name("type"))?;
            let full = text(rope, named);
            let end = full
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                .unwrap_or(full.len());
            return Some(full[..end].to_owned());
        }
        node = parent.parent();
    }
    None
}

/// The documentation of `owner` as Markdown, when it has any.
fn documentation_of(rope: &Rope, style: Style, fence: &str, owner: ts::Node<'_>) -> Option<String> {
    let docstring = (style == Style::Hash)
        .then(|| python_docstring(rope, owner))
        .flatten()
        .filter(|docstring| !docstring.is_empty());
    let markdown = docstring.unwrap_or_else(|| {
        let mut lines = leading_lines(rope, style, owner);
        if lines.is_empty() {
            lines = inner_lines(rope, style, owner);
        }
        comment::markdown(style, &lines, fence)
    });
    (!markdown.is_empty()).then_some(markdown)
}

/// The doc comment lines right above `owner`, skipping attributes.
fn leading_lines(rope: &Rope, style: Style, owner: ts::Node<'_>) -> Vec<Line> {
    let mut pieces: Vec<Vec<Line>> = Vec::new();
    let mut row = owner.start_position().row;
    let mut previous = owner.prev_sibling();
    while let Some(node) = previous {
        previous = node.prev_sibling();
        if ATTRIBUTES.contains(&node.kind()) {
            row = node.start_position().row;
            continue;
        }
        if !node.kind().contains("comment")
            || node.end_position().row + 1 < row
            || !starts_line(rope, node)
        {
            break;
        }
        row = node.start_position().row;
        if let Some(lines) = comment::lines(style, &text(rope, node), node.start_byte()) {
            pieces.push(lines);
        }
        // Of several JSDoc blocks the nearest one is the documentation.
        if style == Style::JsDoc && !pieces.is_empty() {
            break;
        }
    }
    pieces.into_iter().rev().flatten().collect()
}

/// `//!` lines at the start of the body of a Rust module.
fn inner_lines(rope: &Rope, style: Style, owner: ts::Node<'_>) -> Vec<Line> {
    let Some(body) = (style == Style::Rust)
        .then(|| owner.child_by_field_name("body"))
        .flatten()
    else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    let mut cursor = body.walk();
    for child in body.children(&mut cursor) {
        let comment = text(rope, child);
        let Some(inner) = comment.strip_prefix("//!") else {
            if child.kind().contains("comment") || child.kind() == "{" {
                continue;
            }
            break;
        };
        let space = usize::from(inner.starts_with(' '));
        lines.push(Line {
            text: inner[space..].trim_end().to_owned(),
            offset: child.start_byte() + 3 + space,
        });
    }
    lines
}

/// The docstring of a Python function or class.
fn python_docstring(rope: &Rope, owner: ts::Node<'_>) -> Option<String> {
    let definition = if owner.kind() == "decorated_definition" {
        owner.child_by_field_name("definition")?
    } else {
        owner
    };
    let first = definition
        .child_by_field_name("body")?
        .named_child(0)
        .filter(|node| node.kind() == "expression_statement")?
        .named_child(0)
        .filter(|node| node.kind() == "string" || node.kind() == "concatenated_string")?;
    comment::docstring(&text(rope, first))
}

/// The declaration up to its body, cut to a few lines. A value that goes on
/// over several lines, such as a list or a call, is shown as its first line
/// with the rest left out, so that the line does not look broken off.
fn signature(rope: &Rope, owner: ts::Node<'_>) -> String {
    let body = body_start(owner);
    let end = body.unwrap_or_else(|| first_line_end(rope, owner));
    let start = owner.start_byte();
    let full = rope.byte_slice(start..end.max(start)).to_string();
    let clipped = clip(full.trim());
    let continues = body.is_none() && owner.end_position().row > owner.start_position().row;
    if continues && !clipped.ends_with('\u{2026}') {
        elide(&clipped)
    } else {
        clipped
    }
}

/// `line`, an opening line, with what follows it left out and what it opened
/// closed: `const a = f([` is `const a = f([ … ])`.
fn elide(line: &str) -> String {
    let mut open = Vec::new();
    let mut quote = None;
    for c in line.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '(') => open.push(')'),
            (None, '[') => open.push(']'),
            (None, '{') => open.push('}'),
            (None, ')' | ']' | '}') => {
                open.pop();
            }
            // Inside a quote, or anything else.
            _ => {}
        }
    }
    let closers: String = open.into_iter().rev().collect();
    if closers.is_empty() {
        format!("{line} \u{2026}")
    } else {
        format!("{line} \u{2026} {closers}")
    }
}

/// Where the body of the function or type `owner` declares starts.
fn body_start(owner: ts::Node<'_>) -> Option<usize> {
    let mut node = owner;
    loop {
        if let Some(body) = node.child_by_field_name("body") {
            return Some(body.start_byte());
        }
        // Kotlin's grammar does not name its bodies.
        let mut cursor = node.walk();
        let unnamed = node.children(&mut cursor).find(|child| {
            matches!(
                child.kind(),
                "function_body" | "class_body" | "enum_class_body"
            )
        });
        if let Some(body) = unnamed {
            return Some(body.start_byte());
        }
        node = ["declaration", "definition", "value"]
            .iter()
            .find_map(|field| node.child_by_field_name(field))
            .or_else(|| {
                WRAPPERS
                    .contains(&node.kind())
                    .then(|| node.named_child(0))
                    .flatten()
            })?;
    }
}

fn first_line_end(rope: &Rope, owner: ts::Node<'_>) -> usize {
    let row = owner.start_position().row;
    let line_end = rope.line_to_byte(row) + rope.line(row).len_bytes();
    line_end.min(owner.end_byte())
}

fn clip(signature: &str) -> String {
    let mut out: String = signature
        .lines()
        .take(MAX_SIGNATURE_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    let mut cut = signature.lines().count() > MAX_SIGNATURE_LINES;
    if out.len() > MAX_SIGNATURE_BYTES {
        let mut end = MAX_SIGNATURE_BYTES;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        cut = true;
    }
    if cut {
        out.push('\u{2026}');
    }
    out
}

#[cfg(test)]
mod tests;
