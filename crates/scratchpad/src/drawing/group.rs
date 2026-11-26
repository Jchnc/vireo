//! Groups: elements that are picked, moved, turned, copied and deleted as one.
//!
//! An element names the groups it is in, the innermost first, so that a group may hold groups.
//! Clicking an element picks the largest group it is in; once that group is entered, which
//! double clicking one of its elements does, a click picks the next group inside it, down to the
//! elements themselves. A group that has one element left is not one: nothing is picked or
//! entered by it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::board::Board;
use super::shape::Element;

/// The groups of a stack of elements, worked out once for what is done with all of them.
#[derive(Clone, Debug, Default)]
pub struct Groups {
    /// The keys of the elements of each group that has more than one, in the order they are
    /// stacked.
    members: HashMap<u64, Vec<u64>>,
    /// For each element in a group of more than one, the groups it is in, the innermost first.
    chains: HashMap<u64, Vec<u64>>,
}

impl Groups {
    /// The groups among `elements`.
    pub fn of(elements: &[Arc<Element>]) -> Self {
        let mut all: HashMap<u64, Vec<u64>> = HashMap::new();
        for element in elements {
            for group in &element.groups {
                all.entry(*group).or_default().push(element.key);
            }
        }
        all.retain(|_, members| members.len() > 1);
        let chains = elements
            .iter()
            .filter_map(|element| {
                let chain: Vec<u64> = element
                    .groups
                    .iter()
                    .copied()
                    .filter(|group| all.contains_key(group))
                    .collect();
                (!chain.is_empty()).then_some((element.key, chain))
            })
            .collect();
        Self {
            members: all,
            chains,
        }
    }

    /// Whether there is no group at all.
    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// The keys of the elements of `group`, in the order they are stacked.
    pub fn members(&self, group: u64) -> &[u64] {
        self.members.get(&group).map_or(&[], Vec::as_slice)
    }

    /// The groups the element `key` is in, the innermost first.
    pub fn chain(&self, key: u64) -> &[u64] {
        self.chains.get(&key).map_or(&[], Vec::as_slice)
    }

    /// The group that a click on the element `key` picks, when the group `within` has been
    /// entered: the largest group it is in, or when it is in `within` the one just inside that.
    /// `None` when it is the element alone that is picked.
    pub fn picked(&self, key: u64, within: Option<u64>) -> Option<u64> {
        let chain = self.chains.get(&key)?;
        match within.and_then(|inside| chain.iter().position(|group| *group == inside)) {
            Some(0) => None,
            Some(at) => Some(chain[at - 1]),
            None => chain.last().copied(),
        }
    }

    /// The keys that a click on the element `key` picks: its group, or itself.
    pub fn click(&self, key: u64, within: Option<u64>) -> Vec<u64> {
        match self.picked(key, within) {
            Some(group) => self.members(group).to_vec(),
            None => vec![key],
        }
    }

    /// `keys` and all the others of the groups a click on each would pick, each once.
    pub fn expand(&self, keys: &[u64], within: Option<u64>) -> Vec<u64> {
        let mut seen = HashSet::new();
        let mut all = Vec::new();
        for key in keys {
            for picked in self.click(*key, within) {
                if seen.insert(picked) {
                    all.push(picked);
                }
            }
        }
        all
    }

    /// The groups that `keys` are all of: for each element, the largest group it is in that has
    /// no element outside `keys`. These are the groups ungrouping takes apart.
    pub fn whole(&self, keys: &[u64]) -> Vec<u64> {
        let picked: HashSet<u64> = keys.iter().copied().collect();
        let mut found = Vec::new();
        for key in keys {
            let largest = self.chain(*key).iter().rev().find(|group| {
                self.members(**group)
                    .iter()
                    .all(|member| picked.contains(member))
            });
            if let Some(group) = largest
                && !found.contains(group)
            {
                found.push(*group);
            }
        }
        found
    }
}

impl Board {
    /// The groups of the drawing.
    pub fn groups(&self) -> Groups {
        Groups::of(self.elements())
    }

    /// Puts the elements called `keys` in a group of their own, as one step that can be undone,
    /// and returns its name. Nothing is done, and there is no name, for fewer than two elements
    /// or for elements that are a group already.
    pub fn group(&mut self, keys: &[u64]) -> Option<u64> {
        let wanted: Vec<u64> = self
            .elements()
            .iter()
            .map(|element| element.key)
            .filter(|key| keys.contains(key))
            .collect();
        if wanted.len() < 2 {
            return None;
        }
        let groups = self.groups();
        if let [only] = groups.whole(&wanted).as_slice()
            && groups.members(*only).len() == wanted.len()
        {
            return None;
        }
        let group = self.take_id();
        self.replace_with(&wanted, false, |element, id| {
            let mut next = element.clone();
            next.id = id;
            next.groups.push(group);
            next
        });
        Some(group)
    }

    /// Takes apart the groups that `keys` are all of, as one step that can be undone: only the
    /// outermost of each, so that a group inside it stays. Returns how many elements were
    /// freed of a group.
    pub fn ungroup(&mut self, keys: &[u64]) -> usize {
        let groups = self.groups();
        let apart = groups.whole(keys);
        if apart.is_empty() {
            return 0;
        }
        let freed: Vec<u64> = apart
            .iter()
            .flat_map(|group| groups.members(*group).iter().copied())
            .collect();
        self.replace_with(&freed, false, |element, id| {
            let mut next = element.clone();
            next.id = id;
            next.groups.retain(|group| !apart.contains(group));
            next
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::{Shape, Style};

    fn board(count: usize) -> (Board, Vec<u64>) {
        let mut board = Board::new("g");
        let keys = (0..count)
            .map(|at| {
                #[allow(clippy::cast_precision_loss)]
                let x = at as f32 * 100.0;
                let shape = Shape::rect([x, 0.0], [x + 50.0, 50.0]).expect("big");
                board.add(shape, &Style::default()).key
            })
            .collect();
        (board, keys)
    }

    fn picked(board: &Board, key: u64, within: Option<u64>) -> Vec<u64> {
        board.groups().click(key, within)
    }

    #[test]
    fn clicking_a_member_picks_the_whole_group_and_other_elements_alone() {
        let (mut board, keys) = board(4);
        let group = board.group(&keys[..3]).expect("grouped");
        assert_eq!(picked(&board, keys[1], None), keys[..3]);
        assert_eq!(picked(&board, keys[3], None), [keys[3]]);
        assert_eq!(board.groups().members(group), &keys[..3]);
    }

    #[test]
    fn a_group_of_groups_picks_the_largest_and_entering_goes_one_level_down() {
        let (mut board, keys) = board(5);
        let inner = board.group(&keys[..2]).expect("inner");
        let outer = board.group(&keys[..4]).expect("outer");
        let groups = board.groups();
        assert_eq!(groups.picked(keys[0], None), Some(outer));
        assert_eq!(groups.click(keys[0], None), keys[..4]);
        // Entered, the outer group gives way to what is inside it.
        assert_eq!(groups.picked(keys[0], Some(outer)), Some(inner));
        assert_eq!(groups.click(keys[0], Some(outer)), keys[..2]);
        assert_eq!(groups.click(keys[2], Some(outer)), [keys[2]]);
        // Inside the innermost, an element is picked alone.
        assert_eq!(groups.click(keys[0], Some(inner)), [keys[0]]);
        // A group that was not entered does not matter for what is outside it.
        assert_eq!(groups.click(keys[4], Some(outer)), [keys[4]]);
    }

    #[test]
    fn grouping_needs_two_elements_and_does_not_regroup_a_group() {
        let (mut board, keys) = board(3);
        assert_eq!(board.group(&keys[..1]), None);
        assert_eq!(board.group(&[]), None);
        assert_eq!(board.group(&[keys[0], 999]), None, "a stranger is none");
        assert!(board.group(&keys[..2]).is_some());
        assert_eq!(board.group(&keys[..2]), None, "already one group");
        assert!(board.group(&keys).is_some(), "a bigger group is another");
    }

    #[test]
    fn ungrouping_takes_apart_the_outermost_group_only() {
        let (mut board, keys) = board(4);
        let inner = board.group(&keys[..2]).expect("inner");
        board.group(&keys).expect("outer");
        assert_eq!(board.ungroup(&keys), 4);
        let groups = board.groups();
        assert_eq!(groups.members(inner), &keys[..2], "the inner one stays");
        assert_eq!(groups.click(keys[3], None), [keys[3]]);
        assert_eq!(board.ungroup(&keys[..2]), 2);
        assert!(board.groups().is_empty());
        assert_eq!(board.ungroup(&keys), 0, "nothing left to take apart");
    }

    #[test]
    fn some_of_a_group_cannot_be_ungrouped() {
        let (mut board, keys) = board(3);
        board.group(&keys).expect("grouped");
        assert_eq!(board.ungroup(&keys[..2]), 0);
        assert_eq!(board.groups().click(keys[0], None), keys);
    }

    #[test]
    fn grouping_and_ungrouping_are_steps_that_can_be_undone() {
        let (mut board, keys) = board(2);
        board.group(&keys).expect("grouped");
        assert!(board.undo());
        assert!(board.groups().is_empty());
        assert!(board.redo());
        assert_eq!(board.groups().click(keys[0], None), keys);
        board.ungroup(&keys);
        assert!(board.groups().is_empty());
        assert!(board.undo());
        assert_eq!(board.groups().click(keys[1], None), keys);
    }

    #[test]
    fn a_group_with_one_element_left_is_no_group() {
        let (mut board, keys) = board(3);
        board.group(&keys).expect("grouped");
        board.remove(&keys[1..]);
        let groups = board.groups();
        assert!(groups.is_empty());
        assert_eq!(groups.click(keys[0], None), [keys[0]]);
    }

    #[test]
    fn expanding_picks_each_group_once_in_the_order_given() {
        let (mut board, keys) = board(4);
        board.group(&keys[..2]).expect("grouped");
        let groups = board.groups();
        assert_eq!(
            groups.expand(&[keys[3], keys[1], keys[0]], None),
            [keys[3], keys[0], keys[1]]
        );
    }

    #[test]
    fn copies_of_a_group_are_a_group_of_their_own() {
        let (mut board, keys) = board(3);
        let group = board.group(&keys[..2]).expect("grouped");
        let copies = board.duplicate(&keys, [10.0, 10.0]);
        assert_eq!(copies.len(), 3);
        let groups = board.groups();
        assert_eq!(groups.members(group), &keys[..2], "the first is untouched");
        assert_eq!(groups.click(copies[0], None), copies[..2]);
        assert_eq!(groups.click(copies[2], None), [copies[2]]);
    }

    #[test]
    fn groups_are_kept_by_the_file_and_an_old_file_has_none() {
        let (mut board, keys) = board(3);
        let group = board.group(&keys[..2]).expect("grouped");
        let text = String::from_utf8(board.saved().to_bytes().expect("writes")).expect("text");
        assert!(text.contains("groups"), "{text}");
        let again = Board::parse(text.as_bytes()).expect("reads");
        assert_eq!(again.groups().members(group), &keys[..2]);
        // New names do not collide with the groups of the file.
        let mut again = again;
        let fresh = again
            .add(
                Shape::rect([0.0, 100.0], [10.0, 110.0]).expect("big"),
                &Style::default(),
            )
            .key;
        assert!(fresh > group);
        let old = r#"{"version":2,"title":"t","elements":[
            {"id":1,"shape":{"type":"rect","min":[0,0],"max":[9,9]}},
            {"id":2,"shape":{"type":"rect","min":[20,0],"max":[29,9]}}]}"#;
        let board = Board::parse(old.as_bytes()).expect("reads");
        assert!(board.groups().is_empty());
        let rewritten = String::from_utf8(board.saved().to_bytes().expect("writes")).expect("text");
        assert!(
            !rewritten.contains("groups"),
            "an ungrouped element says nothing"
        );
    }

    #[test]
    fn what_a_click_picks_moves_together() {
        let (mut board, keys) = board(3);
        board.group(&keys[..2]).expect("grouped");
        let picked = board.groups().click(keys[0], None);
        board.translate(&picked, [5.0, 0.0]);
        let left = |key: u64| board.element(key).expect("there").extent().0[0];
        assert!((left(keys[0]) - 5.0).abs() < 1e-3);
        assert!((left(keys[1]) - 105.0).abs() < 1e-3, "the second went too");
        assert!((left(keys[2]) - 200.0).abs() < 1e-3, "the third did not");
    }
}
