//! The tabs of a group, changed in ways that keep its tab groups whole.

use super::Group;
use super::tab_group::{Order, TabGroupId};

impl<T> Group<T> {
    /// Adds `tab` at `index` (the end when past it) and shows it. It joins
    /// the tab group it lands inside of, or `join` when that is next to it.
    pub(super) fn insert_tab(&mut self, index: usize, tab: T, join: Option<TabGroupId>) {
        let index = index.min(self.tabs.len());
        self.tab_groups.insert_slot(index, join);
        self.tabs.insert(index, tab);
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

    /// Takes the tab at `index` out; the active tab stays the same one.
    pub(super) fn remove_tab(&mut self, index: usize) -> T {
        self.tab_groups.remove_slot(index);
        let tab = self.tabs.remove(index);
        self.closed(index);
        tab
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

    /// Puts the tabs at `selected` in tab group `target`, or a new one,
    /// moving them next to each other.
    pub(crate) fn group_tabs(
        &mut self,
        selected: &[usize],
        target: Option<TabGroupId>,
    ) -> Option<TabGroupId> {
        let (id, order) = self.tab_groups.group_tabs(selected, target)?;
        self.apply(&order);
        Some(id)
    }

    /// Takes the tabs at `selected` out of their tab groups.
    pub(crate) fn ungroup_tabs(&mut self, selected: &[usize]) {
        let order = self.tab_groups.ungroup_tabs(selected);
        self.apply(&order);
    }

    /// Moves the tabs at `selected` together, keeping their strip order, to
    /// just before the tab at `gap`. They join the tab group they land
    /// inside of, or `join` when that is next to the place. Returns where
    /// each of them landed, in the order they were given.
    pub(crate) fn move_tabs(
        &mut self,
        selected: &[usize],
        gap: usize,
        join: Option<TabGroupId>,
    ) -> Vec<usize> {
        let order = self.tab_groups.move_tabs(selected, gap, join);
        self.apply(&order);
        selected
            .iter()
            .map(|&from| order.iter().position(|&at| at == from).unwrap_or(from))
            .collect()
    }

    /// Moves a whole tab group before the tab at `gap`.
    pub(crate) fn move_tab_group(&mut self, id: TabGroupId, gap: usize) {
        let order = self.tab_groups.move_group(id, gap);
        self.apply(&order);
    }

    /// Makes a tab group's tabs an ordinary run again.
    pub(crate) fn dissolve(&mut self, id: TabGroupId) {
        self.tab_groups.dissolve(id);
    }

    /// Hides or shows the tabs of a tab group. Collapsing the one that holds
    /// the active tab brings forward the nearest tab left showing, if any.
    /// Returns whether there is such a group.
    pub(crate) fn set_collapsed(&mut self, id: TabGroupId, collapsed: bool) -> bool {
        let Some(span) = self.tab_groups.span(id) else {
            return false;
        };
        if collapsed && span.contains(&self.active) {
            let showing = |at: &usize| !span.contains(at) && !self.tab_groups.hidden(*at);
            let nearest = (span.end..self.tabs.len())
                .find(showing)
                .or_else(|| (0..span.start).rev().find(showing));
            if let Some(nearest) = nearest {
                self.active = nearest;
            }
        }
        if let Some(group) = self.tab_groups.get_mut(id) {
            group.collapsed = collapsed;
        }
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
}
