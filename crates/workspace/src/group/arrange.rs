//! The tabs of a group, changed in ways that keep its tab groups whole.

use super::Group;
use super::tab_group::{Order, TabGroupId, TabGroups};

impl<T> Group<T> {
    /// Adds `tab` at `index` (the end when past it) and shows it. It joins
    /// the tab group it lands inside of, or `join` when that is next to it.
    /// A tab put somewhere is not pinned, so it never lands among the pinned
    /// ones: it goes after them.
    pub(super) fn insert_tab(&mut self, index: usize, tab: T, join: Option<TabGroupId>) {
        let index = index.clamp(self.pinned, self.tabs.len());
        self.tab_groups.insert_slot(index, join);
        self.tabs.insert(index, tab);
        self.activate(index);
    }

    /// Adds `tab` as a pinned tab at `index`, or at the end of the pinned
    /// tabs when that is past it, and shows it.
    pub(super) fn insert_pinned(&mut self, index: usize, tab: T) {
        let index = index.min(self.pinned);
        self.tab_groups.insert_slot(index, None);
        self.tabs.insert(index, tab);
        self.pinned += 1;
        self.activate(index);
    }

    /// Adds `tab` at the end, behind the others: the one showing stays,
    /// unless there was none.
    pub(super) fn push_tab(&mut self, tab: T) {
        let showing = self.active;
        self.tab_groups.insert_slot(self.tabs.len(), None);
        self.tabs.push(tab);
        self.active = if self.tabs.len() == 1 { 0 } else { showing };
    }

    /// Puts the tabs at `positions`, which are listed in the order they should have, in that
    /// order among the places they hold now; the tabs between them stay where they are.
    /// `positions` then says where each one is. A session opens its files and its pages one
    /// after the other, but a file opens next to the tab showing and a page at the end, which
    /// mixes them up.
    pub(crate) fn restore_order(&mut self, positions: &mut [Option<usize>])
    where
        T: Clone,
    {
        let mut places: Vec<usize> = positions.iter().flatten().copied().collect();
        places.sort_unstable();
        let tabs: Vec<T> = positions
            .iter()
            .flatten()
            .map(|position| self.tabs[*position].clone())
            .collect();
        for (place, tab) in places.iter().zip(tabs) {
            self.tabs[*place] = tab;
        }
        for (position, place) in positions.iter_mut().flatten().zip(places) {
            *position = place;
        }
    }

    /// Pins the first `count` of the tabs a session wrote, whose places now
    /// are `positions`: they go to the front, in the order they were
    /// written, and `positions` says where every tab is after. A tab that
    /// did not open is not counted.
    pub(crate) fn restore_pins(&mut self, positions: &mut [Option<usize>], count: usize) {
        let front: Vec<usize> = positions.iter().take(count).flatten().copied().collect();
        let order: Order = front
            .iter()
            .copied()
            .chain((0..self.tabs.len()).filter(|at| !front.contains(at)))
            .collect();
        self.apply(&order);
        for position in positions.iter_mut().flatten() {
            *position = order
                .iter()
                .position(|&from| from == *position)
                .unwrap_or(0);
        }
        self.pinned = front.len();
    }

    /// Keeps the pinned tabs before the first tab group, in case the two
    /// were written overlapping.
    pub(crate) fn keep_pins_out_of_tab_groups(&mut self) {
        let first = self
            .tab_groups
            .spans()
            .into_iter()
            .map(|(_, span)| span.start)
            .min();
        if let Some(first) = first {
            self.pinned = self.pinned.min(first);
        }
    }

    /// Where a tab opened now goes: right after the active tab, or after its
    /// tab group, so that it is in none.
    pub(crate) fn open_index(&self) -> usize {
        if self.tabs.is_empty() {
            0
        } else {
            self.tab_groups.past(self.active)
        }
    }

    /// Takes the tab at `index` out; the active tab stays the same one, or
    /// is the next showing when that one was closed.
    pub(super) fn remove_tab(&mut self, index: usize) -> T {
        self.tab_groups.remove_slot(index);
        let tab = self.tabs.remove(index);
        if index < self.pinned {
            self.pinned -= 1;
        }
        self.closed(index);
        self.settle_active();
        tab
    }

    /// Brings forward the nearest tab showing, the next before the previous,
    /// when a collapsed tab group hides the active one. With none showing
    /// the active tab stays.
    pub(crate) fn settle_active(&mut self) {
        if !self.tab_groups.hidden(self.active) {
            return;
        }
        let showing = |at: &usize| !self.tab_groups.hidden(*at);
        let nearest = (self.active..self.tabs.len())
            .find(showing)
            .or_else(|| (0..self.active).rev().find(showing));
        if let Some(nearest) = nearest {
            self.active = nearest;
        }
    }

    /// The tab a step forward or back from the active one reaches, wrapping
    /// around and passing over the tabs a collapsed tab group hides.
    pub(crate) fn step(&self, forward: bool) -> Option<usize> {
        let len = self.tabs.len();
        let step = |from: usize| {
            if forward {
                (from + 1) % len
            } else {
                (from + len - 1) % len
            }
        };
        let mut next = step(self.active.min(len.checked_sub(1)?));
        while self.tab_groups.hidden(next) && next != self.active {
            next = step(next);
        }
        Some(next)
    }

    /// Shows the tab at `index`, opening its tab group if it is collapsed.
    pub(crate) fn activate(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
            self.tab_groups.reveal(index);
        }
    }

    /// Puts the tabs in `order`, given as the old position of each, and
    /// keeps the same tab showing.
    fn apply(&mut self, order: &Order) {
        debug_assert_eq!(order.len(), self.tabs.len(), "{order:?} is not an order");
        let mut old: Vec<Option<T>> = std::mem::take(&mut self.tabs)
            .into_iter()
            .map(Some)
            .collect();
        self.tabs = order
            .iter()
            .filter_map(|&at| old.get_mut(at)?.take())
            .collect();
        self.active = order
            .iter()
            .position(|&at| at == self.active)
            .unwrap_or_default();
    }

    /// Changes the tab groups with `change`, which says the new order of
    /// the tabs, and puts the tabs in it. The tab showing stays, and a tab
    /// group it joins is opened.
    fn rearranged<R>(
        &mut self,
        change: impl FnOnce(&mut TabGroups) -> Option<(Order, R)>,
    ) -> Option<R> {
        let before = self.tab_groups.of(self.active);
        let (order, result) = change(&mut self.tab_groups)?;
        self.apply(&order);
        if self.tab_groups.of(self.active) != before {
            self.tab_groups.reveal(self.active);
        }
        Some(result)
    }

    /// Puts the tabs at `selected` in tab group `target`, or a new one,
    /// moving them next to each other. Pinned tabs stay out of tab groups.
    pub(crate) fn group_tabs(
        &mut self,
        selected: &[usize],
        target: Option<TabGroupId>,
    ) -> Option<TabGroupId> {
        let selected: Vec<usize> = selected
            .iter()
            .copied()
            .filter(|&at| !self.is_pinned(at))
            .collect();
        self.rearranged(|groups| {
            let (id, order) = groups.group_tabs(&selected, target)?;
            Some((order, id))
        })
    }

    /// Takes the tabs at `selected` out of their tab groups.
    pub(crate) fn ungroup_tabs(&mut self, selected: &[usize]) {
        self.rearranged(|groups| Some((groups.ungroup_tabs(selected), ())));
    }

    /// Moves the tabs at `selected` together, keeping their strip order, to
    /// just before the tab at `gap`. They join the tab group they land
    /// inside of, or `join` when that is next to the place. Returns where
    /// each of them landed, in the order they were given.
    ///
    /// Pinned tabs only move among the pinned ones and the others only
    /// among the others: a place on the wrong side of the boundary is the
    /// nearest place on the right one.
    pub(crate) fn move_tabs(
        &mut self,
        selected: &[usize],
        gap: usize,
        join: Option<TabGroupId>,
    ) -> Vec<usize> {
        let (pins, others): (Vec<usize>, Vec<usize>) =
            selected.iter().copied().partition(|&at| self.is_pinned(at));
        let mut landed = selected.to_vec();
        for (moving, gap, join) in [
            (pins, gap.min(self.pinned), None),
            (others, gap.max(self.pinned), join),
        ] {
            if moving.is_empty() {
                continue;
            }
            let order = self.reorder(&moving, gap, join);
            for at in &mut landed {
                if moving.contains(at) {
                    *at = order.iter().position(|&from| from == *at).unwrap_or(*at);
                }
            }
        }
        landed
    }

    /// Moves the tabs at `selected` to just before the tab at `gap`, and
    /// says the new order.
    fn reorder(&mut self, selected: &[usize], gap: usize, join: Option<TabGroupId>) -> Order {
        self.rearranged(|groups| {
            let order = groups.move_tabs(selected, gap, join);
            Some((order.clone(), order))
        })
        .unwrap_or_default()
    }

    /// Moves a whole tab group before the tab at `gap`, or after the pinned
    /// tabs when that is among them.
    pub(crate) fn move_tab_group(&mut self, id: TabGroupId, gap: usize) {
        let order = self.tab_groups.move_group(id, gap.max(self.pinned));
        self.apply(&order);
    }

    /// Pins the tab at `index`: it goes to the end of the pinned tabs, out of
    /// its tab group. Returns where it is now, or none when there is no such
    /// tab or it is pinned already.
    pub(crate) fn pin(&mut self, index: usize) -> Option<usize> {
        if index >= self.tabs.len() || self.is_pinned(index) {
            return None;
        }
        let at = self.rearranged(|groups| {
            let order = groups.ungroup_tabs(&[index]);
            let at = order.iter().position(|&from| from == index)?;
            Some((order, at))
        })?;
        let landed = self.move_tabs(&[at], self.pinned, None)[0];
        self.pinned += 1;
        Some(landed)
    }

    /// Unpins the tab at `index`: it becomes the first of the tabs that are
    /// not pinned. Returns where it is now, or none when there is no such tab
    /// or it is not pinned.
    pub(crate) fn unpin(&mut self, index: usize) -> Option<usize> {
        if !self.is_pinned(index) {
            return None;
        }
        self.move_tabs(&[index], self.pinned, None);
        self.pinned -= 1;
        Some(self.pinned)
    }

    /// Makes a tab group's tabs an ordinary run again.
    pub(crate) fn dissolve(&mut self, id: TabGroupId) {
        self.tab_groups.dissolve(id);
    }

    /// Hides or shows the tabs of a tab group. Collapsing the one that holds
    /// the active tab brings forward the nearest tab left showing, if any.
    /// Returns whether there is such a group.
    pub(crate) fn set_collapsed(&mut self, id: TabGroupId, collapsed: bool) -> bool {
        let Some(group) = self.tab_groups.get_mut(id) else {
            return false;
        };
        group.collapsed = collapsed;
        self.settle_active();
        true
    }

    /// The tabs of tab group `id`.
    pub(crate) fn tab_group_tabs(&self, id: TabGroupId) -> &[T] {
        self.tab_groups
            .span(id)
            .and_then(|span| self.tabs.get(span))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::super::GroupId;
    use super::*;

    fn group(tabs: &[u32]) -> Group<u32> {
        let mut group = Group::new(GroupId(0));
        for &tab in tabs {
            group.push_tab(tab);
        }
        group
    }

    #[test]
    fn restoring_puts_the_tabs_in_the_order_they_were_written() {
        // Written as 10, 20, 30, 40; opened as 10, 30, 40 and 20 with 99 among them.
        let mut g = group(&[10, 30, 99, 40, 20]);
        let mut positions = vec![Some(0), Some(4), Some(1), Some(3)];
        g.restore_order(&mut positions);
        assert_eq!(g.tabs, [10, 20, 99, 30, 40]);
        assert_eq!(positions, [Some(0), Some(1), Some(3), Some(4)]);
        // A tab that did not open leaves its place to the others.
        let mut g = group(&[2, 1]);
        let mut positions = vec![Some(1), None, Some(0)];
        g.restore_order(&mut positions);
        assert_eq!(g.tabs, [1, 2]);
        assert_eq!(positions, [Some(0), None, Some(1)]);
    }

    #[test]
    fn pushing_keeps_the_tab_showing() {
        let mut g = group(&[1, 2]);
        g.active = 1;
        g.push_tab(3);
        assert_eq!((g.tabs.as_slice(), g.active), (&[1, 2, 3][..], 1));
    }

    #[test]
    fn grouping_moves_the_tabs_and_keeps_the_same_tab_showing() {
        let mut g = group(&[1, 2, 3, 4]);
        g.active = 3;
        let id = g.group_tabs(&[3, 0], None).expect("grouped");
        assert_eq!(g.tabs, [1, 4, 2, 3]);
        assert_eq!(g.tab_group_tabs(id), [1, 4]);
        assert_eq!(g.active_tab(), Some(&4));
    }

    #[test]
    fn a_tab_inserted_inside_a_tab_group_joins_it() {
        let mut g = group(&[1, 2, 3]);
        let id = g.group_tabs(&[0, 1], None).expect("grouped");
        g.insert_tab(1, 9, None);
        assert_eq!(g.tab_group_tabs(id), [1, 9, 2]);
        g.insert_tab(3, 8, None);
        assert_eq!(g.tab_group_tabs(id), [1, 9, 2]);
        g.insert_tab(3, 7, Some(id));
        assert_eq!(g.tab_group_tabs(id), [1, 9, 2, 7]);
    }

    #[test]
    fn removing_tabs_shrinks_and_removes_their_tab_group() {
        let mut g = group(&[1, 2, 3]);
        let id = g.group_tabs(&[1, 2], None).expect("grouped");
        assert_eq!(g.remove_tab(1), 2);
        assert_eq!(g.tab_group_tabs(id), [3]);
        assert_eq!(g.remove_tab(1), 3);
        assert!(g.tab_groups.is_empty());
    }

    #[test]
    fn moving_a_tab_follows_the_pointer_and_the_tab_showing() {
        let mut g = group(&[1, 2, 3, 4]);
        g.active = 0;
        assert_eq!(g.move_tabs(&[0], 3, None), [2]);
        assert_eq!(g.tabs, [2, 3, 1, 4]);
        assert_eq!(g.active_tab(), Some(&1));
    }

    #[test]
    fn moving_several_tabs_keeps_the_tab_showing_and_says_where_they_went() {
        let mut g = group(&[1, 2, 3, 4, 5]);
        g.active = 4;
        assert_eq!(g.move_tabs(&[3, 0], 2, None), [2, 1]);
        assert_eq!(g.tabs, [2, 1, 4, 3, 5]);
        assert_eq!(g.active_tab(), Some(&5));
    }

    #[test]
    fn moving_a_tab_group_moves_its_tabs() {
        let mut g = group(&[1, 2, 3, 4]);
        let id = g.group_tabs(&[0, 1], None).expect("grouped");
        g.move_tab_group(id, 4);
        assert_eq!(g.tabs, [3, 4, 1, 2]);
        assert_eq!(g.tab_group_tabs(id), [1, 2]);
    }

    #[test]
    fn collapsing_the_group_of_the_active_tab_brings_a_neighbor_forward() {
        let mut g = group(&[1, 2, 3, 4]);
        let id = g.group_tabs(&[1, 2], None).expect("grouped");
        g.active = 1;
        assert!(g.set_collapsed(id, true));
        assert_eq!(g.active_tab(), Some(&4));
        // Showing a tab of the group opens it.
        g.activate(1);
        assert!(!g.tab_groups.hidden(1));
        assert!(g.set_collapsed(id, true));
        assert_eq!(g.active_tab(), Some(&4));
    }

    #[test]
    fn the_last_tab_showing_stays_when_its_group_collapses() {
        let mut g = group(&[1, 2]);
        let id = g.group_tabs(&[0, 1], None).expect("grouped");
        assert!(g.set_collapsed(id, true));
        assert_eq!(g.active_tab(), Some(&1));
        g.dissolve(id);
        assert!(!g.set_collapsed(id, true));
    }

    #[test]
    fn ungrouping_and_dissolving_keep_the_tabs() {
        let mut g = group(&[1, 2, 3]);
        let id = g.group_tabs(&[0, 1, 2], None).expect("grouped");
        g.ungroup_tabs(&[1]);
        assert_eq!(g.tabs, [1, 3, 2]);
        assert_eq!(g.tab_group_tabs(id), [1, 3]);
        g.dissolve(id);
        assert!(g.tab_groups.is_empty());
        assert_eq!(g.tabs, [1, 3, 2]);
    }

    /// A group of the tabs `1..=n` with the tabs at `members` in a tab
    /// group, collapsed when `collapsed`.
    fn grouped(n: u32, members: &[usize], collapsed: bool) -> (Group<u32>, TabGroupId) {
        let mut g = group(&(1..=n).collect::<Vec<_>>());
        let id = g.group_tabs(members, None).expect("grouped");
        g.tab_groups.get_mut(id).expect("exists").collapsed = collapsed;
        (g, id)
    }

    #[test]
    fn an_opened_tab_goes_after_the_active_tab_or_its_tab_group() {
        let (mut g, id) = grouped(4, &[1, 2], false);
        // Out of every group: right after the tab showing.
        g.active = 0;
        assert_eq!(g.open_index(), 1);
        // Inside a group, at its start or its end: after the group.
        for active in 1..=2 {
            g.active = active;
            assert_eq!(g.open_index(), 3);
        }
        g.insert_tab(g.open_index(), 9, None);
        assert_eq!(g.tabs, [1, 2, 3, 9, 4]);
        assert_eq!(g.tab_group_tabs(id), [2, 3]);
        assert_eq!(g.active_tab(), Some(&9));
        assert!(g.tab_groups.of(3).is_none());
    }

    #[test]
    fn a_tab_opened_with_nothing_open_or_from_the_last_tab_goes_at_the_end() {
        assert_eq!(group(&[]).open_index(), 0);
        let (mut g, id) = grouped(3, &[1, 2], false);
        g.active = 2;
        assert_eq!(g.open_index(), 3);
        g.insert_tab(3, 7, None);
        assert_eq!(g.tab_group_tabs(id), [2, 3]);
    }

    #[test]
    fn closing_the_active_tab_before_a_collapsed_group_shows_a_tab_that_shows() {
        // Tabs 1 | 2 3 (collapsed) | 4: closing 1 would land on the hidden 2.
        let (mut g, id) = grouped(4, &[1, 2], true);
        g.active = 0;
        assert_eq!(g.remove_tab(0), 1);
        assert_eq!(g.active_tab(), Some(&4));
        assert!(g.tab_groups.get(id).expect("exists").collapsed);
    }

    #[test]
    fn closing_the_last_tab_after_a_collapsed_group_shows_the_one_before_the_group() {
        // Tabs 1 | 2 3 (collapsed) | 4: closing 4 would land on the hidden 3.
        let (mut g, _) = grouped(4, &[1, 2], true);
        g.active = 3;
        assert_eq!(g.remove_tab(3), 4);
        assert_eq!(g.active_tab(), Some(&1));
    }

    #[test]
    fn closing_a_tab_never_leaves_a_hidden_tab_active() {
        for active in [0, 3, 4] {
            for closed in 0..5 {
                let (mut g, _) = grouped(5, &[1, 2], true);
                g.active = active;
                g.remove_tab(closed);
                assert!(
                    !g.tab_groups.hidden(g.active),
                    "closed {closed} with {active} showing: {:?} active {}",
                    g.tabs,
                    g.active
                );
            }
        }
    }

    #[test]
    fn closing_the_only_tab_showing_leaves_the_collapsed_group_to_show() {
        // Everything else is hidden, so the active tab has to be one of those.
        let (mut g, id) = grouped(3, &[0, 1], true);
        g.active = 2;
        g.remove_tab(2);
        assert_eq!(g.tabs, [1, 2]);
        assert!(g.active < 2);
        assert!(g.tab_groups.get(id).is_some());
    }

    #[test]
    fn closing_the_only_tab_of_a_collapsed_group_removes_the_group() {
        let (mut g, id) = grouped(3, &[1], true);
        g.active = 0;
        g.remove_tab(1);
        assert!(g.tab_groups.get(id).is_none());
        assert!(g.tab_groups.is_empty());
        assert_eq!(g.tabs, [1, 3]);
        assert_eq!(g.active_tab(), Some(&1));
    }

    #[test]
    fn closing_the_edges_and_the_middle_of_a_tab_group_keeps_the_rest() {
        for (closed, left) in [(1, [3, 4]), (2, [2, 4]), (3, [2, 3])] {
            let (mut g, id) = grouped(5, &[1, 2, 3], false);
            g.remove_tab(closed);
            assert_eq!(g.tab_group_tabs(id), left, "closed {closed}");
        }
    }

    #[test]
    fn grouping_the_tab_showing_into_a_collapsed_group_opens_it() {
        let (mut g, id) = grouped(3, &[1, 2], true);
        g.active = 0;
        g.group_tabs(&[0], Some(id));
        assert_eq!(g.active_tab(), Some(&1));
        assert!(!g.tab_groups.get(id).expect("exists").collapsed);
    }

    #[test]
    fn grouping_a_tab_that_is_not_showing_into_a_collapsed_group_leaves_it_closed() {
        let (mut g, id) = grouped(3, &[1, 2], true);
        g.active = 0;
        g.group_tabs(&[2], Some(id));
        assert_eq!(g.active_tab(), Some(&1));
        assert!(g.tab_groups.get(id).expect("exists").collapsed);
    }

    #[test]
    fn moving_the_tab_showing_into_a_collapsed_group_opens_it() {
        let (mut g, id) = grouped(3, &[1, 2], true);
        g.active = 0;
        g.move_tabs(&[0], 2, Some(id));
        assert_eq!(g.active_tab(), Some(&1));
        assert!(!g.tab_groups.get(id).expect("exists").collapsed);
    }

    #[test]
    fn ungrouping_the_tab_showing_keeps_it_showing() {
        let (mut g, id) = grouped(4, &[1, 2, 3], false);
        g.active = 2;
        g.ungroup_tabs(&[2]);
        assert_eq!(g.active_tab(), Some(&3));
        assert!(g.tab_groups.of(g.active).is_none());
        assert_eq!(g.tab_group_tabs(id), [2, 4]);
    }

    #[test]
    fn stepping_passes_over_the_tabs_of_collapsed_groups() {
        let (mut g, _) = grouped(5, &[1, 2], true);
        g.active = 0;
        assert_eq!(g.step(true), Some(3));
        g.active = 3;
        assert_eq!(g.step(false), Some(0));
        assert_eq!(g.step(true), Some(4));
        g.active = 4;
        assert_eq!(g.step(true), Some(0));
        assert_eq!(g.step(false), Some(3));
    }

    #[test]
    fn stepping_with_nothing_else_showing_stays_and_with_no_tabs_does_nothing() {
        let (mut g, _) = grouped(3, &[1, 2], true);
        g.active = 0;
        assert_eq!(g.step(true), Some(0));
        assert_eq!(g.step(false), Some(0));
        assert_eq!(group(&[]).step(true), None);
    }

    #[test]
    fn stepping_through_open_tab_groups_visits_every_tab() {
        let (mut g, _) = grouped(4, &[1, 2], false);
        let mut seen = Vec::new();
        for _ in 0..4 {
            seen.push(g.active);
            g.active = g.step(true).expect("steps");
        }
        assert_eq!(seen, [0, 1, 2, 3]);
    }

    #[test]
    fn opening_a_tab_group_shows_the_active_tab_it_hid() {
        // Every tab is in one collapsed group, and the active one hidden.
        let (mut g, id) = grouped(2, &[0, 1], true);
        g.active = 0;
        assert!(g.tab_groups.hidden(0));
        g.set_collapsed(id, false);
        assert_eq!(g.active, 0);
        assert!(!g.tab_groups.hidden(0));
    }
    /// Tabs `1..=count` with the first `pins` pinned.
    fn pinned(count: u32, pins: usize) -> Group<u32> {
        let mut g = group(&(1..=count).collect::<Vec<_>>());
        for _ in 0..pins {
            g.pin(g.pinned_len());
        }
        g
    }

    #[test]
    fn pinning_puts_the_tab_after_the_pinned_ones_and_keeps_the_same_tab_showing() {
        let mut g = group(&[1, 2, 3, 4]);
        g.active = 3;
        assert_eq!(g.pin(2), Some(0));
        assert_eq!(g.tabs, [3, 1, 2, 4]);
        assert_eq!(g.pin(3), Some(1));
        assert_eq!(g.tabs, [3, 4, 1, 2]);
        assert_eq!(g.pinned_len(), 2);
        assert_eq!(g.active_tab(), Some(&4));
    }

    #[test]
    fn a_pinned_tab_cannot_be_pinned_again_and_a_missing_one_cannot_be_pinned() {
        let mut g = pinned(3, 1);
        assert_eq!(g.pin(0), None);
        assert_eq!(g.pin(9), None);
        assert_eq!((g.tabs.as_slice(), g.pinned_len()), (&[1, 2, 3][..], 1));
    }

    #[test]
    fn pinning_takes_a_tab_out_of_its_tab_group_and_leaves_the_group_whole() {
        let mut g = group(&[1, 2, 3, 4]);
        let id = g.group_tabs(&[1, 2, 3], None).expect("grouped");
        // From the middle of the group.
        assert!(g.pin(2).is_some());
        assert_eq!(g.tabs, [3, 1, 2, 4]);
        assert!(g.tab_groups.of(0).is_none());
        assert_eq!(g.tab_group_tabs(id), [2, 4]);
        assert!(g.is_pinned(0));
    }

    #[test]
    fn pinning_the_only_tab_of_a_tab_group_removes_the_group() {
        let mut g = group(&[1, 2]);
        g.group_tabs(&[1], None).expect("grouped");
        g.pin(1);
        assert!(g.tab_groups.is_empty());
    }

    #[test]
    fn unpinning_makes_the_tab_the_first_of_the_others() {
        let mut g = pinned(5, 3);
        assert_eq!(g.unpin(0), Some(2));
        assert_eq!(g.tabs, [2, 3, 1, 4, 5]);
        assert_eq!(g.pinned_len(), 2);
        assert_eq!(g.unpin(2), None);
        assert_eq!(g.unpin(9), None);
    }

    #[test]
    fn unpinning_keeps_the_tab_showing() {
        let mut g = pinned(4, 2);
        g.active = 1;
        g.unpin(0);
        assert_eq!(g.active_tab(), Some(&2));
    }

    #[test]
    fn tabs_that_are_put_somewhere_land_after_the_pinned_ones() {
        let mut g = pinned(4, 2);
        g.insert_tab(0, 9, None);
        assert_eq!(g.tabs, [1, 2, 9, 3, 4]);
        g.insert_tab(1, 8, None);
        assert_eq!(g.tabs, [1, 2, 8, 9, 3, 4]);
        assert_eq!(g.pinned_len(), 2);
        assert_eq!(g.active_tab(), Some(&8));
    }

    #[test]
    fn a_tab_opened_from_a_pinned_one_lands_after_the_pinned_ones() {
        let mut g = pinned(3, 2);
        g.active = 0;
        g.insert_tab(g.open_index(), 9, None);
        assert_eq!(g.tabs, [1, 2, 9, 3]);
    }

    #[test]
    fn closing_a_pinned_tab_unpins_nothing_else() {
        let mut g = pinned(4, 3);
        assert_eq!(g.remove_tab(1), 2);
        assert_eq!((g.tabs.as_slice(), g.pinned_len()), (&[1, 3, 4][..], 2));
        assert_eq!(g.remove_tab(2), 4);
        assert_eq!(g.pinned_len(), 2);
        g.remove_tab(0);
        g.remove_tab(0);
        assert_eq!((g.tabs.as_slice(), g.pinned_len()), (&[][..], 0));
    }

    #[test]
    fn pinned_tabs_are_moved_among_themselves_and_never_past_the_boundary() {
        let mut g = pinned(5, 3);
        assert_eq!(g.move_tabs(&[0], 2, None), [1]);
        assert_eq!(g.tabs, [2, 1, 3, 4, 5]);
        // Dropped among the others, it goes to the end of the pinned ones.
        assert_eq!(g.move_tabs(&[0], 5, None), [2]);
        assert_eq!(g.tabs, [1, 3, 2, 4, 5]);
        assert_eq!(g.pinned_len(), 3);
    }

    #[test]
    fn other_tabs_are_moved_among_themselves_and_never_before_the_boundary() {
        let mut g = pinned(5, 2);
        assert_eq!(g.move_tabs(&[4], 0, None), [2]);
        assert_eq!(g.tabs, [1, 2, 5, 3, 4]);
        assert_eq!(g.move_tabs(&[2], 1, None), [2]);
        assert_eq!(g.tabs, [1, 2, 5, 3, 4]);
        assert_eq!(g.pinned_len(), 2);
    }

    #[test]
    fn picked_pinned_and_other_tabs_move_each_on_their_own_side() {
        let mut g = pinned(6, 2);
        // Tabs 2 and 5, dropped before tab 4: the pin stays in front, the other goes there.
        let landed = g.move_tabs(&[1, 4], 3, None);
        assert_eq!(g.tabs, [1, 2, 3, 5, 4, 6]);
        assert_eq!(landed, [1, 3]);
        assert_eq!(g.pinned_len(), 2);
    }

    #[test]
    fn pinned_tabs_do_not_join_tab_groups() {
        let mut g = pinned(4, 1);
        assert_eq!(g.group_tabs(&[0], None), None);
        let id = g.group_tabs(&[0, 2], None).expect("grouped");
        assert_eq!(g.tab_group_tabs(id), [3]);
        assert_eq!(g.tabs, [1, 2, 3, 4]);
        assert!(g.is_pinned(0));
    }

    #[test]
    fn a_tab_group_is_never_moved_before_the_pinned_tabs() {
        let mut g = pinned(5, 2);
        let id = g.group_tabs(&[3, 4], None).expect("grouped");
        g.move_tab_group(id, 0);
        assert_eq!(g.tabs, [1, 2, 4, 5, 3]);
        assert_eq!(g.tab_group_tabs(id), [4, 5]);
    }

    #[test]
    fn a_tab_group_dropped_in_the_pinned_tabs_is_dropped_after_them() {
        let mut g = pinned(4, 2);
        let id = g.group_tabs(&[3], None).expect("grouped");
        g.move_tab_group(id, 1);
        assert_eq!(g.tabs, [1, 2, 4, 3]);
        assert_eq!(g.pinned_len(), 2);
    }

    #[test]
    fn restoring_pins_puts_the_pinned_tabs_first_in_the_order_they_were_written() {
        // Written as 10, 20, 30 with the first two pinned; opened as 30, 10, 20 and 99.
        let mut g = group(&[30, 10, 20, 99]);
        let mut positions = vec![Some(1), Some(2), Some(0)];
        g.restore_pins(&mut positions, 2);
        assert_eq!(g.tabs, [10, 20, 30, 99]);
        assert_eq!(g.pinned_len(), 2);
        assert_eq!(positions, [Some(0), Some(1), Some(2)]);
    }

    #[test]
    fn a_pinned_tab_that_did_not_open_is_not_counted() {
        let mut g = group(&[20, 30]);
        let mut positions = vec![None, Some(0), Some(1)];
        g.restore_pins(&mut positions, 2);
        assert_eq!(g.tabs, [20, 30]);
        assert_eq!(g.pinned_len(), 1);
    }

    #[test]
    fn pins_do_not_reach_into_a_tab_group_written_over_them() {
        let mut g = pinned(4, 3);
        g.tab_groups = TabGroups::from_shapes(
            4,
            &[crate::group::TabGroupShape {
                name: String::new(),
                color: crate::group::TabGroupColor::Blue,
                icon: None,
                collapsed: false,
                locked: false,
                start: 1,
                len: 2,
            }],
        );
        g.keep_pins_out_of_tab_groups();
        assert_eq!(g.pinned_len(), 1);
    }
}
