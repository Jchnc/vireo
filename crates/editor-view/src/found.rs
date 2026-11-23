//! The matches of a search as they arrive, and which of them is current.
//!
//! A search over a large text delivers its matches in groups, in document
//! order. Until it is over, the current match, the step to the next or
//! previous one and the selecting of a match have to wait for the matches
//! they depend on instead of working with the few that came first.

use std::ops::Range;

#[derive(Debug, Default)]
pub(crate) struct Found {
    matches: Vec<Range<usize>>,
    current: Option<usize>,
    /// Whether the search is still delivering.
    searching: bool,
    /// Where the cursor was: the first match at or after it becomes current.
    head: usize,
    /// Whether the current match is still to be chosen.
    seeking: bool,
    /// Whether the current match is to be selected as soon as it is known.
    select: bool,
    /// A step that waits for the matches it needs; `true` goes forward.
    step: Option<bool>,
    /// The matches of the search before the last edit, followed through it,
    /// which stand in for the ones not found yet.
    stale: Vec<Range<usize>>,
    /// The current match among `stale`.
    stale_current: Option<usize>,
    /// Where the part of `stale` past the matches found so far begins.
    stale_from: usize,
}

impl Found {
    pub(crate) fn matches(&self) -> &[Range<usize>] {
        &self.matches
    }

    /// The matches to draw that end at `first` or later and start at `last`
    /// or earlier, each with whether it is current: those found, then those
    /// of the search before the edit that the new one has not reached yet.
    pub(crate) fn within(
        &self,
        first: usize,
        last: usize,
    ) -> impl Iterator<Item = (&Range<usize>, bool)> {
        let current = self.current;
        let found = Self::visible(&self.matches, first, last)
            .map(move |(at, range)| (range, Some(at) == current));
        // The match that was current stays so until the new one is chosen.
        let waiting = self
            .stale_current
            .filter(|_| self.current.is_none_or(|at| at >= self.matches.len()));
        let kept = &self.stale[self.stale_from.min(self.stale.len())..];
        let kept = Self::visible(kept, first, last)
            .map(move |(at, range)| (range, Some(self.stale_from + at) == waiting));
        found.chain(kept)
    }

    fn visible(
        matches: &[Range<usize>],
        from: usize,
        to: usize,
    ) -> impl Iterator<Item = (usize, &Range<usize>)> {
        let start = matches.partition_point(|found| found.end < from);
        matches
            .iter()
            .enumerate()
            .skip(start)
            .take_while(move |(_, found)| found.start <= to)
    }

    /// Sets the matches aside to be drawn, moved by `follow`, until the
    /// search that starts next has found its own. Ranges `follow` drops, as
    /// the edit replaced them, are gone.
    pub(crate) fn retire(&mut self, follow: impl Fn(&Range<usize>) -> Option<Range<usize>>) {
        let tail = self.stale.get(self.stale_from..).unwrap_or_default();
        let current = self.current;
        let waiting = self
            .stale_current
            .and_then(|at| at.checked_sub(self.stale_from));
        let shown = self.matches.iter().chain(tail);
        let mut kept = Vec::with_capacity(self.matches.len() + tail.len());
        let mut stale_current = None;
        for (at, range) in shown.enumerate() {
            let is_current = if at < self.matches.len() {
                Some(at) == current
            } else {
                Some(at - self.matches.len()) == waiting
            };
            if let Some(moved) = follow(range).filter(|moved| moved.start < moved.end) {
                if is_current {
                    stale_current = Some(kept.len());
                }
                kept.push(moved);
            }
        }
        self.stale = kept;
        self.stale_current = stale_current;
        self.stale_from = 0;
    }

    pub(crate) fn current(&self) -> Option<usize> {
        self.current
    }

    pub(crate) fn is_searching(&self) -> bool {
        self.searching
    }

    /// Forgets the matches and starts over from the cursor at `head`. With
    /// `follow` the current match is chosen anew; otherwise it stays where it
    /// was in the list, as it should when the text changed under a search.
    /// With `select`, the current match is handed out once it is known.
    pub(crate) fn begin(&mut self, head: usize, follow: bool, select: bool) {
        self.matches.clear();
        self.searching = true;
        self.head = head;
        self.select = select;
        self.step = None;
        if follow {
            self.current = None;
        }
        self.seeking = self.current.is_none();
    }

    /// Forgets everything, as after an empty or invalid query.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Drops the matches that stood in for the ones not found yet.
    fn forget_stale(&mut self) {
        self.stale.clear();
        self.stale_current = None;
        self.stale_from = 0;
    }

    /// Takes a group of matches that follow the ones so far. Returns the
    /// range to select, when there is one.
    pub(crate) fn extend(&mut self, group: Vec<Range<usize>>) -> Option<Range<usize>> {
        self.matches.extend(group);
        if let Some(reached) = self.matches.last().map(|found| found.end) {
            self.stale_from = self
                .stale
                .partition_point(|found| found.start < reached)
                .max(self.stale_from);
        }
        self.settle()
    }

    /// The search delivered everything. Returns the range to select, when
    /// there is one.
    pub(crate) fn finish(&mut self) -> Option<Range<usize>> {
        self.searching = false;
        self.forget_stale();
        if self
            .current
            .is_some_and(|current| current >= self.matches.len())
        {
            self.current = None;
            self.seeking = true;
        }
        let found = self.settle();
        self.select = false;
        found
    }

    /// Chooses the current match when the matches so far say which it is.
    fn settle(&mut self) -> Option<Range<usize>> {
        if self.seeking {
            let at = self
                .matches
                .partition_point(|found| found.start < self.head);
            if at < self.matches.len() {
                self.current = Some(at);
                self.seeking = false;
            } else if !self.searching && !self.matches.is_empty() {
                // Past the last match, the search wraps to the first.
                self.current = Some(0);
                self.seeking = false;
            }
        }
        if !self.select {
            return None;
        }
        let range = self.matches.get(self.current?)?.clone();
        self.select = false;
        Some(range)
    }

    /// Hands out the range to select once a step that had to wait can be
    /// taken.
    pub(crate) fn resume(&mut self) -> Option<Range<usize>> {
        let forward = self.step?;
        let range = self.step_to(forward);
        if range.is_some() || !self.searching {
            self.step = None;
        }
        range
    }

    /// Moves to the next or previous match and returns it. While the search
    /// has not reached the match it needs, the step is kept for
    /// [`Found::resume`].
    pub(crate) fn step(&mut self, forward: bool) -> Option<Range<usize>> {
        let range = self.step_to(forward);
        self.step = (range.is_none() && self.searching).then_some(forward);
        range
    }

    fn step_to(&mut self, forward: bool) -> Option<Range<usize>> {
        let total = self.matches.len();
        // At the end of what has arrived, the end of the text is not known.
        let wraps = !self.searching;
        let next = match (self.current, forward) {
            (Some(current), true) if current + 1 < total => current + 1,
            (Some(_), true) if wraps => 0,
            (Some(current), false) if current > 0 => current - 1,
            (Some(_), false) if wraps => total.checked_sub(1)?,
            (None, _) if wraps && total > 0 => 0,
            _ => return None,
        };
        self.current = Some(next);
        self.seeking = false;
        self.matches.get(next).cloned()
    }

    /// Asks for the current match to be selected as soon as it is known,
    /// and returns it when it already is.
    pub(crate) fn select_when_known(&mut self) -> Option<Range<usize>> {
        self.select = true;
        self.settle()
    }

    /// The current match, when there is one.
    pub(crate) fn current_match(&self) -> Option<Range<usize>> {
        self.matches.get(self.current?).cloned()
    }
}

#[cfg(test)]
mod tests {
    use crate::edit_map::testing::Rng;

    use super::*;

    /// Matches `a..a+1` for each of `starts`.
    fn matches(starts: &[usize]) -> Vec<Range<usize>> {
        starts.iter().map(|&start| start..start + 1).collect()
    }

    fn found(head: usize, follow: bool, select: bool) -> Found {
        let mut found = Found::default();
        found.begin(head, follow, select);
        found
    }

    /// The offsets of the matches `found` would draw over the whole text.
    fn drawn(found: &Found) -> Vec<(usize, bool)> {
        found
            .within(0, usize::MAX)
            .map(|(range, current)| (range.start, current))
            .collect()
    }

    #[test]
    fn matches_before_an_edit_stand_in_until_the_new_search_reaches_them() {
        let mut found = found(0, true, false);
        found.extend(matches(&[10, 20, 30]));
        found.finish();
        assert_eq!(drawn(&found), [(10, true), (20, false), (30, false)]);

        // Typing at the start moved everything by two and ended a match.
        found.retire(|range| (range.start != 20).then(|| range.start + 2..range.end + 2));
        found.begin(0, false, false);
        assert_eq!(drawn(&found), [(12, true), (32, false)]);

        // The new search finds the first match; those it passed are its own.
        found.extend(matches(&[12]));
        assert_eq!(drawn(&found), [(12, true), (32, false)]);
        found.extend(matches(&[22, 33]));
        assert_eq!(drawn(&found), [(12, true), (22, false), (33, false)]);
        assert_eq!(found.matches().len(), 3);

        found.finish();
        assert_eq!(drawn(&found), [(12, true), (22, false), (33, false)]);
    }

    #[test]
    fn a_search_that_ends_leaves_none_of_the_old_matches() {
        let mut found = found(0, true, false);
        found.extend(matches(&[10, 20]));
        found.finish();
        found.retire(|range| Some(range.clone()));
        found.begin(0, false, false);
        found.finish();
        assert_eq!(drawn(&found), []);
    }

    #[test]
    fn an_edit_during_a_search_keeps_what_was_found_and_what_stood_in() {
        let mut found = found(0, true, false);
        found.extend(matches(&[10, 20, 30]));
        found.finish();
        found.retire(|range| Some(range.clone()));
        found.begin(0, false, false);
        found.extend(matches(&[10]));
        // Another edit before the search ended: both kinds move on.
        found.retire(|range| Some(range.start + 1..range.end + 1));
        found.begin(0, false, false);
        assert_eq!(drawn(&found), [(11, true), (21, false), (31, false)]);
    }

    #[test]
    fn the_current_match_is_the_first_at_or_after_the_cursor() {
        let mut found = found(25, true, false);
        found.extend(matches(&[3, 10]));
        assert_eq!(
            found.current(),
            None,
            "the matches so far are all before it"
        );
        found.extend(matches(&[30, 40]));
        assert_eq!(found.current(), Some(2));
        found.extend(matches(&[50]));
        assert_eq!(found.current(), Some(2), "later matches do not change it");
        found.finish();
        assert_eq!((found.current(), found.matches().len()), (Some(2), 5));
    }

    #[test]
    fn past_the_last_match_the_current_one_wraps_to_the_first() {
        let mut found = found(99, true, false);
        found.extend(matches(&[3, 10]));
        assert_eq!(found.current(), None);
        found.finish();
        assert_eq!(found.current(), Some(0));
        assert!(!found.is_searching());
    }

    #[test]
    fn no_matches_leave_no_current_one() {
        let mut found = found(0, true, true);
        assert_eq!(found.finish(), None);
        assert_eq!(found.current(), None);
    }

    #[test]
    fn the_current_match_is_selected_once_it_is_known() {
        let mut found = found(25, true, true);
        assert_eq!(found.extend(matches(&[3, 10])), None);
        assert_eq!(found.extend(matches(&[30])), Some(30..31));
        assert_eq!(found.extend(matches(&[40])), None, "only once");
        assert_eq!(found.finish(), None);
    }

    #[test]
    fn a_kept_current_match_is_selected_as_soon_as_its_place_in_the_list_arrives() {
        let mut found = found(0, true, false);
        found.extend(matches(&[1, 2, 3]));
        found.finish();
        assert_eq!(found.current(), Some(0));
        found.step(true);
        found.step(true);
        assert_eq!(found.current(), Some(2));
        // The text changed; the search starts over keeping the index.
        found.begin(0, false, true);
        assert_eq!(found.extend(matches(&[5, 6])), None);
        assert_eq!(found.extend(matches(&[7])), Some(7..8));
        assert_eq!(found.current(), Some(2));
    }

    #[test]
    fn a_kept_current_match_past_the_new_list_is_chosen_again() {
        let mut found = found(0, true, false);
        found.extend(matches(&[1, 2, 3, 4]));
        found.finish();
        found.step(false);
        assert_eq!(found.current(), Some(3));
        found.begin(2, false, false);
        found.extend(matches(&[1, 5]));
        found.finish();
        assert_eq!(
            found.current(),
            Some(1),
            "the first one at or after the cursor"
        );
    }

    #[test]
    fn stepping_within_what_arrived_does_not_wait() {
        let mut found = found(0, true, false);
        found.extend(matches(&[1, 2, 3]));
        assert_eq!(found.current(), Some(0));
        assert_eq!(found.step(true), Some(2..3));
        assert_eq!(found.step(false), Some(1..2));
        assert_eq!(found.step(true), Some(2..3));
    }

    #[test]
    fn a_step_past_the_end_of_what_arrived_waits_for_more() {
        let mut found = found(0, true, false);
        found.extend(matches(&[1, 2]));
        assert_eq!(found.step(true), Some(2..3));
        // The last one so far: the next may not have arrived yet.
        assert_eq!(found.step(true), None);
        assert_eq!(found.current(), Some(1));
        assert_eq!(found.resume(), None);
        assert_eq!(found.extend(matches(&[8])), None);
        assert_eq!(found.resume(), Some(8..9));
        assert_eq!(found.current(), Some(2));
        assert_eq!(found.resume(), None, "taken once");
    }

    #[test]
    fn a_step_that_waits_wraps_when_the_search_ends() {
        let mut found = found(0, true, false);
        found.extend(matches(&[1, 2]));
        found.step(true);
        assert_eq!(found.step(true), None);
        found.finish();
        assert_eq!(found.resume(), Some(1..2));
        assert_eq!(found.current(), Some(0));
    }

    #[test]
    fn stepping_back_from_the_first_wraps_only_when_the_last_is_known() {
        let mut found = found(0, true, false);
        found.extend(matches(&[1, 2, 3]));
        assert_eq!(found.step(false), None);
        assert_eq!(found.current(), Some(0));
        found.extend(matches(&[4]));
        found.finish();
        assert_eq!(found.resume(), Some(4..5));
    }

    #[test]
    fn a_step_before_any_current_match_waits_for_one_and_steps_from_it() {
        let mut found = found(25, true, false);
        found.extend(matches(&[3]));
        assert_eq!(found.step(true), None);
        found.extend(matches(&[30, 40]));
        // The current match is the one at 30; the step goes past it.
        assert_eq!(found.resume(), Some(40..41));
        assert_eq!(found.current(), Some(2));
    }

    #[test]
    fn a_new_search_forgets_a_waiting_step() {
        let mut found = found(0, true, false);
        found.extend(matches(&[1]));
        found.step(true);
        found.begin(0, true, false);
        found.extend(matches(&[5, 6]));
        assert_eq!(found.resume(), None);
    }

    #[test]
    fn stepping_with_no_matches_does_nothing() {
        let mut found = found(0, true, false);
        found.finish();
        assert_eq!(found.step(true), None);
        assert_eq!(found.resume(), None);
    }

    /// What choosing the current match was before searches streamed: the
    /// first match at or after the cursor, or the first.
    fn chosen_at_once(starts: &[usize], head: usize) -> Option<usize> {
        (!starts.is_empty()).then(|| starts.iter().position(|&start| start >= head).unwrap_or(0))
    }

    #[test]
    fn the_current_match_does_not_depend_on_how_the_matches_arrive() {
        let mut rng = Rng::new(0x57e9);
        for _ in 0..500 {
            let mut starts: Vec<usize> = (0..rng.below(40)).map(|_| rng.below(100)).collect();
            starts.sort_unstable();
            starts.dedup();
            let head = rng.below(110);
            let mut found = found(head, true, false);
            let mut rest = &matches(&starts)[..];
            while !rest.is_empty() {
                let take = 1 + rng.below(rest.len());
                found.extend(rest[..take].to_vec());
                rest = &rest[take..];
            }
            found.finish();
            assert_eq!(
                found.current(),
                chosen_at_once(&starts, head),
                "{starts:?} {head}"
            );
        }
    }
}
