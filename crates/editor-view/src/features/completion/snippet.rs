//! A snippet being filled in.
//!
//! Its tab stops are kept in place as the text around them changes. Tab and
//! Shift+Tab move between them; a stop that was written more than once
//! mirrors what is typed into its first place; a stop with choices offers
//! them as a list.

use std::ops::Range;

use vireo_editor_core::{Buffer, Edit, Expansion, TabStop, TextChange};
use vireo_ui::gpui::{Context, Window};

use super::{Completion, CompletionKind};
use crate::syntax::map_forward;
use crate::view::EditorView;

/// A snippet being filled in: its tab stops, kept in place as the text
/// changes, and the one the cursor is in.
pub(in crate::features) struct Snippet {
    stops: Vec<TabStop>,
    current: usize,
    /// Buffer version the stops refer to.
    version: u64,
}

/// Where a place of a snippet lies after `changes`: text typed at either edge
/// joins it, so an empty place grows with what is typed into it.
fn map_range(range: &Range<usize>, changes: &[TextChange]) -> Range<usize> {
    let mut start = range.start;
    for change in changes {
        if start == change.start {
            continue;
        }
        if start >= change.old_end {
            start = start - change.old_end + change.new_end;
        } else if start > change.start {
            start = change.start;
        }
    }
    start..map_forward(range.end, changes).max(start)
}

impl Snippet {
    fn new(stops: Vec<TabStop>, version: u64) -> Self {
        Self {
            stops,
            current: 0,
            version,
        }
    }

    /// Moves the stops through the edits made since they were placed; false
    /// when those can no longer be followed.
    fn follow(&mut self, buffer: &Buffer) -> bool {
        if self.version == buffer.version() {
            return true;
        }
        let Some(changes) = buffer.changes_since(self.version) else {
            return false;
        };
        for range in self.stops.iter_mut().flat_map(|stop| &mut stop.ranges) {
            *range = map_range(range, &changes);
        }
        self.version = buffer.version();
        true
    }

    /// Whether `head` is in the text of the snippet.
    fn holds(&self, head: usize) -> bool {
        let places = || self.stops.iter().flat_map(|stop| &stop.ranges);
        let start = places().map(|range| range.start).min();
        let end = places().map(|range| range.end).max();
        start
            .zip(end)
            .is_some_and(|(start, end)| (start..=end).contains(&head))
    }

    /// Whether `head` is in a place of the stop the cursor was moved to.
    fn at_current(&self, head: usize) -> bool {
        self.stops[self.current]
            .ranges
            .iter()
            .any(|range| range.start <= head && head <= range.end)
    }

    /// The edits that make the other places of the current stop say what the
    /// place under `head` says. Places that overlap it are left alone.
    fn mirror_edits(&self, buffer: &Buffer, head: usize) -> Vec<Edit> {
        let stop = &self.stops[self.current];
        let Some(source) = stop
            .ranges
            .iter()
            .find(|range| range.start <= head && head <= range.end)
        else {
            return Vec::new();
        };
        let text = buffer.slice(source.clone()).to_string();
        let mut edits: Vec<Edit> = Vec::new();
        for range in &stop.ranges {
            let apart = range.end <= source.start || source.end <= range.start;
            let free = edits
                .iter()
                .all(|edit| range.end <= edit.range.start || edit.range.end <= range.start);
            if range != source && apart && free && buffer.slice(range.clone()) != text.as_str() {
                edits.push(Edit {
                    range: range.clone(),
                    text: text.clone(),
                });
            }
        }
        edits
    }

    /// The places to outline, in the colors of a placeholder: the other stops
    /// Tab can reach or go back to, and the places that mirror the current
    /// one, but not the final cursor position.
    fn outlines(&self) -> Vec<Range<usize>> {
        let last = self.stops.len().saturating_sub(1);
        let mut outlines = Vec::new();
        for (index, stop) in self.stops.iter().enumerate() {
            if index == last {
                continue;
            }
            let skip = usize::from(index == self.current);
            outlines.extend(stop.ranges.iter().skip(skip).cloned());
        }
        outlines
    }
}

impl EditorView {
    /// Starts filling in the snippet whose `stops` were just inserted. The
    /// first is selected; it is the only one when there are no more, which
    /// leaves nothing to follow.
    pub(super) fn begin_snippet(&mut self, stops: Vec<TabStop>, cx: &mut Context<Self>) {
        let Some(first) = stops.first().cloned() else {
            return;
        };
        if stops.len() > 1 {
            let version = self.editor().buffer().version();
            self.features.snippet = Some(Snippet::new(stops, version));
        }
        self.offer_choices(&first, cx);
    }

    /// Inserts `expansion`, a snippet, in place of the selection and starts
    /// filling it in.
    pub fn insert_snippet(
        &mut self,
        expansion: Expansion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let replaced = self.editor().selections().newest().range();
        let item = Completion {
            label: String::new(),
            detail: None,
            documentation: None,
            kind: CompletionKind::Snippet,
            filter_text: String::new(),
            insert_text: expansion.text,
            replace: replaced.clone(),
            stops: expansion.stops,
            additional_edits: Vec::new(),
            resolve: None,
            preselect: false,
        };
        self.insert_item(&item, replaced, window, cx);
    }

    /// Moves to the next (or previous) tab stop of the snippet being filled
    /// in. Returns whether it did; the snippet ends when its last stop is
    /// reached, when the cursor has left the current stop, or when its
    /// stops can no longer be followed.
    pub(crate) fn step_snippet(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_snippet();
        let Some(mut snippet) = self.features.snippet.take() else {
            return false;
        };
        let head = self.editor().selections().newest().head;
        if !snippet.at_current(head) {
            return false;
        }
        let next = if forward {
            snippet.current + 1
        } else if let Some(previous) = snippet.current.checked_sub(1) {
            previous
        } else {
            // Already at the first stop: stay there.
            self.features.snippet = Some(snippet);
            return true;
        };
        let Some(stop) = snippet.stops.get(next).cloned() else {
            return false;
        };
        let place = stop.primary();
        self.apply(window, cx, |editor| {
            editor.set_cursor(place.start, false);
            editor.set_cursor(place.end, true);
        });
        snippet.current = next;
        if next + 1 < snippet.stops.len() {
            self.features.snippet = Some(snippet);
        }
        self.offer_choices(&stop, cx);
        true
    }

    /// Moves the snippet's stops through the edits made since they were
    /// placed. The snippet ends when they cannot be followed or the cursor
    /// has left it.
    pub(crate) fn sync_snippet(&mut self) {
        let Some(mut snippet) = self.features.snippet.take() else {
            return;
        };
        let head = self.editor().selections().newest().head;
        if snippet.follow(&self.editor().buffer()) && snippet.holds(head) {
            self.features.snippet = Some(snippet);
        }
    }

    /// Makes the places that mirror the stop the cursor is in say what that
    /// place says, after an edit.
    pub(crate) fn update_mirrors(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.sync_snippet();
        let Some(snippet) = &self.features.snippet else {
            return;
        };
        if self.editor().selections().len() != 1 {
            return;
        }
        let head = self.editor().selections().newest().head;
        let edits = snippet.mirror_edits(&self.editor().buffer(), head);
        if !edits.is_empty() {
            self.apply(window, cx, |editor| {
                editor.apply_edits_with_typing(edits);
            });
        }
    }

    /// The places of the snippet being filled in to outline: the stops Tab
    /// has yet to reach or can go back to, and what mirrors the current one.
    pub(crate) fn snippet_placeholders(&self) -> Vec<Range<usize>> {
        self.features
            .snippet
            .as_ref()
            .map(Snippet::outlines)
            .unwrap_or_default()
    }

    /// Stops following the snippet being filled in.
    pub(crate) fn end_snippet(&mut self) -> bool {
        self.features.snippet.take().is_some()
    }

    /// Offers the options of a stop that has them as a list, with the
    /// stop's text, the first option, selected in the text.
    fn offer_choices(&mut self, stop: &TabStop, cx: &mut Context<Self>) {
        if stop.choices.len() < 2 {
            return;
        }
        let place = stop.primary();
        let items = stop
            .choices
            .iter()
            .map(|option| Completion {
                label: option.clone(),
                detail: None,
                documentation: None,
                kind: CompletionKind::Constant,
                filter_text: option.clone(),
                insert_text: option.clone(),
                replace: place.clone(),
                stops: Vec::new(),
                additional_edits: Vec::new(),
                resolve: None,
                preselect: false,
            })
            .collect();
        self.show_menu(items, (place.start, false, false), cx);
    }
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::{Edit, TabStop};

    use super::*;

    fn stop(ranges: &[Range<usize>]) -> TabStop {
        TabStop {
            ranges: ranges.to_vec(),
            choices: Vec::new(),
        }
    }

    fn typed(at: usize, len: usize) -> TextChange {
        TextChange {
            start: at,
            old_end: at,
            new_end: at + len,
            start_point: vireo_editor_core::Point { row: 0, column: at },
            old_end_point: vireo_editor_core::Point { row: 0, column: at },
            new_end_point: vireo_editor_core::Point {
                row: 0,
                column: at + len,
            },
        }
    }

    fn apply(buffer: &mut Buffer, edits: Vec<Edit>) {
        buffer.edit(edits).expect("valid");
    }

    #[test]
    fn typing_into_a_stop_grows_it() {
        assert_eq!(map_range(&(4..4), &[typed(4, 3)]), 4..7);
        assert_eq!(map_range(&(4..6), &[typed(1, 2)]), 6..8);
        assert_eq!(map_range(&(4..6), &[typed(9, 2)]), 4..6);
    }

    #[test]
    fn the_stops_follow_the_edits_made_since_they_were_placed() {
        let mut buffer = Buffer::new("a  b  ");
        let mut snippet = Snippet::new(
            vec![stop(&[1..1, 4..4]), TabStop::at(6..6)],
            buffer.version(),
        );
        apply(
            &mut buffer,
            vec![Edit {
                range: 1..1,
                text: "xyz".to_owned(),
            }],
        );
        assert!(snippet.follow(&buffer));
        // The edit joined the first place, and pushed the others along.
        assert_eq!(snippet.stops[0].ranges, [1..4, 7..7]);
        assert_eq!(snippet.stops[1].primary(), 9..9);
        assert!(snippet.holds(5));
        assert!(!snippet.holds(10));
        assert!(snippet.at_current(2));
        assert!(!snippet.at_current(9));
    }

    #[test]
    fn mirrors_say_what_the_first_place_says() {
        let buffer = Buffer::new("let foo = foo; let a = xx;");
        let snippet = Snippet::new(
            vec![stop(&[4..7, 10..13]), TabStop::at(15..15)],
            buffer.version(),
        );
        // Both say `foo`: nothing to do.
        assert_eq!(snippet.mirror_edits(&buffer, 7), []);

        let mut typed = Buffer::new("let food = foo; ");
        let snippet = Snippet::new(vec![stop(&[4..8, 11..14])], typed.version());
        let edits = snippet.mirror_edits(&typed, 8);
        assert_eq!(
            edits,
            [Edit {
                range: 11..14,
                text: "food".to_owned()
            }]
        );
        apply(&mut typed, edits);
        assert_eq!(typed.rope().to_string(), "let food = food; ");
    }

    #[test]
    fn the_place_under_the_cursor_is_the_one_copied() {
        // The cursor is in the second place: the first is made to match it.
        let buffer = Buffer::new("a b ab");
        let snippet = Snippet::new(vec![stop(&[0..1, 4..6])], buffer.version());
        let edits = snippet.mirror_edits(&buffer, 5);
        assert_eq!(
            edits,
            [Edit {
                range: 0..1,
                text: "ab".to_owned()
            }]
        );
        // Away from every place, nothing is copied.
        assert_eq!(snippet.mirror_edits(&buffer, 3), []);
    }

    #[test]
    fn places_that_touch_the_one_being_edited_are_left_alone() {
        let buffer = Buffer::new("abcd");
        let snippet = Snippet::new(vec![stop(&[0..2, 1..3, 3..4])], buffer.version());
        let edits = snippet.mirror_edits(&buffer, 1);
        // `1..3` overlaps `0..2`; `3..4` is apart and gets the text.
        assert_eq!(
            edits,
            [Edit {
                range: 3..4,
                text: "ab".to_owned()
            }]
        );
    }

    #[test]
    fn mirrors_and_the_other_stops_are_outlined_but_not_the_last() {
        let mut snippet = Snippet::new(
            vec![stop(&[0..1, 5..6]), stop(&[2..3, 7..8]), TabStop::at(9..9)],
            0,
        );
        // At the first stop: its mirror and the second stop's places.
        assert_eq!(snippet.outlines(), [5..6, 2..3, 7..8]);
        snippet.current = 1;
        assert_eq!(snippet.outlines(), [0..1, 5..6, 7..8]);
    }
}
