//! Ranking the items of the completion menu against what was typed.
//!
//! The scoring is the fuzzy scorer every list of the picker shares (see [`vireo_search`]), so
//! that `hm` finds `HashMap` and `uor` finds `unwrap_or` here as it does there. A completion
//! asks for a little more than a list of labels does, since the word typed is the start of what
//! is wanted:
//!
//! - what was typed in full ranks first, then what starts with it, then the rest by how well
//!   the letters line up with the starts of words and humps;
//! - case does not rule anything out, but the same case ranks a little higher;
//! - the item a server preselected ranks above those that match as well as it does;
//! - what the server ranks the same is left in the order the server sorted it in, and the text
//!   that is matched is the server's filter text, not the label.

use std::cmp::Reverse;

use vireo_search::{Kind, Query, Scorer};

use super::{Completion, CompletionKind};

/// Added to an item whose filter text is what was typed, apart from case.
const EXACT: u32 = 4000;
/// Added to an item whose filter text starts with what was typed, apart from case. More than
/// letters that line up on word starts can earn, so a prefix is never outranked by another match.
const PREFIX: u32 = 2000;
/// Added when the typed letters are the item's own in case, too.
const SAME_CASE: u32 = 120;
/// Added to the item the server preselected: a few letters' worth, which settles a close call
/// but leaves a better match in front.
const PRESELECTED: u32 = 240;
/// What the entry of an abbreviation is given, which is for what is before the cursor as a
/// whole and not for the word that is being typed: more than any match can earn, so that it
/// stays first.
const ABBREVIATION: u32 = 1_000_000;

/// The items of `items` that match `typed`, best first. Items that rank the same stay in the
/// order they have, which is the order the server sorted them in. With nothing typed every item
/// is listed, the preselected one first.
pub(super) fn rank(items: &[Completion], typed: &str) -> Vec<usize> {
    let mut scorer = Scorer::new();
    // Smart case would turn what was typed in capitals into a demand for the same capitals.
    let lowered = typed.to_lowercase();
    let query = Query::new(&lowered);
    let mut ranked: Vec<(u32, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let score = score(&mut scorer, &query, typed, &lowered, item)?;
            Some((score, index))
        })
        .collect();
    // The sort is stable, so equal scores keep the server's order.
    ranked.sort_by_key(|&(score, _)| Reverse(score));
    ranked.into_iter().map(|(_, index)| index).collect()
}

/// How well `item` matches `typed`, `lowered` being its lower case, or `None` when it does not.
fn score(
    scorer: &mut Scorer,
    query: &Query,
    typed: &str,
    lowered: &str,
    item: &Completion,
) -> Option<u32> {
    if item.kind == CompletionKind::Emmet {
        return Some(ABBREVIATION);
    }
    let text = item.filter_text.as_str();
    let mut score = scorer.score(query, text, Kind::Text)?;
    if !lowered.is_empty() {
        let lower = text.to_lowercase();
        if lower == lowered {
            score += EXACT;
        } else if lower.starts_with(lowered) {
            score += PREFIX;
        }
        if text.starts_with(typed) {
            score += SAME_CASE;
        }
    }
    if item.preselect {
        score += PRESELECTED;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str) -> Completion {
        Completion {
            label: label.to_owned(),
            detail: None,
            documentation: None,
            kind: CompletionKind::Other,
            filter_text: label.to_owned(),
            insert_text: label.to_owned(),
            replace: 0..0,
            stops: Vec::new(),
            additional_edits: Vec::new(),
            resolve: None,
            preselect: false,
        }
    }

    fn items(labels: &[&str]) -> Vec<Completion> {
        labels.iter().map(|label| item(label)).collect()
    }

    /// The labels that match `typed`, best first.
    fn matching<'a>(list: &'a [Completion], typed: &str) -> Vec<&'a str> {
        rank(list, typed)
            .into_iter()
            .map(|index| list[index].label.as_str())
            .collect()
    }

    #[test]
    fn prefix_matches_come_before_fuzzy_ones() {
        let list = items(&["unwrap_or", "map", "as_mut", "Unwrap"]);
        assert_eq!(matching(&list, "un"), ["unwrap_or", "Unwrap"]);
        assert_eq!(matching(&list, "mu"), ["as_mut"]);
        assert_eq!(matching(&list, "zz"), Vec::<&str>::new());
        assert_eq!(rank(&list, ""), [0, 1, 2, 3]);
    }

    #[test]
    fn what_was_typed_in_full_comes_first_then_what_starts_with_it() {
        let list = items(&["format!", "format_args!", "for", "from_iter"]);
        assert_eq!(matching(&list, "for"), ["for", "format!", "format_args!"]);
        // Letters with some left out inside a word still match, after the prefixes.
        assert_eq!(
            matching(&list, "fo"),
            ["for", "format!", "format_args!", "from_iter"]
        );
    }

    #[test]
    fn a_prefix_outranks_letters_that_start_words() {
        // `gu` is two word starts of the first and the start of the second.
        let list = items(&["get_user_name", "gut_check"]);
        assert_eq!(matching(&list, "gu"), ["gut_check", "get_user_name"]);
    }

    #[test]
    fn the_starts_of_words_and_humps_are_what_letters_match_best() {
        let list = items(&["hashmap", "ham", "HashMap"]);
        assert_eq!(matching(&list, "hm")[0], "HashMap");
        let list = items(&["to_string", "toString", "stringify", "to_owned"]);
        assert_eq!(matching(&list, "ts"), ["to_string", "toString"]);
    }

    #[test]
    fn case_does_not_rule_anything_out_but_the_same_case_ranks_higher() {
        let list = items(&["unwrap", "Unwrap", "UNWRAP_ALL"]);
        assert_eq!(matching(&list, "Un"), ["Unwrap", "unwrap", "UNWRAP_ALL"]);
        assert_eq!(matching(&list, "un"), ["unwrap", "Unwrap", "UNWRAP_ALL"]);
        assert_eq!(matching(&list, "UN"), ["UNWRAP_ALL", "unwrap", "Unwrap"]);
    }

    #[test]
    fn items_that_rank_the_same_keep_the_servers_order() {
        let list = items(&["alpha", "beta", "gamma"]);
        assert_eq!(rank(&list, ""), [0, 1, 2]);
        let same = items(&["xa1", "xa2", "xa3"]);
        assert_eq!(rank(&same, "xa"), [0, 1, 2]);
    }

    #[test]
    fn the_filter_text_is_matched_and_the_label_is_not() {
        let mut call = item("println!(…)");
        call.filter_text = "println".to_owned();
        let list = [call, item("print_all")];
        assert_eq!(rank(&list, "println"), [0]);
        assert_eq!(rank(&list, "pri"), [0, 1]);
        assert_eq!(rank(&list, "…"), Vec::<usize>::new());
    }

    #[test]
    fn the_preselected_item_wins_a_close_call_but_not_a_better_match() {
        let mut best = item("value_of");
        best.preselect = true;
        let list = [item("value_at"), best, item("val")];
        // Nothing typed: it leads.
        assert_eq!(rank(&list, ""), [1, 0, 2]);
        // As good a match as the one before it, it goes first.
        assert_eq!(rank(&list, "value_"), [1, 0]);
        // `val` is typed in full, which no preselection outweighs.
        assert_eq!(rank(&list, "val"), [2, 1, 0]);
    }

    #[test]
    fn an_abbreviation_is_listed_first_whatever_was_typed() {
        let mut abbreviation = item("ul>li*3");
        abbreviation.kind = CompletionKind::Emmet;
        let list = [item("ul_exact"), abbreviation, item("ul>li*3x")];
        assert_eq!(rank(&list, "ul>li"), [1, 2]);
        assert_eq!(rank(&list, ""), [1, 0, 2]);
        assert_eq!(rank(&list, "zz"), [1]);
    }

    #[test]
    fn five_thousand_items_are_ranked_in_a_fraction_of_a_frame() {
        let labels: Vec<String> = (0..5_000)
            .map(|number| format!("method_{number}_with_a_long_name_{}", number % 37))
            .collect();
        let list: Vec<Completion> = labels.iter().map(|label| item(label)).collect();

        for typed in ["", "m", "mwal", "method_12"] {
            let started = std::time::Instant::now();
            let ranked = rank(&list, typed);
            eprintln!(
                "{:?} of 5,000 items for {typed:?}: {} match",
                started.elapsed(),
                ranked.len()
            );
            // A debug build is far slower than the one that is used.
            assert!(started.elapsed() < std::time::Duration::from_millis(400));
        }
    }
}
