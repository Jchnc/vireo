//! The outline of a file from the syntax tree, for a language whose extension has an outline query
//! and no language server: as the symbols a server would have listed, so that the breadcrumbs and
//! the symbol picker take them the same way.

use std::path::Path;

use ropey::Rope;
use vireo_language::{OutlineItem, OutlineKind};
use vireo_lsp::lsp_types::{Position, Range, SymbolKind, Uri};
use vireo_lsp::{Symbol, uri_from_path};

/// The symbols of `items`, which were selected in `rope`, with columns counted in bytes.
pub(super) fn symbols(items: &[OutlineItem], rope: &Rope, path: Option<&Path>) -> Vec<Symbol> {
    let uri = path
        .and_then(|path| uri_from_path(path).ok())
        .or_else(|| "file:///untitled".parse::<Uri>().ok());
    let Some(uri) = uri else {
        return Vec::new();
    };
    let position = |offset: usize| {
        let offset = offset.min(rope.len_bytes());
        let row = rope.byte_to_line(offset);
        let column = offset - rope.line_to_byte(row);
        Position::new(
            u32::try_from(row).unwrap_or(u32::MAX),
            u32::try_from(column).unwrap_or(u32::MAX),
        )
    };
    let range =
        |range: &std::ops::Range<usize>| Range::new(position(range.start), position(range.end));
    // The names of the items that hold the one being looked at, outermost first.
    let mut holders: Vec<&str> = Vec::new();
    items
        .iter()
        .map(|item| {
            holders.truncate(item.depth);
            let symbol = Symbol {
                name: item.name.clone(),
                kind: symbol_kind(item.kind),
                container: holders.last().map(|name| (*name).to_owned()),
                uri: uri.clone(),
                range: range(&item.name_range),
                scope: range(&item.scope),
            };
            holders.push(&item.name);
            symbol
        })
        .collect()
}

fn symbol_kind(kind: OutlineKind) -> SymbolKind {
    match kind {
        OutlineKind::File => SymbolKind::FILE,
        OutlineKind::Module => SymbolKind::MODULE,
        OutlineKind::Namespace => SymbolKind::NAMESPACE,
        OutlineKind::Package => SymbolKind::PACKAGE,
        OutlineKind::Class => SymbolKind::CLASS,
        OutlineKind::Method => SymbolKind::METHOD,
        OutlineKind::Property => SymbolKind::PROPERTY,
        OutlineKind::Field => SymbolKind::FIELD,
        OutlineKind::Constructor => SymbolKind::CONSTRUCTOR,
        OutlineKind::Enum => SymbolKind::ENUM,
        OutlineKind::Interface => SymbolKind::INTERFACE,
        OutlineKind::Function => SymbolKind::FUNCTION,
        OutlineKind::Variable => SymbolKind::VARIABLE,
        OutlineKind::Constant => SymbolKind::CONSTANT,
        OutlineKind::String => SymbolKind::STRING,
        OutlineKind::Number => SymbolKind::NUMBER,
        OutlineKind::Boolean => SymbolKind::BOOLEAN,
        OutlineKind::Array => SymbolKind::ARRAY,
        OutlineKind::Object => SymbolKind::OBJECT,
        OutlineKind::Key => SymbolKind::KEY,
        OutlineKind::Null => SymbolKind::NULL,
        OutlineKind::EnumMember => SymbolKind::ENUM_MEMBER,
        OutlineKind::Struct => SymbolKind::STRUCT,
        OutlineKind::Event => SymbolKind::EVENT,
        OutlineKind::Operator => SymbolKind::OPERATOR,
        OutlineKind::TypeParameter => SymbolKind::TYPE_PARAMETER,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, depth: usize, scope: std::ops::Range<usize>) -> OutlineItem {
        OutlineItem {
            name: name.to_owned(),
            kind: OutlineKind::Module,
            name_range: scope.start..scope.start + name.len(),
            scope,
            depth,
        }
    }

    #[test]
    fn items_become_symbols_with_their_holder_and_their_columns() {
        let text = "a {\n  b {\n  }\n}\nc {\n}\n";
        let rope = Rope::from_str(text);
        let c = text.find("c {").expect("c");
        let items = [
            item("a", 0, 0..c),
            item("b", 1, 6..13),
            item("c", 0, c..text.len()),
        ];
        let symbols = symbols(&items, &rope, None);
        assert_eq!(symbols.len(), 3);
        assert_eq!(symbols[0].container, None);
        assert_eq!(symbols[1].container.as_deref(), Some("a"));
        assert_eq!(symbols[2].container, None);
        assert_eq!(symbols[1].range.start, Position::new(1, 2));
        assert_eq!(symbols[1].scope.end, Position::new(2, 3));
        assert_eq!(symbols[1].kind, SymbolKind::MODULE);
    }
}
