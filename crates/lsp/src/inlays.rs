//! Inlay hints: short texts a server wants shown inside the code, such as
//! inferred types and parameter names.

use lsp_types::{InlayHintKind, InlayHintLabel, OneOf, Position, ServerCapabilities};

/// What an [`InlayHint`] tells about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlayKind {
    /// The type of the code before it.
    Type,
    /// The name of the parameter the argument after it is passed to.
    Parameter,
    /// Anything else, such as the item a closing brace ends.
    Other,
}

/// Text to show at a position of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHint {
    /// Where the hint goes, in the server's position encoding.
    pub position: Position,
    /// The label; its parts are joined.
    pub label: String,
    /// What the hint is about.
    pub kind: InlayKind,
    /// A space belongs before the label.
    pub padding_left: bool,
    /// A space belongs after the label.
    pub padding_right: bool,
}

/// Normalizes the hints of a response; hints without text are dropped.
pub(crate) fn inlay_hints(response: Vec<lsp_types::InlayHint>) -> Vec<InlayHint> {
    response
        .into_iter()
        .filter_map(|hint| {
            let label = match hint.label {
                InlayHintLabel::String(label) => label,
                InlayHintLabel::LabelParts(parts) => {
                    parts.into_iter().map(|part| part.value).collect()
                }
            };
            (!label.is_empty()).then(|| InlayHint {
                position: hint.position,
                label,
                kind: match hint.kind {
                    Some(InlayHintKind::TYPE) => InlayKind::Type,
                    Some(InlayHintKind::PARAMETER) => InlayKind::Parameter,
                    _ => InlayKind::Other,
                },
                padding_left: hint.padding_left.unwrap_or(false),
                padding_right: hint.padding_right.unwrap_or(false),
            })
        })
        .collect()
}

/// Whether the server announced inlay hints.
pub(crate) fn supported(capabilities: &ServerCapabilities) -> bool {
    !matches!(
        capabilities.inlay_hint_provider,
        None | Some(OneOf::Left(false))
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn parse(value: serde_json::Value) -> Vec<InlayHint> {
        inlay_hints(serde_json::from_value(value).expect("hints"))
    }

    #[test]
    fn label_parts_are_joined_and_kinds_mapped() {
        let hints = parse(json!([
            {"position": {"line": 1, "character": 5}, "label": ": u32", "kind": 1},
            {
                "position": {"line": 2, "character": 9},
                "label": [{"value": "count"}, {"value": ":", "tooltip": "colon"}],
                "kind": 2,
                "paddingRight": true,
            },
            {"position": {"line": 3, "character": 0}, "label": "// fn", "paddingLeft": true},
        ]));
        assert_eq!(
            hints,
            [
                InlayHint {
                    position: Position::new(1, 5),
                    label: ": u32".to_owned(),
                    kind: InlayKind::Type,
                    padding_left: false,
                    padding_right: false,
                },
                InlayHint {
                    position: Position::new(2, 9),
                    label: "count:".to_owned(),
                    kind: InlayKind::Parameter,
                    padding_left: false,
                    padding_right: true,
                },
                InlayHint {
                    position: Position::new(3, 0),
                    label: "// fn".to_owned(),
                    kind: InlayKind::Other,
                    padding_left: true,
                    padding_right: false,
                },
            ]
        );
    }

    #[test]
    fn empty_labels_are_dropped() {
        let hints = parse(json!([
            {"position": {"line": 0, "character": 0}, "label": ""},
            {"position": {"line": 0, "character": 1}, "label": [{"value": ""}]},
        ]));
        assert_eq!(hints, Vec::new());
    }

    #[test]
    fn support_follows_the_capability() {
        let capabilities = |value| -> ServerCapabilities {
            serde_json::from_value(json!({"inlayHintProvider": value})).expect("capabilities")
        };
        assert!(supported(&capabilities(json!(true))));
        assert!(supported(&capabilities(json!({"resolveProvider": true}))));
        assert!(!supported(&capabilities(json!(false))));
        assert!(!supported(&ServerCapabilities::default()));
    }
}
