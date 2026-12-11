//! The items of a file that an outline query selects: what the breadcrumbs and
//! the symbol pickers list for a language that has no language server.

use std::{cmp::Reverse, collections::HashMap, ops::Range};

use ropey::Rope;
use tree_sitter::{self as ts, StreamingIterator};

use crate::{query::OutlineQuery, syntax::RopeText};

/// What an item of the outline is, which decides its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutlineKind {
    /// A file.
    File,
    /// A module.
    Module,
    /// A namespace.
    Namespace,
    /// A package.
    Package,
    /// A class.
    Class,
    /// A method.
    Method,
    /// A property.
    Property,
    /// A field.
    Field,
    /// A constructor.
    Constructor,
    /// An enumeration.
    Enum,
    /// An interface.
    Interface,
    /// A function.
    Function,
    /// A variable.
    Variable,
    /// A constant.
    Constant,
    /// A string.
    String,
    /// A number.
    Number,
    /// A boolean.
    Boolean,
    /// An array.
    Array,
    /// An object, and what has no better kind.
    Object,
    /// A key of a map.
    Key,
    /// A null value.
    Null,
    /// A member of an enumeration.
    EnumMember,
    /// A struct.
    Struct,
    /// An event.
    Event,
    /// An operator.
    Operator,
    /// A type parameter.
    TypeParameter,
}

/// The kinds and the names the captures `@item.<kind>` use for them.
const NAMES: [(&str, OutlineKind); 25] = [
    ("file", OutlineKind::File),
    ("module", OutlineKind::Module),
    ("namespace", OutlineKind::Namespace),
    ("package", OutlineKind::Package),
    ("class", OutlineKind::Class),
    ("method", OutlineKind::Method),
    ("property", OutlineKind::Property),
    ("field", OutlineKind::Field),
    ("constructor", OutlineKind::Constructor),
    ("enum", OutlineKind::Enum),
    ("interface", OutlineKind::Interface),
    ("function", OutlineKind::Function),
    ("variable", OutlineKind::Variable),
    ("constant", OutlineKind::Constant),
    ("string", OutlineKind::String),
    ("number", OutlineKind::Number),
    ("boolean", OutlineKind::Boolean),
    ("array", OutlineKind::Array),
    ("object", OutlineKind::Object),
    ("key", OutlineKind::Key),
    ("null", OutlineKind::Null),
    ("enum-member", OutlineKind::EnumMember),
    ("struct", OutlineKind::Struct),
    ("event", OutlineKind::Event),
    ("operator", OutlineKind::Operator),
];

impl OutlineKind {
    /// The kind a capture `@item.<name>` stands for.
    pub fn from_name(name: &str) -> Option<Self> {
        if name == "type-parameter" {
            return Some(Self::TypeParameter);
        }
        NAMES
            .iter()
            .find_map(|(known, kind)| (*known == name).then_some(*kind))
    }

    /// Every name [`OutlineKind::from_name`] knows.
    pub fn names() -> impl Iterator<Item = &'static str> {
        NAMES
            .iter()
            .map(|(name, _)| *name)
            .chain(["type-parameter"])
    }
}

/// An item of the outline of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineItem {
    /// The name to list.
    pub name: String,
    /// What the item is.
    pub kind: OutlineKind,
    /// Everything the item spans, so that the items around a position can be
    /// told.
    pub scope: Range<usize>,
    /// Where to land when the item is chosen: its name.
    pub name_range: Range<usize>,
    /// How many items hold this one.
    pub depth: usize,
}

/// The items `query` selects in `tree`, in the order they appear in the text;
/// an item comes right after the one that holds it.
pub(crate) fn items(query: &OutlineQuery, tree: &ts::Tree, rope: &Rope) -> Vec<OutlineItem> {
    // The items with the pattern that found each: of two patterns that find the same node, the
    // one written first says what it is, which lets a general pattern follow a special one.
    let mut found: Vec<(usize, OutlineItem)> = Vec::new();
    // Where in `found` the item of each scope is, so that a scope seen again is found at once.
    let mut places: HashMap<Range<usize>, usize> = HashMap::new();
    let mut cursor = ts::QueryCursor::new();
    let mut matches = cursor.matches(&query.query, tree.root_node(), RopeText(rope));
    while let Some(m) = matches.next() {
        let Some((scope, kind)) = m
            .captures()
            .iter()
            .find_map(|c| query.items[c.index as usize].map(|kind| (c.node.byte_range(), kind)))
        else {
            continue;
        };
        let mut names: Vec<&ts::Node<'_>> = m
            .captures()
            .iter()
            .filter(|c| query.names[c.index as usize])
            .map(|c| &c.node)
            .collect();
        names.sort_by_key(|node| node.start_byte());
        let Some(first) = names.first() else { continue };
        let body = m
            .captures()
            .iter()
            .find(|c| query.bodies[c.index as usize])
            .map(|c| c.node.start_byte());
        let name = match body {
            // The text from the first name up to the body: `route "/health" method="GET"`.
            Some(body) if body > first.start_byte() => {
                let text = rope.byte_slice(first.start_byte()..body).to_string();
                text.split_whitespace().collect::<Vec<_>>().join(" ")
            }
            _ => names
                .iter()
                .filter_map(|node| rope.get_byte_slice(node.byte_range()))
                .map(|text| unquoted(&text.to_string()).to_owned())
                .collect::<Vec<_>>()
                .join(" "),
        };
        if name.trim().is_empty() {
            continue;
        }
        let item = OutlineItem {
            name,
            kind,
            scope,
            name_range: first.byte_range(),
            depth: 0,
        };
        match places.get(&item.scope).copied() {
            Some(at) if m.pattern_index < found[at].0 => found[at] = (m.pattern_index, item),
            Some(_) => {}
            None => {
                places.insert(item.scope.clone(), found.len());
                found.push((m.pattern_index, item));
            }
        }
    }
    let mut found: Vec<OutlineItem> = found.into_iter().map(|(_, item)| item).collect();
    found.sort_by_key(|item| (item.scope.start, Reverse(item.scope.end)));
    let mut open: Vec<usize> = Vec::new();
    for item in &mut found {
        while open.last().is_some_and(|end| *end <= item.scope.start) {
            open.pop();
        }
        item.depth = open.len();
        open.push(item.scope.end);
    }
    found
}

/// `text` without the quotes around it, when it has the same ones on both sides.
fn unquoted(text: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = text
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner;
        }
    }
    text
}
