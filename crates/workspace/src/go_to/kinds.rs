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

/// The families symbols are grouped into by `@:`, in the order they are
/// listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Family {
    Modules,
    Types,
    Functions,
    Fields,
    Values,
    Other,
}

impl Family {
    /// Every family, in the order they are listed.
    pub(crate) const ALL: [Self; 6] = [
        Self::Modules,
        Self::Types,
        Self::Functions,
        Self::Fields,
        Self::Values,
        Self::Other,
    ];

    /// The family a kind of symbol belongs to.
    pub(crate) fn of(kind: SymbolKind) -> Self {
        match kind {
            SymbolKind::FILE | SymbolKind::MODULE | SymbolKind::NAMESPACE | SymbolKind::PACKAGE => {
                Self::Modules
            }
            SymbolKind::CLASS
            | SymbolKind::STRUCT
            | SymbolKind::ENUM
            | SymbolKind::INTERFACE
            | SymbolKind::TYPE_PARAMETER => Self::Types,
            SymbolKind::FUNCTION
            | SymbolKind::METHOD
            | SymbolKind::CONSTRUCTOR
            | SymbolKind::OPERATOR
            | SymbolKind::EVENT => Self::Functions,
            SymbolKind::PROPERTY
            | SymbolKind::FIELD
            | SymbolKind::ENUM_MEMBER
            | SymbolKind::KEY => Self::Fields,
            SymbolKind::CONSTANT
            | SymbolKind::VARIABLE
            | SymbolKind::STRING
            | SymbolKind::NUMBER
            | SymbolKind::BOOLEAN
            | SymbolKind::ARRAY
            | SymbolKind::OBJECT
            | SymbolKind::NULL => Self::Values,
            _ => Self::Other,
        }
    }

    /// The name in the header of the family's section.
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Modules => "Modules",
            Self::Types => "Types",
            Self::Functions => "Functions",
            Self::Fields => "Fields",
            Self::Values => "Constants and variables",
            Self::Other => "Other symbols",
        }
    }

    /// A kind of the family, whose icon stands for all of them.
    pub(crate) fn sample(self) -> SymbolKind {
        match self {
            Self::Modules => SymbolKind::MODULE,
            Self::Types => SymbolKind::CLASS,
            Self::Functions => SymbolKind::FUNCTION,
            Self::Fields => SymbolKind::FIELD,
            Self::Values => SymbolKind::VARIABLE,
            Self::Other => SymbolKind::OBJECT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_belongs_to_a_family_and_the_samples_stand_for_theirs() {
        assert_eq!(Family::of(SymbolKind::STRUCT), Family::Types);
        assert_eq!(Family::of(SymbolKind::METHOD), Family::Functions);
        assert_eq!(Family::of(SymbolKind::ENUM_MEMBER), Family::Fields);
        for family in Family::ALL {
            let sample = family.sample();
            assert!(
                family == Family::Other || Family::of(sample) == family,
                "{family:?}"
            );
        }
    }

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
