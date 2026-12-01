//! Selections: one or more anchor/head ranges kept sorted and disjoint.

use std::ops::Range;
use std::slice;

use ropey::Rope;

use crate::buffer::TextChange;
use crate::movement;

/// A caret (`head`) with the other end of the selection (`anchor`).
///
/// An empty selection is a plain cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    /// The fixed end of the selection.
    pub anchor: usize,
    /// The moving end; where the caret is drawn.
    pub head: usize,
    /// Display column remembered across vertical moves.
    pub goal: Option<usize>,
}

impl Selection {
    /// An empty selection at `offset`.
    pub fn cursor(offset: usize) -> Self {
        Self::new(offset, offset)
    }

    /// A selection from `anchor` to `head` without a goal column.
    pub fn new(anchor: usize, head: usize) -> Self {
        Self {
            anchor,
            head,
            goal: None,
        }
    }

    /// The covered offsets in ascending order.
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    /// Whether the selection covers no text.
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// Whether the head is before the anchor.
    pub fn is_reversed(&self) -> bool {
        self.head < self.anchor
    }

    /// Drops the anchor so the selection becomes a cursor at the head.
    pub fn collapse_to_head(&mut self) {
        self.anchor = self.head;
    }
}

/// A cursor movement applied by [`Selections::move_cursors`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// One grapheme back.
    Left,
    /// One grapheme forward.
    Right,
    /// To the previous word start.
    WordLeft,
    /// To the next word end.
    WordRight,
    /// One line up, keeping the goal column.
    Up,
    /// One line down, keeping the goal column.
    Down,
    /// To the start of the line.
    LineStart,
    /// To the end of the line.
    LineEnd,
    /// To the first non-whitespace character, then the line start.
    SmartHome,
    /// To the start of the document.
    DocumentStart,
    /// To the end of the document.
    DocumentEnd,
}

/// A non-empty, sorted set of disjoint selections with one marked newest.
///
/// After every change, selections that overlap or touch are merged into one
/// covering both. The merged selection keeps the direction and goal column of
/// the one that starts later (an empty selection counts as forward). Two cursors at the
/// same offset therefore collapse to one. The newest marker follows its
/// selection through merges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selections {
    items: Vec<Selection>,
    newest: usize,
}

#[allow(clippy::len_without_is_empty, reason = "a set is never empty")]
impl Selections {
    /// A set holding only `selection`, which is the newest.
    pub fn single(selection: Selection) -> Self {
        Self {
            items: vec![selection],
            newest: 0,
        }
    }

    /// Selections in ascending order.
    pub fn iter(&self) -> slice::Iter<'_, Selection> {
        self.items.iter()
    }

    /// Number of selections; at least one.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// The most recently added selection.
    pub fn newest(&self) -> &Selection {
        &self.items[self.newest]
    }

    /// Index of [`Selections::newest`] in iteration order.
    pub fn newest_index(&self) -> usize {
        self.newest
    }

    /// Adds `selection`, making it the newest.
    pub fn add(&mut self, selection: Selection) {
        let mut items = std::mem::take(&mut self.items);
        items.push(selection);
        let newest = items.len() - 1;
        *self = Self::normalized(items, newest);
    }

    /// Replaces everything with `selections`; the last one becomes the newest.
    ///
    /// An empty vector is ignored because a set cannot be empty.
    pub fn set(&mut self, selections: Vec<Selection>) {
        if let Some(newest) = selections.len().checked_sub(1) {
            *self = Self::normalized(selections, newest);
        }
    }

    /// Replaces each selection with `f(selection)` and re-normalizes.
    pub fn map(&mut self, mut f: impl FnMut(&Selection) -> Selection) {
        let items = self.items.iter().map(&mut f).collect();
        *self = Self::normalized(items, self.newest);
    }

    /// Limits every offset to `len` after the text shrank.
    pub fn clamp(&mut self, len: usize) {
        self.map(|s| Selection {
            anchor: s.anchor.min(len),
            head: s.head.min(len),
            goal: s.goal,
        });
    }

    /// Moves selections through `edits` so they stay attached to the same text.
    ///
    /// Each edit is `(replaced range, inserted length)` with ranges in
    /// pre-edit coordinates, sorted and disjoint. A selection boundary inside
    /// a replaced range moves to the end of the inserted text. A cursor at a
    /// pure insertion point ends up after the inserted text, while a non-empty
    /// selection does not grow to include text inserted at its edges. Goal
    /// columns are dropped because the text above them may have changed.
    pub fn transform_ranges(&mut self, edits: &[(Range<usize>, usize)]) {
        self.map(|s| {
            let range = s.range();
            let cursor = range.is_empty();
            let start = map_offset(range.start, edits, true);
            let end = map_offset(range.end, edits, cursor);
            if s.is_reversed() {
                Selection::new(end, start)
            } else {
                Selection::new(start, end)
            }
        });
    }

    /// Moves selections through `changes` made by someone else, in the order
    /// they were applied, each against the text the one before left. The
    /// rules are those of [`Selections::transform_ranges`].
    pub fn follow(&mut self, changes: &[TextChange]) {
        for change in changes {
            let range = change.start..change.old_end;
            self.transform_ranges(&[(range, change.new_end - change.start)]);
        }
    }

    /// Applies `motion` to every selection.
    ///
    /// With `extend` only the head moves. Without it, Left and Right collapse
    /// a non-empty selection to its start or end, and every other motion
    /// collapses to the moved head. The goal column survives only Up and Down.
    pub fn move_cursors(&mut self, rope: &Rope, motion: Motion, extend: bool, tab_width: usize) {
        self.move_cursors_with(rope, motion, extend, tab_width, &[]);
    }

    /// [`Selections::move_cursors`] with `words` as characters that belong to words, for the
    /// word motions.
    pub fn move_cursors_with(
        &mut self,
        rope: &Rope,
        motion: Motion,
        extend: bool,
        tab_width: usize,
        words: &[char],
    ) {
        self.map(|s| moved(s, rope, motion, extend, tab_width, words));
    }

    /// Moves every head with `step`, which takes a head and its goal column
    /// and returns the new head and goal, for vertical moves the caller lays
    /// out itself, such as through wrapped rows. With `extend` only the head
    /// moves; otherwise each selection collapses to its new head.
    pub fn move_heads(
        &mut self,
        extend: bool,
        mut step: impl FnMut(usize, Option<usize>) -> (usize, usize),
    ) {
        self.map(|s| {
            let (head, goal) = step(s.head, s.goal);
            Selection {
                anchor: if extend { s.anchor } else { head },
                head,
                goal: Some(goal),
            }
        });
    }

    /// Replaces the set with one selection covering the whole text.
    pub fn select_all(&mut self, rope: &Rope) {
        *self = Self::single(Selection::new(0, rope.len_bytes()));
    }

    /// Replaces the set with the word (or run of punctuation or whitespace) at `offset`.
    pub fn select_word_at(&mut self, rope: &Rope, offset: usize) {
        self.select_word_at_with(rope, offset, &[]);
    }

    /// [`Selections::select_word_at`] with `words` as characters that belong to words.
    pub fn select_word_at_with(&mut self, rope: &Rope, offset: usize, words: &[char]) {
        let range = movement::word_range_with(rope, offset, words);
        *self = Self::single(Selection::new(range.start, range.end));
    }

    fn normalized(items: Vec<Selection>, newest: usize) -> Self {
        let mut tagged: Vec<(Selection, bool)> = items
            .into_iter()
            .enumerate()
            .map(|(i, s)| (s, i == newest))
            .collect();
        tagged.sort_by_key(|(s, _)| {
            let range = s.range();
            (range.start, range.end)
        });

        let mut merged: Vec<Selection> = Vec::with_capacity(tagged.len());
        let mut newest = 0;
        for (selection, is_newest) in tagged {
            let range = selection.range();
            if let Some(last) = merged.last_mut()
                && range.start <= last.range().end
            {
                let start = last.range().start;
                let end = last.range().end.max(range.end);
                *last = Selection {
                    goal: selection.goal,
                    ..if selection.is_reversed() {
                        Selection::new(end, start)
                    } else {
                        Selection::new(start, end)
                    }
                };
                if is_newest {
                    newest = merged.len() - 1;
                }
            } else {
                if is_newest {
                    newest = merged.len();
                }
                merged.push(selection);
            }
        }
        Self {
            items: merged,
            newest,
        }
    }
}

impl<'a> IntoIterator for &'a Selections {
    type Item = &'a Selection;
    type IntoIter = slice::Iter<'a, Selection>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

fn map_offset(offset: usize, edits: &[(Range<usize>, usize)], after_insertion: bool) -> usize {
    let mut added = 0;
    let mut removed = 0;
    for (range, inserted) in edits {
        if offset < range.start {
            break;
        }
        if offset == range.start {
            if range.is_empty() && after_insertion {
                added += inserted;
            }
            break;
        }
        if offset < range.end {
            return range.start + inserted + added - removed;
        }
        added += inserted;
        removed += range.len();
    }
    offset + added - removed
}

fn moved(
    selection: &Selection,
    rope: &Rope,
    motion: Motion,
    extend: bool,
    tab_width: usize,
    words: &[char],
) -> Selection {
    let range = selection.range();
    let collapsing = !extend && !selection.is_empty();
    let head = selection.head;
    let (head, goal) = match motion {
        Motion::Left if collapsing => (range.start, None),
        Motion::Right if collapsing => (range.end, None),
        Motion::Left => (movement::prev_grapheme(rope, head), None),
        Motion::Right => (movement::next_grapheme(rope, head), None),
        Motion::WordLeft => (movement::prev_word_start_with(rope, head, words), None),
        Motion::WordRight => (movement::next_word_end_with(rope, head, words), None),
        Motion::Up => {
            let (offset, goal) = movement::move_up(rope, head, selection.goal, tab_width);
            (offset, Some(goal))
        }
        Motion::Down => {
            let (offset, goal) = movement::move_down(rope, head, selection.goal, tab_width);
            (offset, Some(goal))
        }
        Motion::LineStart => (movement::line_start(rope, head), None),
        Motion::LineEnd => (movement::line_end(rope, head), None),
        Motion::SmartHome => (movement::smart_home(rope, head), None),
        Motion::DocumentStart => (movement::document_start(), None),
        Motion::DocumentEnd => (movement::document_end(rope), None),
    };
    Selection {
        anchor: if extend { selection.anchor } else { head },
        head,
        goal,
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn sel(anchor: usize, head: usize) -> Selection {
        Selection::new(anchor, head)
    }

    fn pairs(selections: &Selections) -> Vec<(usize, usize)> {
        selections.iter().map(|s| (s.anchor, s.head)).collect()
    }

    fn assert_invariants(selections: &Selections) {
        assert!(selections.newest_index() < selections.len());
        for pair in selections.iter().collect::<Vec<_>>().windows(2) {
            assert!(pair[0].range().end < pair[1].range().start, "{pair:?}");
        }
    }

    #[test]
    fn selection_basics() {
        let mut s = sel(5, 2);
        assert_eq!(s.range(), 2..5);
        assert!(s.is_reversed());
        assert!(!s.is_empty());
        s.collapse_to_head();
        assert_eq!(s, Selection::cursor(2));
        assert!(s.is_empty());
        assert!(!s.is_reversed());
    }

    #[test]
    fn add_sorts_and_marks_newest() {
        let mut s = Selections::single(Selection::cursor(10));
        s.add(sel(0, 2));
        assert_eq!(pairs(&s), [(0, 2), (10, 10)]);
        assert_eq!(s.newest(), &sel(0, 2));
        assert_eq!(s.newest_index(), 0);
    }

    #[test]
    fn overlapping_selections_merge_keeping_later_direction() {
        let mut s = Selections::single(sel(0, 5));
        s.add(sel(8, 3));
        assert_eq!(pairs(&s), [(8, 0)]);
        assert_eq!(s.len(), 1);

        let mut s = Selections::single(sel(3, 8));
        s.add(sel(5, 0));
        assert_eq!(pairs(&s), [(0, 8)]);

        let mut s = Selections::single(sel(5, 0));
        s.add(sel(3, 8));
        assert_eq!(pairs(&s), [(0, 8)]);
    }

    #[test]
    fn touching_selections_merge() {
        let mut s = Selections::single(sel(0, 3));
        s.add(sel(3, 6));
        assert_eq!(pairs(&s), [(0, 6)]);
        s.add(Selection::cursor(6));
        assert_eq!(pairs(&s), [(0, 6)]);
        s.add(sel(7, 9));
        assert_eq!(pairs(&s), [(0, 6), (7, 9)]);
    }

    #[test]
    fn identical_cursors_collapse() {
        let mut s = Selections::single(Selection::cursor(4));
        s.add(Selection::cursor(4));
        assert_eq!(pairs(&s), [(4, 4)]);
    }

    #[test]
    fn merged_selection_takes_later_goal() {
        let mut s = Selections::single(Selection {
            goal: Some(1),
            ..sel(0, 5)
        });
        s.add(Selection {
            goal: Some(9),
            ..sel(2, 8)
        });
        assert_eq!(s.newest().goal, Some(9));
    }

    #[test]
    fn newest_follows_merges() {
        let mut s = Selections::single(Selection::cursor(0));
        s.set(vec![sel(0, 2), sel(10, 12), sel(20, 22)]);
        assert_eq!(s.newest_index(), 2);
        s.map(|x| if x.anchor == 20 { sel(11, 21) } else { *x });
        assert_eq!(pairs(&s), [(0, 2), (10, 21)]);
        assert_eq!(s.newest(), &sel(10, 21));
        assert_eq!(s.newest_index(), 1);

        let mut s = Selections::single(sel(0, 2));
        s.add(sel(10, 12));
        s.add(sel(20, 22));
        s.map(|x| if x.anchor == 0 { sel(0, 20) } else { *x });
        assert_eq!(pairs(&s), [(0, 22)]);
        assert_eq!(s.newest_index(), 0);
    }

    #[test]
    fn set_ignores_empty_input() {
        let mut s = Selections::single(Selection::cursor(1));
        s.set(Vec::new());
        assert_eq!(pairs(&s), [(1, 1)]);
    }

    #[test]
    fn clamp_pulls_offsets_in_and_merges() {
        let mut s = Selections::single(sel(2, 4));
        s.add(sel(8, 9));
        s.add(Selection::cursor(12));
        s.clamp(6);
        assert_eq!(pairs(&s), [(2, 4), (6, 6)]);
    }

    #[test]
    fn transform_insert_before_after_and_inside() {
        let mut s = Selections::single(sel(10, 14));
        s.transform_ranges(&[(0..0, 3)]);
        assert_eq!(pairs(&s), [(13, 17)]);

        let mut s = Selections::single(sel(10, 14));
        s.transform_ranges(&[(20..20, 3)]);
        assert_eq!(pairs(&s), [(10, 14)]);

        let mut s = Selections::single(sel(10, 14));
        s.transform_ranges(&[(12..12, 3)]);
        assert_eq!(pairs(&s), [(10, 17)]);
    }

    #[test]
    fn transform_at_selection_edges_does_not_grow_selection() {
        let mut s = Selections::single(sel(10, 14));
        s.transform_ranges(&[(10..10, 2), (14..14, 3)]);
        assert_eq!(pairs(&s), [(12, 16)]);
    }

    #[test]
    fn transform_cursor_at_insertion_moves_after_it() {
        let mut s = Selections::single(Selection::cursor(5));
        s.transform_ranges(&[(5..5, 2)]);
        assert_eq!(pairs(&s), [(7, 7)]);
    }

    #[test]
    fn transform_deletion_spanning_cursor() {
        let mut s = Selections::single(Selection::cursor(7));
        s.transform_ranges(&[(5..10, 0)]);
        assert_eq!(pairs(&s), [(5, 5)]);

        let mut s = Selections::single(Selection::cursor(7));
        s.transform_ranges(&[(5..10, 3)]);
        assert_eq!(pairs(&s), [(8, 8)]);

        let mut s = Selections::single(sel(12, 3));
        s.transform_ranges(&[(2..4, 0), (6..9, 1)]);
        assert_eq!(pairs(&s), [(8, 2)]);
    }

    #[test]
    fn transform_multiple_selections_and_merging() {
        let mut s = Selections::single(Selection::cursor(2));
        s.add(Selection::cursor(8));
        s.add(Selection::cursor(12));
        s.transform_ranges(&[(3..11, 0)]);
        assert_eq!(pairs(&s), [(2, 2), (3, 3), (4, 4)]);
        assert_eq!(s.newest_index(), 2);

        let mut s = Selections::single(Selection::cursor(5));
        s.add(Selection::cursor(8));
        s.transform_ranges(&[(4..9, 0)]);
        assert_eq!(pairs(&s), [(4, 4)]);
    }

    #[test]
    fn transform_clears_goal() {
        let mut s = Selections::single(Selection {
            goal: Some(4),
            ..Selection::cursor(3)
        });
        s.transform_ranges(&[(0..0, 1)]);
        assert_eq!(s.newest().goal, None);
    }

    #[test]
    fn left_right_collapse_non_empty_selection() {
        let r = Rope::from_str("héllo world");
        let mut s = Selections::single(sel(1, 6));
        s.move_cursors(&r, Motion::Left, false, 4);
        assert_eq!(pairs(&s), [(1, 1)]);
        let mut s = Selections::single(sel(6, 1));
        s.move_cursors(&r, Motion::Right, false, 4);
        assert_eq!(pairs(&s), [(6, 6)]);
    }

    #[test]
    fn extend_moves_only_head() {
        let r = Rope::from_str("héllo world");
        let mut s = Selections::single(Selection::cursor(1));
        s.move_cursors(&r, Motion::Right, true, 4);
        assert_eq!(pairs(&s), [(1, 3)]);
        s.move_cursors(&r, Motion::Left, true, 4);
        s.move_cursors(&r, Motion::Left, true, 4);
        assert_eq!(pairs(&s), [(1, 0)]);
        s.move_cursors(&r, Motion::WordRight, true, 4);
        assert_eq!(pairs(&s), [(1, 6)]);
        s.move_cursors(&r, Motion::DocumentEnd, true, 4);
        assert_eq!(pairs(&s), [(1, 12)]);
    }

    #[test]
    fn plain_motions_collapse_to_moved_head() {
        let r = Rope::from_str("  foo bar\nbaz");
        let mut s = Selections::single(sel(0, 6));
        s.move_cursors(&r, Motion::SmartHome, false, 4);
        assert_eq!(pairs(&s), [(2, 2)]);
        s.move_cursors(&r, Motion::LineEnd, false, 4);
        assert_eq!(pairs(&s), [(9, 9)]);
        s.move_cursors(&r, Motion::LineStart, false, 4);
        assert_eq!(pairs(&s), [(0, 0)]);
        s.move_cursors(&r, Motion::DocumentEnd, false, 4);
        assert_eq!(pairs(&s), [(13, 13)]);
        s.move_cursors(&r, Motion::WordLeft, false, 4);
        assert_eq!(pairs(&s), [(10, 10)]);
        s.move_cursors(&r, Motion::DocumentStart, false, 4);
        assert_eq!(pairs(&s), [(0, 0)]);
    }

    #[test]
    fn goal_survives_vertical_moves_only() {
        let r = Rope::from_str("abcdef\nx\nabcdef");
        let mut s = Selections::single(Selection::cursor(5));
        s.move_cursors(&r, Motion::Down, false, 4);
        assert_eq!((s.newest().head, s.newest().goal), (8, Some(5)));
        s.move_cursors(&r, Motion::Down, false, 4);
        assert_eq!((s.newest().head, s.newest().goal), (14, Some(5)));
        s.move_cursors(&r, Motion::Left, false, 4);
        assert_eq!(s.newest().goal, None);
    }

    #[test]
    fn cursors_that_meet_after_moving_merge() {
        let r = Rope::from_str("abc");
        let mut s = Selections::single(Selection::cursor(0));
        s.add(Selection::cursor(1));
        s.move_cursors(&r, Motion::Left, false, 4);
        assert_eq!(pairs(&s), [(0, 0)]);
    }

    #[test]
    fn select_all_and_word() {
        let r = Rope::from_str("héllo wörld");
        let mut s = Selections::single(Selection::cursor(2));
        s.add(Selection::cursor(9));
        s.select_all(&r);
        assert_eq!(pairs(&s), [(0, 13)]);
        s.select_word_at(&r, 8);
        assert_eq!(pairs(&s), [(7, 13)]);
        s.select_word_at(&r, 0);
        assert_eq!(pairs(&s), [(0, 6)]);
    }

    #[derive(Debug, Clone)]
    enum Op {
        Add(usize, usize),
        Shift(usize),
        Clamp(usize),
        Transform(Vec<(usize, usize, usize)>),
    }

    fn op_strategy() -> impl Strategy<Value = Op> {
        prop_oneof![
            (0usize..200, 0usize..200).prop_map(|(a, b)| Op::Add(a, b)),
            (0usize..10).prop_map(Op::Shift),
            (0usize..200).prop_map(Op::Clamp),
            proptest::collection::vec((0usize..30, 0usize..10, 0usize..10), 0..6)
                .prop_map(Op::Transform),
        ]
    }

    proptest! {
        #[test]
        fn selections_invariants_hold(ops in proptest::collection::vec(op_strategy(), 1..40)) {
            let mut s = Selections::single(Selection::cursor(0));
            for op in ops {
                match op {
                    Op::Add(a, b) => s.add(sel(a, b)),
                    Op::Shift(n) => s.map(|x| sel(x.anchor + n, x.head + n * 2)),
                    Op::Clamp(len) => s.clamp(len),
                    Op::Transform(raw) => {
                        let mut at = 0;
                        let edits: Vec<_> = raw
                            .into_iter()
                            .map(|(gap, len, inserted)| {
                                let start = at + gap;
                                at = start + len;
                                (start..at, inserted)
                            })
                            .collect();
                        s.transform_ranges(&edits);
                    }
                }
                assert_invariants(&s);
            }
        }

        #[test]
        fn motions_keep_selections_valid_on_long_text(
            picks in proptest::collection::vec(any::<prop::sample::Index>(), 1..6),
            motions in proptest::collection::vec(0usize..11, 1..12),
            extend in any::<bool>(),
        ) {
            const ALL: [Motion; 11] = [
                Motion::Left, Motion::Right, Motion::WordLeft, Motion::WordRight,
                Motion::Up, Motion::Down, Motion::LineStart, Motion::LineEnd,
                Motion::SmartHome, Motion::DocumentStart, Motion::DocumentEnd,
            ];
            let text = "日本語 e\u{301}x 👨\u{200d}👩 foo_bar(baz)\n\tindent 🇫🇷\n\n".repeat(150);
            let r = Rope::from_str(&text);
            let chars = r.len_chars() + 1;
            let mut s = Selections::single(Selection::cursor(0));
            for pick in picks {
                s.add(Selection::cursor(r.char_to_byte(pick.index(chars))));
            }
            for m in motions {
                s.move_cursors(&r, ALL[m], extend, 4);
                assert_invariants(&s);
                for x in &s {
                    prop_assert!(x.anchor <= r.len_bytes() && x.head <= r.len_bytes());
                    prop_assert!(text.is_char_boundary(x.anchor) && text.is_char_boundary(x.head));
                }
            }
        }
    }
}
