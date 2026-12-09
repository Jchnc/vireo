//! What accepting a completion changes in the text: the item's own text,
//! lined up with the line it goes into, and the edits the server wants made
//! along with it, such as the `use` line of an auto-import.

use std::ops::Range;

use vireo_editor_core::{Edit, TabStop};

use super::Completion;

/// The edits that accepting an item makes, and where its text lands.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Insertion {
    /// Every edit, to be made together as one undo step.
    pub edits: Vec<Edit>,
    /// The item's text, as indented for its line.
    pub text: String,
    /// Where `text` starts once all the edits are made.
    pub at: usize,
    /// The tab stops of the snippet, as places in the text once all the
    /// edits are made.
    pub stops: Vec<TabStop>,
}

/// The insertion of `item` in place of `replaced`. Lines after the first of
/// the item's text start with `base`, the indentation of the line it goes
/// into, and tabs are `unit`. An extra edit that overlaps `replaced` cannot
/// be made together with it and is left out.
///
/// Edits at the same place are made in the order of `edits`, which puts the
/// item's own first.
pub(super) fn plan(item: &Completion, replaced: Range<usize>, base: &str, unit: &str) -> Insertion {
    let (text, stops) = indent_insertion(&item.insert_text, &item.stops, base, unit);
    let mut edits = vec![Edit {
        range: replaced.clone(),
        text: text.clone(),
    }];
    // How far edits before the item's text push it.
    let mut shift = 0_isize;
    for extra in &item.additional_edits {
        let range = &extra.range;
        let overlaps = range.start < replaced.end && replaced.start < range.end;
        let inside = replaced.start < range.start && range.start < replaced.end;
        if overlaps || inside {
            continue;
        }
        // An empty insert at an empty `replaced` ties with it, and the tie
        // keeps the order given, so that text follows the item's.
        let after_item = range.is_empty() && replaced.is_empty() && range.start == replaced.start;
        if range.end <= replaced.start && !after_item {
            shift += extra.text.len().cast_signed() - range.len().cast_signed();
        }
        edits.push(extra.clone());
    }
    let at = replaced.start.saturating_add_signed(shift);
    let stops = stops
        .into_iter()
        .map(|stop| TabStop {
            ranges: stop
                .ranges
                .into_iter()
                .map(|range| at + range.start..at + range.end)
                .collect(),
            choices: stop.choices,
        })
        .collect();
    Insertion {
        edits,
        text,
        at,
        stops,
    }
}

/// The text `item` puts in the document, as the panel beside the menu shows it: tabs
/// are `unit`, the way [`plan`] makes them, and lines are as far in as they are from
/// the first one.
pub(super) fn preview(item: &Completion, unit: &str) -> String {
    indent_insertion(&item.insert_text, &item.stops, "", unit).0
}

/// `text` with `base` added after each line break and tabs turned into
/// `unit`, with `stops` (places in `text`) moved to match.
fn indent_insertion(
    text: &str,
    stops: &[TabStop],
    base: &str,
    unit: &str,
) -> (String, Vec<TabStop>) {
    if !text.contains(['\n', '\t']) {
        return (text.to_owned(), stops.to_vec());
    }
    let mut out = String::with_capacity(text.len() + base.len() * 4);
    // Where each byte of `text`, and its end, lands in `out`.
    let mut moved = Vec::with_capacity(text.len() + 1);
    for c in text.chars() {
        for _ in 0..c.len_utf8() {
            moved.push(out.len());
        }
        match c {
            '\n' => {
                out.push('\n');
                out.push_str(base);
            }
            '\t' => out.push_str(unit),
            c => out.push(c),
        }
    }
    moved.push(out.len());
    let at = |offset: usize| moved.get(offset).copied().unwrap_or(out.len());
    let stops = stops
        .iter()
        .map(|stop| TabStop {
            ranges: stop
                .ranges
                .iter()
                .map(|range| at(range.start)..at(range.end))
                .collect(),
            choices: stop.choices.clone(),
        })
        .collect();
    (out, stops)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::CompletionKind;

    fn item(text: &str, extra: Vec<Edit>) -> Completion {
        Completion {
            label: text.to_owned(),
            detail: None,
            documentation: None,
            kind: CompletionKind::Other,
            filter_text: text.to_owned(),
            insert_text: text.to_owned(),
            replace: 0..0,
            stops: Vec::new(),
            additional_edits: extra,
            resolve: None,
            preselect: false,
        }
    }

    fn edit(range: Range<usize>, text: &str) -> Edit {
        Edit {
            range,
            text: text.to_owned(),
        }
    }

    fn stop(ranges: &[Range<usize>]) -> TabStop {
        TabStop {
            ranges: ranges.to_vec(),
            choices: Vec::new(),
        }
    }

    #[test]
    fn snippets_line_up_with_their_line() {
        let stops = [TabStop::at(4..5), TabStop::at(14..18)];
        let (text, stops) = indent_insertion("for x in y {\n\tbody\n}", &stops, "    ", "    ");
        assert_eq!(text, "for x in y {\n        body\n    }");
        assert_eq!(&text[stops[0].primary()], "x");
        assert_eq!(&text[stops[1].primary()], "body");
        let (text, stops) =
            indent_insertion("plain", &[TabStop::at(0..1), TabStop::at(5..5)], "  ", "\t");
        assert_eq!(
            (text.as_str(), stops),
            ("plain", vec![TabStop::at(0..1), TabStop::at(5..5)])
        );
    }

    #[test]
    fn every_place_of_a_stop_and_its_choices_move_with_the_text() {
        let mirrored = TabStop {
            ranges: vec![3..4, 6..7],
            choices: vec!["a".to_owned(), "b".to_owned()],
        };
        let (text, stops) = indent_insertion("{\n\ta\n\ta}", &[mirrored], "  ", "    ");
        assert_eq!(text, "{\n      a\n      a}");
        assert_eq!(stops[0].ranges, [8..9, 16..17]);
        assert_eq!(&text[stops[0].ranges[0].clone()], "a");
        assert_eq!(&text[stops[0].ranges[1].clone()], "a");
        assert_eq!(stops[0].choices, ["a", "b"]);
    }

    #[test]
    fn an_item_alone_replaces_the_word() {
        let insertion = plan(&item("push", Vec::new()), 10..13, "", "");
        assert_eq!(insertion.edits, [edit(10..13, "push")]);
        assert_eq!((insertion.text.as_str(), insertion.at), ("push", 10));
        assert_eq!(insertion.stops, Vec::<TabStop>::new());
    }

    #[test]
    fn extra_edits_are_made_with_it_and_push_it_along() {
        // An import at the top of the file, and a line break after it.
        let item = item(
            "HashMap",
            vec![edit(0..0, "use std::collections::HashMap;\n")],
        );
        let insertion = plan(&item, 40..42, "", "");
        assert_eq!(insertion.edits.len(), 2);
        assert_eq!(insertion.edits[0], edit(40..42, "HashMap"));
        assert_eq!(
            insertion.edits[1],
            edit(0..0, "use std::collections::HashMap;\n")
        );
        // The word moved by the length of the import.
        assert_eq!(insertion.at, 40 + 31);
    }

    #[test]
    fn an_insert_at_an_empty_replace_range_lands_after_the_item() {
        // Edits sort by start and then end, and a tie keeps the order they
        // were given in, so the item's own edit comes first and the extra
        // text follows it: nothing pushes the item along.
        let item = item("x", vec![edit(20..20, "y")]);
        let insertion = plan(&item, 20..20, "", "");
        assert_eq!(insertion.edits, [edit(20..20, "x"), edit(20..20, "y")]);
        assert_eq!(insertion.at, 20);
    }

    #[test]
    fn an_insert_at_the_start_of_a_word_comes_before_the_item() {
        // Its range sorts ahead of the longer one of the word.
        let item = item("x", vec![edit(20..20, "y")]);
        assert_eq!(plan(&item, 20..22, "", "").at, 21);
    }

    #[test]
    fn a_shorter_replacement_pulls_the_item_back() {
        let item = item("x", vec![edit(2..8, "")]);
        assert_eq!(plan(&item, 20..22, "", "").at, 14);
    }

    #[test]
    fn edits_after_the_item_do_not_move_it() {
        let item = item("x", vec![edit(30..30, ";")]);
        let insertion = plan(&item, 20..22, "", "");
        assert_eq!(insertion.at, 20);
        assert_eq!(insertion.edits.len(), 2);
    }

    #[test]
    fn edits_that_overlap_the_word_are_left_out() {
        let extra = vec![edit(18..21, "a"), edit(21..21, "b"), edit(22..22, "c")];
        let insertion = plan(&item("x", extra), 20..22, "", "");
        // The overlapping one and the one inside go; touching ones stay.
        assert_eq!(insertion.edits.len(), 2);
        assert_eq!(insertion.edits[1], edit(22..22, "c"));
        assert_eq!(insertion.at, 20);
    }

    #[test]
    fn stops_follow_the_text_to_where_it_lands() {
        let mut snippet = item("f()", vec![edit(0..0, "use a;\n")]);
        snippet.stops = vec![TabStop::at(2..2), stop(&[3..3, 3..3])];
        let insertion = plan(&snippet, 10..11, "", "");
        assert_eq!(insertion.at, 17);
        assert_eq!(
            insertion.stops,
            [TabStop::at(19..19), stop(&[20..20, 20..20])]
        );
    }
}
