//! The tooltip of a completion whose row cannot show all of it: a long
//! signature that the row cuts off, or documentation, which it never shows.

use vireo_ui::tip::Tip;

use crate::features::Completion;

/// How many characters of the menu's code font a row has room for, label and
/// detail together. An estimate for the menu's width, 420 pixels at 13 pixels
/// of text, that leans towards giving a tip too many rather than too few.
const ROW_COLUMNS: usize = 46;

/// The signature a row writes: the label, then the detail when it adds
/// something. A detail that opens with a bracket continues the label, as in
/// `push` followed by `(value: T)`; any other starts after a space.
fn signature(item: &Completion) -> String {
    let Some(detail) = item
        .detail
        .as_deref()
        .filter(|detail| *detail != item.label)
    else {
        return item.label.clone();
    };
    let joined = detail.starts_with(['(', '<', '[', ':']);
    format!("{}{}{detail}", item.label, if joined { "" } else { " " })
}

/// The documentation of `item`, when it has any to show.
fn documentation(item: &Completion) -> Option<&str> {
    item.documentation
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// The tip that shows `item` whole: its full signature in the code font,
/// wrapped, with the documentation under it and a button that copies the
/// signature. `None` when the row already shows everything there is.
pub(crate) fn completion_tip(item: &Completion) -> Option<Tip> {
    let signature = signature(item);
    let documentation = documentation(item);
    if documentation.is_none() && signature.chars().count() <= ROW_COLUMNS {
        return None;
    }
    let tip = Tip::new(signature.clone())
        .monospace()
        .copyable_as(signature);
    Some(match documentation {
        Some(text) => tip.detail(text.to_owned()),
        None => tip,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::CompletionKind;

    fn item(label: &str, detail: Option<&str>, documentation: Option<&str>) -> Completion {
        Completion {
            label: label.to_owned(),
            detail: detail.map(str::to_owned),
            documentation: documentation.map(str::to_owned),
            kind: CompletionKind::Function,
            filter_text: label.to_owned(),
            insert_text: label.to_owned(),
            replace: 0..0,
            tab_stops: Vec::new(),
        }
    }

    #[test]
    fn a_detail_continues_a_label_at_a_bracket_and_follows_it_otherwise() {
        assert_eq!(
            signature(&item("push", Some("(value: T)"), None)),
            "push(value: T)"
        );
        assert_eq!(
            signature(&item("map", Some("<U>(f: F)"), None)),
            "map<U>(f: F)"
        );
        assert_eq!(signature(&item("len", Some("usize"), None)), "len usize");
        assert_eq!(signature(&item("len", None, None)), "len");
        // A detail that only repeats the label adds nothing.
        assert_eq!(signature(&item("len", Some("len"), None)), "len");
    }

    #[test]
    fn a_short_signature_without_documentation_needs_no_tip() {
        assert!(completion_tip(&item("push", Some("(value: T)"), None)).is_none());
        assert!(completion_tip(&item("push", None, Some("   \n"))).is_none());
    }

    #[test]
    fn a_signature_longer_than_the_row_gets_a_tip() {
        let long = "(first: &HashMap<String, Vec<u8>>, second: Option<&str>)";
        assert!(long.chars().count() > ROW_COLUMNS);
        let tip = completion_tip(&item("merge", Some(long), None)).expect("cut off");
        assert_eq!(
            tip,
            Tip::new(format!("merge{long}"))
                .monospace()
                .copyable_as(format!("merge{long}"))
        );
        // Exactly what fits is not cut off.
        let fits = "x".repeat(ROW_COLUMNS);
        assert!(completion_tip(&item(&fits, None, None)).is_none());
        assert!(completion_tip(&item(&format!("{fits}x"), None, None)).is_some());
    }

    #[test]
    fn documentation_always_gets_a_tip_below_the_signature() {
        let tip = completion_tip(&item("len", Some("usize"), Some("  Returns the length.\n")))
            .expect("documented");
        let expected = Tip::new("len usize")
            .monospace()
            .copyable_as("len usize")
            .detail("Returns the length.");
        assert_eq!(tip, expected);
    }

    #[test]
    fn row_width_counts_characters_not_bytes() {
        // 46 wide characters are 138 bytes but fit the row.
        let wide = "é".repeat(ROW_COLUMNS);
        assert!(completion_tip(&item(&wide, None, None)).is_none());
    }
}
