//! How symbols are named in lists.

use vireo_lsp::lsp_types::SymbolKind;

/// What a symbol is, in a word.
pub(crate) fn kind_label(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::FILE => "file",
        SymbolKind::MODULE => "module",
        SymbolKind::NAMESPACE => "namespace",
        SymbolKind::PACKAGE => "package",
        SymbolKind::CLASS => "class",
        SymbolKind::METHOD => "method",
        SymbolKind::PROPERTY => "property",
        SymbolKind::FIELD => "field",
        SymbolKind::CONSTRUCTOR => "constructor",
        SymbolKind::ENUM => "enum",
        SymbolKind::INTERFACE => "interface",
        SymbolKind::FUNCTION => "function",
        SymbolKind::VARIABLE => "variable",
        SymbolKind::CONSTANT => "constant",
        SymbolKind::STRING => "string",
        SymbolKind::NUMBER => "number",
        SymbolKind::BOOLEAN => "boolean",
        SymbolKind::ARRAY => "array",
        SymbolKind::OBJECT => "object",
        SymbolKind::KEY => "key",
        SymbolKind::NULL => "null",
        SymbolKind::ENUM_MEMBER => "enum member",
        SymbolKind::STRUCT => "struct",
        SymbolKind::EVENT => "event",
        SymbolKind::OPERATOR => "operator",
        SymbolKind::TYPE_PARAMETER => "type parameter",
        _ => "symbol",
    }
}

/// The text after a symbol's name: its kind and where it sits.
pub(crate) fn describe(kind: SymbolKind, place: Option<&str>) -> String {
    match place {
        Some(place) => format!("{} · {place}", kind_label(kind)),
        None => kind_label(kind).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_are_described_by_kind_and_place() {
        assert_eq!(describe(SymbolKind::FUNCTION, None), "function");
        assert_eq!(
            describe(SymbolKind::METHOD, Some("Parser")),
            "method · Parser"
        );
        assert_eq!(describe(SymbolKind::ENUM_MEMBER, None), "enum member");
    }
}
