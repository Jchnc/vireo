//! Document and workspace symbols, flattened into the list a picker shows.

use lsp_types::{
    DocumentSymbol, DocumentSymbolResponse, OneOf, Range, SymbolInformation, SymbolKind, Uri,
    WorkspaceSymbol, WorkspaceSymbolResponse,
};

/// A named item of a file, such as a function or a type.
#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    /// Name as the server gives it.
    pub name: String,
    /// What the symbol is.
    pub kind: SymbolKind,
    /// Name of the symbol it sits in, when there is one.
    pub container: Option<String>,
    /// File the symbol is in.
    pub uri: Uri,
    /// Where to land: the name of a symbol from a hierarchy, otherwise the
    /// range the server gave. Columns use the server's position encoding.
    pub range: Range,
    /// Everything the symbol spans, body included, so that the symbols
    /// holding a position can be told. Equal to `range` when the server
    /// gives no more.
    pub scope: Range,
}

/// The symbols of the document `uri` in the order they appear, nested ones
/// listed after the symbol that holds them.
pub(crate) fn document_symbols(uri: &Uri, response: DocumentSymbolResponse) -> Vec<Symbol> {
    let mut symbols = match response {
        DocumentSymbolResponse::Nested(tree) => {
            let mut symbols = Vec::new();
            flatten(uri, tree, None, &mut symbols);
            symbols
        }
        DocumentSymbolResponse::Flat(list) => list.into_iter().map(information).collect(),
    };
    // Servers sort their trees, but nothing promises it.
    symbols.sort_by_key(|symbol| symbol.range.start);
    symbols
}

/// The symbols matching a workspace query, in the server's order of
/// relevance. A symbol without a range lands at the start of its file.
pub(crate) fn workspace_symbols(response: WorkspaceSymbolResponse) -> Vec<Symbol> {
    match response {
        WorkspaceSymbolResponse::Flat(list) => list.into_iter().map(information).collect(),
        WorkspaceSymbolResponse::Nested(list) => list.into_iter().map(workspace_symbol).collect(),
    }
}

fn flatten(uri: &Uri, tree: Vec<DocumentSymbol>, parent: Option<&str>, out: &mut Vec<Symbol>) {
    for node in tree {
        out.push(Symbol {
            name: node.name.clone(),
            kind: node.kind,
            container: parent.map(str::to_owned),
            uri: uri.clone(),
            range: node.selection_range,
            scope: node.range,
        });
        if let Some(children) = node.children {
            flatten(uri, children, Some(&node.name), out);
        }
    }
}

fn information(info: SymbolInformation) -> Symbol {
    Symbol {
        name: info.name,
        kind: info.kind,
        container: info.container_name.filter(|name| !name.is_empty()),
        uri: info.location.uri,
        range: info.location.range,
        scope: info.location.range,
    }
}

fn workspace_symbol(symbol: WorkspaceSymbol) -> Symbol {
    let (uri, range) = match symbol.location {
        OneOf::Left(location) => (location.uri, location.range),
        OneOf::Right(location) => (location.uri, Range::default()),
    };
    Symbol {
        name: symbol.name,
        kind: symbol.kind,
        container: symbol.container_name.filter(|name| !name.is_empty()),
        uri,
        range,
        scope: range,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn uri() -> Uri {
        "file:///C:/proj/lib.rs".parse().expect("uri")
    }

    fn range(line: u32, from: u32, to: u32) -> serde_json::Value {
        json!({"start": {"line": line, "character": from}, "end": {"line": line, "character": to}})
    }

    fn names(symbols: &[Symbol]) -> Vec<(&str, Option<&str>)> {
        symbols
            .iter()
            .map(|symbol| (symbol.name.as_str(), symbol.container.as_deref()))
            .collect()
    }

    #[test]
    fn a_hierarchy_is_flattened_in_document_order_with_parents() {
        let response: DocumentSymbolResponse = serde_json::from_value(json!([
            {
                "name": "Shape", "kind": 23, "range": range(0, 0, 9), "selectionRange": range(0, 7, 12),
                "children": [
                    {"name": "area", "kind": 6, "range": range(2, 4, 4), "selectionRange": range(2, 7, 11)},
                    {
                        "name": "inner", "kind": 2, "range": range(4, 4, 8), "selectionRange": range(4, 8, 13),
                        "children": [
                            {"name": "deep", "kind": 12, "range": range(5, 8, 8), "selectionRange": range(5, 11, 15)},
                        ],
                    },
                ],
            },
            {"name": "main", "kind": 12, "range": range(10, 0, 0), "selectionRange": range(10, 3, 7)},
        ]))
        .expect("response");
        let symbols = document_symbols(&uri(), response);
        assert_eq!(
            names(&symbols),
            [
                ("Shape", None),
                ("area", Some("Shape")),
                ("inner", Some("Shape")),
                ("deep", Some("inner")),
                ("main", None),
            ]
        );
        // The name is what to land on, not the whole item.
        assert_eq!(symbols[0].range.start.character, 7);
        assert_eq!(symbols[0].scope.end.character, 9);
        assert_eq!(symbols[0].kind, SymbolKind::STRUCT);
        assert_eq!(symbols[0].uri, uri());
    }

    #[test]
    fn a_flat_list_is_sorted_by_position_and_keeps_containers() {
        let location = |line| json!({"uri": "file:///C:/proj/lib.rs", "range": range(line, 4, 9)});
        let response: DocumentSymbolResponse = serde_json::from_value(json!([
            {"name": "late", "kind": 12, "location": location(8)},
            {"name": "early", "kind": 6, "location": location(1), "containerName": "Shape"},
            {"name": "bare", "kind": 12, "location": location(3), "containerName": ""},
        ]))
        .expect("response");
        let symbols = document_symbols(&uri(), response);
        assert_eq!(
            names(&symbols),
            [("early", Some("Shape")), ("bare", None), ("late", None)]
        );
        // Without a separate name range, the scope is the location.
        assert_eq!(symbols[0].scope, symbols[0].range);
    }

    #[test]
    fn workspace_symbols_keep_the_server_order_and_accept_both_shapes() {
        let flat: WorkspaceSymbolResponse = serde_json::from_value(json!([
            {"name": "b", "kind": 12, "location": {"uri": "file:///C:/proj/b.rs", "range": range(7, 0, 1)}},
            {"name": "a", "kind": 5, "location": {"uri": "file:///C:/proj/a.rs", "range": range(2, 0, 1)}},
        ]))
        .expect("flat");
        let symbols = workspace_symbols(flat);
        assert_eq!(names(&symbols), [("b", None), ("a", None)]);
        assert_eq!(symbols[0].range.start.line, 7);

        let nested: WorkspaceSymbolResponse = serde_json::from_value(json!([
            {"name": "c", "kind": 23, "containerName": "m", "location": {"uri": "file:///C:/proj/c.rs"}},
            {"name": "d", "kind": 12, "location": {"uri": "file:///C:/proj/d.rs", "range": range(4, 2, 3)}},
        ]))
        .expect("nested");
        let symbols = workspace_symbols(nested);
        assert_eq!(names(&symbols), [("c", Some("m")), ("d", None)]);
        assert_eq!(symbols[0].range, Range::default());
        assert_eq!(symbols[1].range.start.line, 4);
    }
}
