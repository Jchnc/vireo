//! Growing the selections to the text around them, and back.

use std::ops::Range;

use ropey::Rope;

use super::Editor;
use crate::movement;
use crate::selection::Selection;

/// Where the selections were: `(anchor, head)` of each, and which is the newest.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    ranges: Vec<(usize, usize)>,
    newest: usize,
}

/// The selections an editor had before each time they grew, so that shrinking
/// goes back through them.
///
/// It forgets them once the selections are changed by anything else, or the
/// text is.
#[derive(Debug, Default, Clone)]
pub struct SelectionHistory {
    /// The selections before each growth, the oldest first.
    before: Vec<Snapshot>,
    /// The selections and the text version after the last growth or shrink.
    latest: Option<(Snapshot, u64)>,
}

impl SelectionHistory {
    /// Whether `editor` is as the last growth or shrink left it.
    fn follows(&self, editor: &Editor) -> bool {
        self.latest.as_ref().is_some_and(|(snapshot, version)| {
            *version == editor.shared.buffer().version() && *snapshot == editor.snapshot()
        })
    }
}

impl Editor {
    /// Grows each selection to the next larger range that `around` offers, the
    /// word it is in first, and remembers the selections in `history`. Returns
    /// whether any selection grew.
    ///
    /// `around` is given the text and a range, and answers with the smallest
    /// range of the syntax that holds it and is larger, if there is one.
    pub fn expand_selection(
        &mut self,
        history: &mut SelectionHistory,
        around: impl Fn(&Rope, Range<usize>) -> Option<Range<usize>>,
    ) -> bool {
        if !history.follows(self) {
            history.before.clear();
        }
        let before = self.snapshot();
        let guard = self.shared.rope();
        let mut grew = false;
        let ranges: Vec<(usize, usize)> = self
            .selections
            .iter()
            .map(|selection| {
                let range = selection.range();
                let larger =
                    movement::word_around_with(&guard, &range, &self.settings.typing.word_chars)
                        .or_else(|| around(&guard, range.clone()))
                        .filter(|larger| larger.start <= range.start && range.end <= larger.end);
                grew |= larger.is_some();
                match larger {
                    Some(larger) if selection.is_reversed() => (larger.end, larger.start),
                    Some(larger) => (larger.start, larger.end),
                    None => (selection.anchor, selection.head),
                }
            })
            .collect();
        drop(guard);
        if !grew {
            return false;
        }
        history.before.push(before);
        self.restore_selections(&ranges, self.selections.newest_index());
        history.latest = Some((self.snapshot(), self.shared.buffer().version()));
        true
    }

    /// Goes back to the selections before the last [`Editor::expand_selection`]
    /// of `history`. Returns whether there were any to go back to.
    pub fn shrink_selection(&mut self, history: &mut SelectionHistory) -> bool {
        if !history.follows(self) {
            history.before.clear();
            return false;
        }
        let Some(before) = history.before.pop() else {
            return false;
        };
        self.restore_selections(&before.ranges, before.newest);
        history.latest = Some((self.snapshot(), self.shared.buffer().version()));
        true
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            ranges: self
                .selections
                .iter()
                .map(|Selection { anchor, head, .. }| (*anchor, *head))
                .collect(),
            newest: self.selections.newest_index(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{editor, render};
    use super::*;

    /// Grows to the smallest of the nested `ranges` that is larger than the one given.
    fn nested(
        ranges: &'static [Range<usize>],
    ) -> impl Fn(&Rope, Range<usize>) -> Option<Range<usize>> {
        move |_, range| {
            ranges
                .iter()
                .filter(|larger| {
                    larger.start <= range.start && range.end <= larger.end && **larger != range
                })
                .min_by_key(|larger| larger.len())
                .cloned()
        }
    }

    // `call(first, second);` with the argument list at 4..19.
    const CALL: &[Range<usize>] = &[5..18, 4..19, 0..19, 0..20];

    fn expanded(marked: &str, times: usize) -> String {
        let mut e = editor(marked);
        let mut history = SelectionHistory::default();
        for _ in 0..times {
            e.expand_selection(&mut history, nested(CALL));
        }
        render(&e)
    }

    #[test]
    fn a_cursor_grows_to_its_word_first_and_then_by_the_syntax() {
        let text = "call(fir|st, second);";
        assert_eq!(expanded(text, 1), "call({first}, second);");
        assert_eq!(expanded(text, 2), "call({first, second});");
        assert_eq!(expanded(text, 3), "call{(first, second)};");
        assert_eq!(expanded(text, 4), "{call(first, second)};");
        assert_eq!(expanded(text, 5), "{call(first, second);}");
        assert_eq!(expanded(text, 6), "{call(first, second);}");
    }

    #[test]
    fn a_cursor_at_the_end_of_a_word_is_in_it() {
        assert_eq!(
            expanded("call(first|, second);", 1),
            "call({first}, second);"
        );
    }

    #[test]
    fn a_selection_of_part_of_a_word_grows_to_the_word() {
        assert_eq!(
            expanded("call(f{ir}st, second);", 1),
            "call({first}, second);"
        );
    }

    #[test]
    fn a_reversed_selection_stays_reversed() {
        assert_eq!(
            expanded("call(<first>, second);", 1),
            "call(<first, second>);"
        );
    }

    #[test]
    fn every_selection_grows_on_its_own() {
        assert_eq!(
            expanded("call(fir|st, sec|ond);", 1),
            "call({first}, {second});"
        );
        // Both grow into the arguments, which are one range, so they merge.
        assert_eq!(
            expanded("call(fir|st, sec|ond);", 2),
            "call({first, second});"
        );
    }

    #[test]
    fn shrinking_goes_back_through_the_selections_before() {
        let mut e = editor("call(fir|st, second);");
        let mut history = SelectionHistory::default();
        for _ in 0..3 {
            assert!(e.expand_selection(&mut history, nested(CALL)));
        }
        assert_eq!(render(&e), "call{(first, second)};");
        for expected in [
            "call({first, second});",
            "call({first}, second);",
            "call(fir|st, second);",
        ] {
            assert!(e.shrink_selection(&mut history));
            assert_eq!(render(&e), expected);
        }
        assert!(!e.shrink_selection(&mut history));
    }

    #[test]
    fn shrinking_restores_every_cursor() {
        let mut e = editor("call(fir|st, sec|ond);");
        let mut history = SelectionHistory::default();
        e.expand_selection(&mut history, nested(CALL));
        e.expand_selection(&mut history, nested(CALL));
        assert!(e.shrink_selection(&mut history));
        assert_eq!(render(&e), "call({first}, {second});");
        assert!(e.shrink_selection(&mut history));
        assert_eq!(render(&e), "call(fir|st, sec|ond);");
    }

    #[test]
    fn moving_the_selections_forgets_the_history() {
        let mut e = editor("call(fir|st, second);");
        let mut history = SelectionHistory::default();
        e.expand_selection(&mut history, nested(CALL));
        e.set_cursor(0, false);
        assert!(!e.shrink_selection(&mut history));
        assert_eq!(render(&e), "|call(first, second);");
        // Growing again starts a history of its own.
        e.set_cursor(7, false);
        e.expand_selection(&mut history, nested(CALL));
        assert!(e.shrink_selection(&mut history));
        assert_eq!(render(&e), "call(fi|rst, second);");
    }

    #[test]
    fn editing_the_text_forgets_the_history() {
        let mut e = editor("call(fir|st, second);");
        let mut history = SelectionHistory::default();
        e.expand_selection(&mut history, nested(CALL));
        e.insert("x");
        assert!(!e.shrink_selection(&mut history));
    }

    #[test]
    fn nothing_grows_where_the_syntax_offers_nothing() {
        let mut e = editor("  |  ");
        let mut history = SelectionHistory::default();
        assert!(!e.expand_selection(&mut history, nested(&[])));
        assert!(!e.shrink_selection(&mut history));
        assert_eq!(render(&e), "  |  ");
    }
}
