//! Folding ranges: the stretches of lines a server says can be folded.

use lsp_types::{FoldingRangeProviderCapability, ServerCapabilities};
use serde::Deserialize;

/// What a [`FoldingRange`] holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldingKind {
    /// A comment.
    Comment,
    /// Imports or includes.
    Imports,
    /// A region the author marked.
    Region,
    /// Anything else, including kinds this client does not know.
    Other,
}

/// Lines `start_line..=end_line` (counted from 0) that fold into the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldingRange {
    /// The line that stays visible.
    pub start_line: usize,
    /// The last line that folds away.
    pub end_line: usize,
    /// What the range holds.
    pub kind: FoldingKind,
}

/// A range as a server writes it. Characters and the text to show in place
/// of the folded lines are ignored: Vireo folds whole lines.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawRange {
    start_line: u32,
    end_line: u32,
    kind: Option<String>,
}

/// The ranges of a response that fold at least one line, in the order given.
pub(crate) fn folding_ranges(response: Vec<RawRange>) -> Vec<FoldingRange> {
    response
        .into_iter()
        .filter(|range| range.end_line > range.start_line)
        .map(|range| FoldingRange {
            start_line: range.start_line as usize,
            end_line: range.end_line as usize,
            kind: match range.kind.as_deref() {
                Some("comment") => FoldingKind::Comment,
                Some("imports") => FoldingKind::Imports,
                Some("region") => FoldingKind::Region,
                _ => FoldingKind::Other,
            },
        })
        .collect()
}

/// Whether the server announced folding ranges.
pub(crate) fn supported(capabilities: &ServerCapabilities) -> bool {
    !matches!(
        capabilities.folding_range_provider,
        None | Some(FoldingRangeProviderCapability::Simple(false))
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn parse(value: serde_json::Value) -> Vec<FoldingRange> {
        folding_ranges(serde_json::from_value(value).expect("ranges"))
    }

    #[test]
    fn kinds_are_mapped_and_unknown_ones_are_other() {
        let ranges = parse(json!([
            {"startLine": 0, "endLine": 3, "kind": "imports"},
            {"startLine": 5, "endLine": 9, "startCharacter": 4, "endCharacter": 1},
            {"startLine": 6, "endLine": 7, "kind": "comment", "collapsedText": "..."},
            {"startLine": 10, "endLine": 12, "kind": "region"},
            {"startLine": 13, "endLine": 15, "kind": "made-up"},
        ]));
        let kinds: Vec<_> = ranges.iter().map(|range| range.kind).collect();
        assert_eq!(
            kinds,
            [
                FoldingKind::Imports,
                FoldingKind::Other,
                FoldingKind::Comment,
                FoldingKind::Region,
                FoldingKind::Other,
            ]
        );
        assert_eq!((ranges[1].start_line, ranges[1].end_line), (5, 9));
    }

    #[test]
    fn ranges_of_one_line_are_dropped() {
        let ranges = parse(json!([
            {"startLine": 4, "endLine": 4},
            {"startLine": 4, "endLine": 5},
        ]));
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0].end_line, 5);
    }

    #[test]
    fn the_capability_may_be_a_flag_or_options() {
        let capabilities = |value| -> ServerCapabilities {
            serde_json::from_value(json!({ "foldingRangeProvider": value })).expect("caps")
        };
        assert!(supported(&capabilities(json!(true))));
        assert!(supported(&capabilities(json!({}))));
        assert!(!supported(&capabilities(json!(false))));
        assert!(!supported(&ServerCapabilities::default()));
    }
}
