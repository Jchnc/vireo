//! The editor area as groups of tabs in a tree of splits: the model behind
//! split editors, free of any view.
//!
//! A [`Groups`] is a tree whose leaves are [`Group`]s, each with its own
//! tabs and active tab, and whose branches split their room among their
//! children, side by side or stacked. Exactly one group has the focus.
//! Sizes are weights: a child takes its weight's share of its branch.

mod arrange;
mod closed;
mod history;
mod saved;
mod shape;
mod tab_group;
mod zone;

use serde::{Deserialize, Serialize};

pub(crate) use self::closed::{Batch, ClosedTab, ClosedTabs, Closure, Membership, Page};
pub(crate) use self::history::{Change, History};
pub(crate) use self::saved::{SavedGroup, SavedGroups};
#[cfg(test)]
pub(crate) use self::shape::Branch;
pub(crate) use self::shape::Shape;
pub(crate) use self::tab_group::{
    Entry, GroupIcon, Kept, Look, TabGroup, TabGroupColor, TabGroupId, TabGroupShape, TabGroups,
    landing,
};
pub(crate) use self::zone::Zone;

/// The least a group keeps along its branch, in pixels, when its edge is
/// dragged.
pub(crate) const MIN_SIZE: f32 = 160.0;

/// Names a group for as long as it lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct GroupId(u32);

impl GroupId {
    pub(crate) fn get(self) -> u32 {
        self.0
    }
}

/// The way a branch lays out its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Axis {
    /// Side by side.
    Horizontal,
    /// One above the other.
    Vertical,
}

/// An edge of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    /// The axis a group split on this side shares with the one it split.
    pub(crate) fn axis(self) -> Axis {
        match self {
            Self::Left | Self::Right => Axis::Horizontal,
            Self::Top | Self::Bottom => Axis::Vertical,
        }
    }

    /// Whether the new group comes after the one it splits.
    pub(crate) fn after(self) -> bool {
        matches!(self, Self::Right | Self::Bottom)
    }
}

/// The tabs of one group and the one showing.
///
/// Tabs are added and taken out through the group's own methods, which keep
/// its tab groups in step with them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Group<T> {
    pub id: GroupId,
    pub tabs: Vec<T>,
    /// Index in `tabs` of the active tab; meaningless while there are none.
    pub active: usize,
    /// The named runs of neighboring tabs.
    pub tab_groups: TabGroups,
    /// How many of the first tabs are pinned. Pinned tabs are always the
    /// first ones and belong to no tab group.
    pinned: usize,
}

impl<T> Group<T> {
    fn new(id: GroupId) -> Self {
        Self {
            id,
            tabs: Vec::new(),
            active: 0,
            tab_groups: TabGroups::default(),
            pinned: 0,
        }
    }

    /// How many of the first tabs are pinned.
    pub(crate) fn pinned_len(&self) -> usize {
        self.pinned
    }

    /// Whether the tab at `index` is pinned.
    pub(crate) fn is_pinned(&self, index: usize) -> bool {
        index < self.pinned
    }

    /// The tab showing.
    pub(crate) fn active_tab(&self) -> Option<&T> {
        self.tabs.get(self.active)
    }

    /// Keeps `active` pointing at a tab after one was removed at `index`.
    fn closed(&mut self, index: usize) {
        if index < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
    }
}

/// A leaf of the tree, or a branch that shares its room among children.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Node<T> {
    Group(Group<T>),
    Split(Split<T>),
}

/// A branch: children laid out along `axis`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Split<T> {
    pub axis: Axis,
    pub children: Vec<Child<T>>,
}

/// A child of a branch and the weight of its share.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Child<T> {
    pub weight: f32,
    pub node: Node<T>,
}

impl<T> Split<T> {
    /// The share of the branch each child takes; they add up to one.
    pub(crate) fn fractions(&self) -> Vec<f32> {
        let total: f32 = self.children.iter().map(|child| child.weight).sum();
        self.children
            .iter()
            .map(|child| child.weight / total)
            .collect()
    }
}

impl<T> Node<T> {
    fn leaves<'a>(&'a self, out: &mut Vec<&'a Group<T>>) {
        match self {
            Self::Group(group) => out.push(group),
            Self::Split(split) => {
                for child in &split.children {
                    child.node.leaves(out);
                }
            }
        }
    }

    fn leaves_mut<'a>(&'a mut self, out: &mut Vec<&'a mut Group<T>>) {
        match self {
            Self::Group(group) => out.push(group),
            Self::Split(split) => {
                for child in &mut split.children {
                    child.node.leaves_mut(out);
                }
            }
        }
    }

    fn find(&self, id: GroupId) -> Option<&Group<T>> {
        match self {
            Self::Group(group) => (group.id == id).then_some(group),
            Self::Split(split) => split.children.iter().find_map(|child| child.node.find(id)),
        }
    }

    fn find_mut(&mut self, id: GroupId) -> Option<&mut Group<T>> {
        match self {
            Self::Group(group) => (group.id == id).then_some(group),
            Self::Split(split) => split
                .children
                .iter_mut()
                .find_map(|child| child.node.find_mut(id)),
        }
    }

    /// The child indexes leading to the group `id`.
    fn path_to(&self, id: GroupId) -> Option<Vec<usize>> {
        match self {
            Self::Group(group) => (group.id == id).then(Vec::new),
            Self::Split(split) => split.children.iter().enumerate().find_map(|(at, child)| {
                let mut path = child.node.path_to(id)?;
                path.insert(0, at);
                Some(path)
            }),
        }
    }

    /// The branch at the end of `path`.
    fn split_mut(&mut self, path: &[usize]) -> Option<&mut Split<T>> {
        let Self::Split(split) = self else {
            return None;
        };
        match path.split_first() {
            None => Some(split),
            Some((&at, rest)) => split.children.get_mut(at)?.node.split_mut(rest),
        }
    }

    /// The tree with branches of one child replaced by it, and branches
    /// inside a branch of the same axis merged into it.
    fn simplified(self) -> Self {
        let Self::Split(split) = self else {
            return self;
        };
        let axis = split.axis;
        let mut children = Vec::with_capacity(split.children.len());
        for Child { weight, node } in split.children {
            match node.simplified() {
                Self::Split(inner) if inner.axis == axis => {
                    let total: f32 = inner.children.iter().map(|child| child.weight).sum();
                    children.extend(inner.children.into_iter().map(|child| Child {
                        weight: weight * child.weight / total,
                        node: child.node,
                    }));
                }
                node => children.push(Child { weight, node }),
            }
        }
        match <[Child<T>; 1]>::try_from(children) {
            Ok([only]) => only.node,
            Err(children) => Self::Split(Split { axis, children }),
        }
    }
}

/// The groups of the editor area.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Groups<T> {
    root: Node<T>,
    focused: GroupId,
    next: u32,
}

impl<T> Default for Groups<T> {
    /// One empty group.
    fn default() -> Self {
        let id = GroupId(0);
        Self {
            root: Node::Group(Group::new(id)),
            focused: id,
            next: 1,
        }
    }
}

impl<T> Groups<T> {
    pub(crate) fn root(&self) -> &Node<T> {
        &self.root
    }

    /// The group with the focus.
    pub(crate) fn focused(&self) -> GroupId {
        self.focused
    }

    /// Gives `id` the focus; whether there is such a group.
    pub(crate) fn focus(&mut self, id: GroupId) -> bool {
        let found = self.get(id).is_some();
        if found {
            self.focused = id;
        }
        found
    }

    /// The groups in reading order: left to right, top to bottom.
    pub(crate) fn groups(&self) -> Vec<&Group<T>> {
        let mut leaves = Vec::new();
        self.root.leaves(&mut leaves);
        leaves
    }

    pub(crate) fn ids(&self) -> Vec<GroupId> {
        self.groups().into_iter().map(|group| group.id).collect()
    }

    pub(crate) fn len(&self) -> usize {
        self.groups().len()
    }

    pub(crate) fn get(&self, id: GroupId) -> Option<&Group<T>> {
        self.root.find(id)
    }

    pub(crate) fn get_mut(&mut self, id: GroupId) -> Option<&mut Group<T>> {
        self.root.find_mut(id)
    }

    /// The group with the focus.
    pub(crate) fn focused_group(&self) -> &Group<T> {
        self.get(self.focused)
            .expect("the focused group is in the tree")
    }

    /// The `n`th group in reading order.
    pub(crate) fn nth(&self, n: usize) -> Option<GroupId> {
        self.groups().get(n).map(|group| group.id)
    }

    /// The group after or before `from` in reading order, wrapping around.
    pub(crate) fn step(&self, from: GroupId, forward: bool) -> GroupId {
        let ids = self.ids();
        let at = ids.iter().position(|id| *id == from).unwrap_or(0);
        let next = if forward {
            (at + 1) % ids.len()
        } else {
            (at + ids.len() - 1) % ids.len()
        };
        ids[next]
    }

    /// Adds an empty group on `side` of `target`, sharing the room `target`
    /// had; returns it.
    pub(crate) fn split(&mut self, target: GroupId, side: Side) -> Option<GroupId> {
        let path = self.root.path_to(target)?;
        let id = GroupId(self.next);
        self.next += 1;
        let fresh = Node::Group(Group::new(id));
        let axis = side.axis();
        if let Some((&at, parent)) = path.split_last()
            && let Some(branch) = self.root.split_mut(parent)
            && branch.axis == axis
        {
            let half = branch.children[at].weight / 2.0;
            branch.children[at].weight = half;
            let child = Child {
                weight: half,
                node: fresh,
            };
            branch
                .children
                .insert(at + usize::from(side.after()), child);
            return Some(id);
        }
        // Another axis, or the only group: a branch takes its place.
        let slot = self.slot_mut(&path)?;
        let old = std::mem::replace(slot, Node::Group(Group::new(id)));
        let (old, fresh) = (
            Child {
                weight: 1.0,
                node: old,
            },
            Child {
                weight: 1.0,
                node: fresh,
            },
        );
        let children = if side.after() {
            vec![old, fresh]
        } else {
            vec![fresh, old]
        };
        *slot = Node::Split(Split { axis, children });
        Some(id)
    }

    /// The node at the end of `path`.
    fn slot_mut(&mut self, path: &[usize]) -> Option<&mut Node<T>> {
        let mut node = &mut self.root;
        for &at in path {
            let Node::Split(split) = node else {
                return None;
            };
            node = &mut split.children.get_mut(at)?.node;
        }
        Some(node)
    }

    /// Takes the group out of the tree, giving its room to a neighbor;
    /// `None` for the last group. The focus moves to a neighbor when the
    /// group had it.
    pub(crate) fn remove(&mut self, id: GroupId) -> Option<Group<T>> {
        let ids = self.ids();
        if ids.len() < 2 {
            return None;
        }
        let path = self.root.path_to(id)?;
        let (&at, parent) = path.split_last()?;
        let branch = self.root.split_mut(parent)?;
        let Child { weight, node } = branch.children.remove(at);
        let heir = at.saturating_sub(1).min(branch.children.len() - 1);
        branch.children[heir].weight += weight;
        let Node::Group(group) = node else {
            return None;
        };
        let root = std::mem::replace(&mut self.root, Node::Group(Group::new(id)));
        self.root = root.simplified();
        if self.focused == id {
            let place = ids.iter().position(|other| *other == id)?;
            self.focused = ids[if place == 0 { 1 } else { place - 1 }];
        }
        Some(group)
    }

    /// Puts the divider after child `divider` of the branch at `split` at
    /// `position` pixels from the branch's start, within the room of the two
    /// children it separates. `total` is the branch's size in pixels.
    pub(crate) fn resize(&mut self, split: &[usize], divider: usize, position: f32, total: f32) {
        let Some(branch) = self.root.split_mut(split) else {
            return;
        };
        if total <= 0.0 || divider + 1 >= branch.children.len() {
            return;
        }
        let sum: f32 = branch.children.iter().map(|child| child.weight).sum();
        let size = |child: &Child<T>| child.weight / sum * total;
        let before: f32 = branch.children[..divider].iter().map(size).sum();
        let pair = size(&branch.children[divider]) + size(&branch.children[divider + 1]);
        if pair < 2.0 * MIN_SIZE {
            return;
        }
        let first = (position - before).clamp(MIN_SIZE, pair - MIN_SIZE);
        let scale = sum / total;
        branch.children[divider].weight = first * scale;
        branch.children[divider + 1].weight = (pair - first) * scale;
    }

    /// Gives every child of the branch at `split` the same room.
    pub(crate) fn equalize(&mut self, split: &[usize]) {
        if let Some(branch) = self.root.split_mut(split) {
            for child in &mut branch.children {
                child.weight = 1.0;
            }
        }
    }

    /// Whether `tab` is in a locked tab group.
    pub(crate) fn is_locked(&self, tab: &T) -> bool
    where
        T: PartialEq,
    {
        self.locate(tab).is_some_and(|(id, at)| {
            self.get(id)
                .is_some_and(|group| group.tab_groups.is_locked(at))
        })
    }

    /// Where `tab` is: its group and index.
    pub(crate) fn locate(&self, tab: &T) -> Option<(GroupId, usize)>
    where
        T: PartialEq,
    {
        self.groups().into_iter().find_map(|group| {
            let at = group.tabs.iter().position(|other| other == tab)?;
            Some((group.id, at))
        })
    }

    /// Adds `tab` to the group at `index` (the end when past it) and makes
    /// it the active one.
    pub(crate) fn insert(&mut self, id: GroupId, index: usize, tab: T) {
        self.insert_joining(id, index, tab, None);
    }

    /// As [`Self::insert`], joining the tab group `join` when it is next to
    /// the place.
    pub(crate) fn insert_joining(
        &mut self,
        id: GroupId,
        index: usize,
        tab: T,
        join: Option<TabGroupId>,
    ) {
        if let Some(group) = self.get_mut(id) {
            group.insert_tab(index, tab, join);
        }
    }

    /// As [`Self::insert_joining`], for a tab that was pinned where it came
    /// from: it stays pinned when the place is among the pinned tabs of the
    /// group or right after them.
    pub(crate) fn insert_keeping_pin(
        &mut self,
        id: GroupId,
        index: usize,
        tab: T,
        (join, was_pinned): (Option<TabGroupId>, bool),
    ) {
        match self.get_mut(id) {
            Some(group) if was_pinned && index <= group.pinned => group.insert_pinned(index, tab),
            _ => self.insert_joining(id, index, tab, join),
        }
    }

    /// Adds `tab`, a tab that is opened rather than put somewhere, to the
    /// group right after its active tab, or after the tab group the active
    /// tab is in, so that it joins none. It becomes the active one.
    pub(crate) fn open(&mut self, id: GroupId, tab: T) {
        if let Some(group) = self.get_mut(id) {
            group.insert_tab(group.open_index(), tab, None);
        }
    }

    /// Takes `tab` out of its tab group, if it is in one.
    pub(crate) fn ungroup(&mut self, tab: &T)
    where
        T: PartialEq,
    {
        if let Some((id, index)) = self.locate(tab)
            && let Some(group) = self.get_mut(id)
        {
            group.ungroup_tabs(&[index]);
        }
    }

    /// Adds `tab` at the end of the group behind the others: the active tab
    /// stays, unless there was none.
    pub(crate) fn append(&mut self, id: GroupId, tab: T) {
        if let Some(group) = self.get_mut(id) {
            group.push_tab(tab);
        }
    }

    /// Puts `new` where `old` is, keeping the active tab.
    pub(crate) fn replace(&mut self, old: &T, new: T) -> bool
    where
        T: PartialEq,
    {
        let Some((id, index)) = self.locate(old) else {
            return false;
        };
        if let Some(group) = self.get_mut(id) {
            group.tabs[index] = new;
        }
        true
    }

    /// Takes `tab` out of its group, which keeps an active tab; returns
    /// where it was.
    pub(crate) fn take(&mut self, tab: &T) -> Option<(GroupId, usize)>
    where
        T: PartialEq,
    {
        let (id, index) = self.locate(tab)?;
        self.get_mut(id)?.remove_tab(index);
        Some((id, index))
    }

    /// Whether a command that closes many tabs leaves `tab` open: it is in a
    /// locked tab group, or pinned when `pins` says pinned tabs are kept too.
    pub(crate) fn is_spared(&self, tab: &T, pins: bool) -> bool
    where
        T: PartialEq,
    {
        self.is_locked(tab) || (pins && self.is_pinned(tab))
    }

    /// Whether `tab` is pinned.
    pub(crate) fn is_pinned(&self, tab: &T) -> bool
    where
        T: PartialEq,
    {
        self.locate(tab)
            .is_some_and(|(id, at)| self.get(id).is_some_and(|group| group.is_pinned(at)))
    }

    /// Brings every tab into the first group, in reading order, and keeps
    /// the one showing in the focused group showing. The pinned tabs of all
    /// the groups come first, so they stay pinned.
    pub(crate) fn join_all(&mut self) {
        let showing = self.focused_group().active;
        let focused = self.focused;
        let mut leaves = Vec::new();
        self.root.leaves_mut(&mut leaves);
        let first = leaves[0].id;
        let mut front = Vec::new();
        let mut tabs = Vec::new();
        let mut tab_groups = TabGroups::default();
        // Where the tab showing goes: among the pinned tabs or after them, and its place there.
        let mut showing_at = (true, 0);
        for group in leaves {
            let pins: Vec<T> = group.tabs.drain(..group.pinned).collect();
            for _ in 0..group.pinned {
                group.tab_groups.remove_slot(0);
            }
            if group.id == focused {
                showing_at = if showing < group.pinned {
                    (true, front.len() + showing)
                } else {
                    (false, tabs.len() + showing - group.pinned)
                };
            }
            front.extend(pins);
            tabs.append(&mut group.tabs);
            tab_groups.append(std::mem::take(&mut group.tab_groups));
        }
        let active = match showing_at {
            (true, at) => at,
            (false, at) => front.len() + at,
        };
        let mut joined = Group::new(first);
        joined.pinned = front.len();
        for _ in 0..front.len() {
            tab_groups.insert_slot(0, None);
        }
        front.append(&mut tabs);
        joined.active = active.min(front.len().saturating_sub(1));
        joined.tabs = front;
        joined.tab_groups = tab_groups;
        self.root = Node::Group(joined);
        self.focused = first;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Groups with tabs `1..=n` in the first, then split on the right.
    fn two() -> (Groups<u32>, GroupId, GroupId) {
        let mut groups = Groups::default();
        let first = groups.focused();
        for tab in 1..=3 {
            groups.insert(first, usize::MAX, tab);
        }
        let second = groups.split(first, Side::Right).expect("splits");
        (groups, first, second)
    }

    fn fractions(groups: &Groups<u32>) -> Vec<f32> {
        match groups.root() {
            Node::Split(split) => split.fractions(),
            Node::Group(_) => vec![1.0],
        }
    }

    fn assert_close(actual: &[f32], expected: &[f32]) {
        assert_eq!(actual.len(), expected.len());
        for (actual, expected) in actual.iter().zip(expected) {
            assert!(
                (actual - expected).abs() < 1e-5,
                "{actual} is not {expected}"
            );
        }
    }

    #[test]
    fn bulk_commands_leave_the_tabs_of_locked_tab_groups() {
        let (mut groups, first, _) = two();
        let tab_group = {
            let group = groups.get_mut(first).expect("a group");
            group.group_tabs(&[0, 1], None).expect("grouped")
        };
        let tabs = |groups: &Groups<u32>| -> Vec<u32> {
            (1..=3).filter(|tab| !groups.is_locked(tab)).collect()
        };
        assert_eq!(tabs(&groups), [1, 2, 3]);
        let group = groups.get_mut(first).expect("a group");
        group
            .tab_groups
            .get_mut(tab_group)
            .expect("tab group")
            .locked = true;
        assert_eq!(tabs(&groups), [3]);
        // A tab that is not open anywhere is not locked.
        assert!(!groups.is_locked(&9));
    }

    /// The first group of `two`, with its first two tabs pinned.
    fn with_pins() -> (Groups<u32>, GroupId, GroupId) {
        let (mut groups, first, second) = two();
        let group = groups.get_mut(first).expect("a group");
        group.pin(0);
        group.pin(1);
        (groups, first, second)
    }

    #[test]
    fn bulk_closing_leaves_pinned_tabs_when_asked() {
        let (groups, _, _) = with_pins();
        let closing =
            |pins| -> Vec<u32> { (1..=3).filter(|tab| !groups.is_spared(tab, pins)).collect() };
        assert_eq!(closing(true), [3]);
        // Closing the folder takes the pinned tabs with it.
        assert_eq!(closing(false), [1, 2, 3]);
        assert!(!groups.is_spared(&9, true));
    }

    #[test]
    fn a_locked_tab_group_is_kept_with_or_without_the_pins() {
        let (mut groups, first, _) = two();
        let tab_group = groups
            .get_mut(first)
            .expect("a group")
            .group_tabs(&[2], None)
            .expect("grouped");
        groups
            .get_mut(first)
            .expect("a group")
            .tab_groups
            .get_mut(tab_group)
            .expect("tab group")
            .locked = true;
        assert!(groups.is_spared(&3, false));
        assert!(groups.is_spared(&3, true));
        assert!(!groups.is_spared(&1, true));
    }

    #[test]
    fn pinned_tabs_of_every_group_come_first_when_joined() {
        let (mut groups, first, second) = with_pins();
        groups.insert(second, 0, 4);
        groups.insert(second, 1, 5);
        groups.get_mut(second).expect("a group").pin(1);
        groups.focus(second);
        groups.get_mut(second).expect("a group").active = 0;
        groups.join_all();
        let group = groups.get(first).expect("a group");
        assert_eq!(group.tabs, [1, 2, 5, 3, 4]);
        assert_eq!(group.pinned_len(), 3);
        assert_eq!(group.active_tab(), Some(&5));
        assert!(groups.is_pinned(&5));
        assert!(!groups.is_pinned(&3));
    }

    #[test]
    fn joining_keeps_a_pinned_tab_showing() {
        let (mut groups, first, _) = with_pins();
        groups.get_mut(first).expect("a group").active = 1;
        groups.join_all();
        assert_eq!(groups.focused_group().active_tab(), Some(&2));
    }

    #[test]
    fn joining_keeps_tab_groups_after_the_pinned_tabs() {
        let (mut groups, first, second) = with_pins();
        groups.insert(second, usize::MAX, 4);
        groups.insert(second, usize::MAX, 5);
        groups
            .get_mut(second)
            .expect("a group")
            .group_tabs(&[0, 1], None)
            .expect("grouped");
        groups.join_all();
        let group = groups.get(first).expect("a group");
        assert_eq!(group.tabs, [1, 2, 3, 4, 5]);
        let spans: Vec<_> = group
            .tab_groups
            .spans()
            .into_iter()
            .map(|(_, span)| (span.start, span.end))
            .collect();
        assert_eq!(spans, [(3, 5)]);
    }

    #[test]
    fn a_pinned_tab_moved_to_another_group_stays_pinned_among_its_pins_only() {
        let (mut groups, first, second) = with_pins();
        groups.insert(second, 0, 7);
        groups.get_mut(second).expect("a group").pin(0);
        groups.take(&1);
        groups.insert_keeping_pin(second, 0, 1, (None, true));
        assert_eq!(groups.get(second).expect("a group").tabs, [1, 7]);
        assert!(groups.is_pinned(&1));
        // Dropped past the pinned tabs it is an ordinary tab.
        groups.take(&2);
        groups.insert_keeping_pin(second, 5, 2, (None, true));
        assert_eq!(groups.get(second).expect("a group").tabs, [1, 7, 2]);
        assert!(!groups.is_pinned(&2));
        assert_eq!(groups.get(first).expect("a group").pinned_len(), 0);
    }

    #[test]
    fn an_unpinned_tab_moved_among_the_pinned_ones_lands_after_them() {
        let (mut groups, first, second) = with_pins();
        groups.insert(second, 0, 7);
        groups.take(&7);
        groups.insert_keeping_pin(first, 0, 7, (None, false));
        assert_eq!(groups.get(first).expect("a group").tabs, [1, 2, 7, 3]);
        assert!(!groups.is_pinned(&7));
    }

    #[test]
    fn pins_are_written_with_the_groups_and_read_back() {
        let (groups, first, _) = with_pins();
        let shape = groups.shape();
        assert_eq!(shape.pins(), [2, 0]);
        let back = Groups::from_shape(shape);
        assert_eq!(back.get(back.ids()[0]).expect("a group").pinned_len(), 2);
        assert_eq!(first, groups.ids()[0]);
    }

    #[test]
    fn a_new_window_has_one_empty_focused_group() {
        let groups = Groups::<u32>::default();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups.focused(), groups.ids()[0]);
        assert!(groups.focused_group().active_tab().is_none());
    }

    #[test]
    fn splitting_right_puts_the_new_group_after_and_halves_the_room() {
        let (groups, first, second) = two();
        assert_eq!(groups.ids(), [first, second]);
        assert_eq!(fractions(&groups), [0.5, 0.5]);
        // The new group is empty and the focus stays.
        assert_eq!(groups.get(second).expect("exists").tabs, Vec::<u32>::new());
        assert_eq!(groups.focused(), first);
    }

    #[test]
    fn splitting_left_puts_the_new_group_first() {
        let (mut groups, first, _) = two();
        let before = groups.split(first, Side::Left).expect("splits");
        assert_eq!(groups.ids()[0], before);
        assert_eq!(fractions(&groups), [0.25, 0.25, 0.5]);
    }

    #[test]
    fn splitting_down_nests_a_branch_of_the_other_axis() {
        let (mut groups, first, second) = two();
        let below = groups.split(second, Side::Bottom).expect("splits");
        assert_eq!(groups.ids(), [first, second, below]);
        let Node::Split(root) = groups.root() else {
            panic!("a branch");
        };
        assert_eq!(root.axis, Axis::Horizontal);
        let Node::Split(inner) = &root.children[1].node else {
            panic!("a nested branch");
        };
        assert_eq!(inner.axis, Axis::Vertical);
        assert_eq!(inner.fractions(), [0.5, 0.5]);
        // Splitting the nested group along the branch adds a sibling.
        let above = groups.split(below, Side::Top).expect("splits");
        assert_eq!(groups.ids(), [first, second, above, below]);
    }

    #[test]
    fn splitting_an_unknown_group_does_nothing() {
        let (mut groups, first, second) = two();
        groups.remove(second);
        assert!(groups.split(second, Side::Right).is_none());
        assert_eq!(groups.ids(), [first]);
    }

    #[test]
    fn removing_a_group_gives_its_room_to_the_one_before_and_collapses() {
        let (mut groups, first, second) = two();
        let third = groups.split(second, Side::Right).expect("splits");
        assert_eq!(fractions(&groups), [0.5, 0.25, 0.25]);
        groups.remove(second).expect("removed");
        assert_eq!(groups.ids(), [first, third]);
        assert_eq!(fractions(&groups), [0.75, 0.25]);
        groups.remove(third).expect("removed");
        assert!(matches!(groups.root(), Node::Group(_)));
        assert_eq!(groups.ids(), [first]);
    }

    #[test]
    fn the_last_group_stays() {
        let mut groups = Groups::<u32>::default();
        let only = groups.focused();
        assert!(groups.remove(only).is_none());
        assert_eq!(groups.len(), 1);
    }

    #[test]
    fn removing_the_focused_group_moves_the_focus_to_a_neighbor() {
        let (mut groups, first, second) = two();
        groups.focus(second);
        groups.remove(second);
        assert_eq!(groups.focused(), first);
        let second = groups.split(first, Side::Right).expect("splits");
        groups.focus(first);
        groups.remove(first);
        assert_eq!(groups.focused(), second);
    }

    #[test]
    fn emptying_a_nested_branch_merges_what_is_left_upward() {
        let (mut groups, first, second) = two();
        let below = groups.split(second, Side::Bottom).expect("splits");
        groups.remove(below);
        let Node::Split(root) = groups.root() else {
            panic!("a branch");
        };
        assert!(
            root.children
                .iter()
                .all(|child| matches!(child.node, Node::Group(_)))
        );
        assert_eq!(groups.ids(), [first, second]);
    }

    #[test]
    fn groups_are_reached_in_reading_order_and_wrap() {
        let (mut groups, first, second) = two();
        let third = groups.split(second, Side::Bottom).expect("splits");
        assert_eq!(groups.nth(2), Some(third));
        assert_eq!(groups.nth(3), None);
        assert_eq!(groups.step(first, true), second);
        assert_eq!(groups.step(third, true), first);
        assert_eq!(groups.step(first, false), third);
    }

    #[test]
    fn focusing_an_unknown_group_changes_nothing() {
        let (mut groups, first, second) = two();
        groups.remove(second);
        assert!(!groups.focus(second));
        assert_eq!(groups.focused(), first);
    }

    #[test]
    fn inserted_tabs_become_active() {
        let (mut groups, first, second) = two();
        assert_eq!(groups.get(first).expect("exists").active, 2);
        groups.insert(first, 1, 9);
        let group = groups.get(first).expect("exists");
        assert_eq!(group.tabs, [1, 9, 2, 3]);
        assert_eq!(group.active_tab(), Some(&9));
        groups.insert(second, 5, 4);
        assert_eq!(groups.get(second).expect("exists").tabs, [4]);
    }

    #[test]
    fn taking_a_tab_keeps_an_active_tab() {
        let (mut groups, first, _) = two();
        // Active is the last tab: closing it selects the one before.
        assert_eq!(groups.take(&3), Some((first, 2)));
        assert_eq!(groups.get(first).expect("exists").active_tab(), Some(&2));
        groups.insert(first, 0, 7);
        assert_eq!(groups.get(first).expect("exists").tabs, [7, 1, 2]);
        // Closing a tab before the active one keeps the same tab showing.
        groups.get_mut(first).expect("exists").active = 2;
        groups.take(&1);
        assert_eq!(groups.get(first).expect("exists").active_tab(), Some(&2));
        // Closing the active tab in the middle selects the next.
        groups.insert(first, 0, 5);
        groups.get_mut(first).expect("exists").active = 1;
        groups.take(&7);
        assert_eq!(groups.get(first).expect("exists").active_tab(), Some(&2));
        assert_eq!(groups.take(&42), None);
    }

    #[test]
    fn tabs_are_found_in_any_group() {
        let (mut groups, first, second) = two();
        groups.take(&2);
        groups.insert(second, 0, 2);
        assert_eq!(groups.locate(&2), Some((second, 0)));
        assert_eq!(groups.locate(&1), Some((first, 0)));
        assert_eq!(groups.locate(&8), None);
    }

    #[test]
    fn dragging_a_divider_moves_it_within_the_minimums() {
        let (mut groups, _, _) = two();
        groups.resize(&[], 0, 300.0, 1000.0);
        assert_close(&fractions(&groups), &[0.3, 0.7]);
        groups.resize(&[], 0, 10.0, 1000.0);
        assert_close(
            &fractions(&groups),
            &[MIN_SIZE / 1000.0, 1.0 - MIN_SIZE / 1000.0],
        );
        groups.resize(&[], 0, 990.0, 1000.0);
        assert_close(
            &fractions(&groups),
            &[1.0 - MIN_SIZE / 1000.0, MIN_SIZE / 1000.0],
        );
    }

    #[test]
    fn a_divider_only_moves_its_two_neighbors() {
        let (mut groups, _, second) = two();
        groups.split(second, Side::Right);
        groups.resize(&[], 1, 700.0, 1000.0);
        assert_close(&fractions(&groups), &[0.5, 0.2, 0.3]);
    }

    #[test]
    fn no_room_for_the_minimums_leaves_the_sizes_alone() {
        let (mut groups, _, _) = two();
        groups.resize(&[], 0, 100.0, 300.0);
        assert_eq!(fractions(&groups), [0.5, 0.5]);
        groups.resize(&[], 3, 100.0, 1000.0);
        groups.resize(&[4], 0, 100.0, 1000.0);
        groups.resize(&[], 0, 100.0, 0.0);
        assert_eq!(fractions(&groups), [0.5, 0.5]);
    }

    #[test]
    fn equalizing_resets_a_branch() {
        let (mut groups, _, _) = two();
        groups.resize(&[], 0, 300.0, 1000.0);
        groups.equalize(&[]);
        assert_eq!(fractions(&groups), [0.5, 0.5]);
    }

    #[test]
    fn nested_branches_resize_by_their_path() {
        let (mut groups, _, second) = two();
        groups.split(second, Side::Bottom);
        groups.resize(&[1], 0, 200.0, 600.0);
        let Node::Split(root) = groups.root() else {
            panic!("a branch");
        };
        let Node::Split(inner) = &root.children[1].node else {
            panic!("a nested branch");
        };
        assert_close(&inner.fractions(), &[1.0 / 3.0, 2.0 / 3.0]);
        assert_eq!(fractions(&groups), [0.5, 0.5]);
    }

    #[test]
    fn joining_gathers_every_tab_into_the_first_group() {
        let (mut groups, first, second) = two();
        groups.insert(second, 0, 4);
        groups.insert(second, 1, 5);
        groups.focus(second);
        groups.get_mut(second).expect("exists").active = 1;
        groups.join_all();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups.focused(), first);
        let group = groups.focused_group();
        assert_eq!(group.tabs, [1, 2, 3, 4, 5]);
        assert_eq!(group.active_tab(), Some(&5));
    }

    #[test]
    fn joining_one_group_changes_nothing() {
        let mut groups = Groups::default();
        let only = groups.focused();
        groups.insert(only, 0, 1);
        groups.join_all();
        assert_eq!(groups.focused_group().tabs, [1]);
    }

    /// The first group of `two`, with its first two tabs in a tab group.
    fn with_tab_group() -> (Groups<u32>, GroupId, GroupId, TabGroupId) {
        let (mut groups, first, second) = two();
        let id = groups
            .get_mut(first)
            .expect("a group")
            .group_tabs(&[0, 1], None)
            .expect("grouped");
        (groups, first, second, id)
    }

    #[test]
    fn an_opened_tab_lands_outside_the_tab_group_of_the_active_tab() {
        let (mut groups, first, _, id) = with_tab_group();
        for active in 0..2 {
            groups.get_mut(first).expect("a group").active = active;
            groups.open(first, 9);
            let group = groups.get(first).expect("a group");
            assert_eq!(group.tabs[2], 9, "active was {active}");
            assert_eq!(group.tab_group_tabs(id), [1, 2]);
            assert!(group.tab_groups.of(2).is_none());
            assert_eq!(group.active_tab(), Some(&9));
            groups.take(&9);
        }
    }

    #[test]
    fn an_opened_tab_lands_after_a_tab_outside_every_tab_group() {
        let (mut groups, first, _, id) = with_tab_group();
        groups.get_mut(first).expect("a group").active = 2;
        groups.open(first, 9);
        let group = groups.get(first).expect("a group");
        assert_eq!(group.tabs, [1, 2, 3, 9]);
        assert_eq!(group.tab_group_tabs(id), [1, 2]);
        // Before the tab group: the one it is next to is not joined either.
        groups.take(&9);
        groups
            .get_mut(first)
            .expect("a group")
            .ungroup_tabs(&[0, 1]);
        groups
            .get_mut(first)
            .expect("a group")
            .group_tabs(&[1, 2], None);
        groups.get_mut(first).expect("a group").active = 0;
        groups.open(first, 8);
        let group = groups.get(first).expect("a group");
        assert_eq!(group.tabs, [1, 8, 2, 3]);
        assert!(group.tab_groups.of(1).is_none());
    }

    #[test]
    fn an_opened_tab_fills_an_empty_group() {
        let mut groups = Groups::<u32>::default();
        let only = groups.focused();
        groups.open(only, 5);
        groups.open(only, 6);
        let group = groups.focused_group();
        assert_eq!(group.tabs, [5, 6]);
        assert_eq!(group.active_tab(), Some(&6));
        // An unknown group takes nothing.
        let other = {
            let (mut groups, _, second) = two();
            groups.remove(second);
            second
        };
        groups.open(other, 1);
        assert_eq!(groups.focused_group().tabs, [5, 6]);
    }

    #[test]
    fn an_opened_tab_shows_even_when_a_collapsed_tab_group_follows() {
        let (mut groups, first, _, id) = with_tab_group();
        let group = groups.get_mut(first).expect("a group");
        group.active = 2;
        group.set_collapsed(id, true);
        groups.open(first, 9);
        let group = groups.get(first).expect("a group");
        assert_eq!(group.tabs, [1, 2, 3, 9]);
        assert!(group.tab_groups.get(id).expect("exists").collapsed);
        assert!(!group.tab_groups.hidden(group.active));
    }

    #[test]
    fn a_tab_leaves_its_tab_group_alone() {
        let (mut groups, first, _, id) = with_tab_group();
        groups.ungroup(&1);
        let group = groups.get(first).expect("a group");
        assert_eq!(group.tab_group_tabs(id), [2]);
        assert_eq!(group.tabs, [1, 2, 3]);
        assert!(group.tab_groups.of(0).is_none());
        // Out of every group already, or not open at all, nothing changes.
        groups.ungroup(&3);
        groups.ungroup(&42);
        assert_eq!(groups.get(first).expect("a group").tabs, [1, 2, 3]);
    }

    #[test]
    fn a_tab_moved_to_another_group_leaves_its_tab_group_and_empties_it() {
        let (mut groups, first, second, id) = with_tab_group();
        groups.take(&1);
        groups.insert(second, 0, 1);
        groups.take(&2);
        groups.insert(second, 1, 2);
        let source = groups.get(first).expect("a group");
        assert!(source.tab_groups.get(id).is_none());
        assert!(source.tab_groups.is_empty());
        assert!(groups.get(second).expect("a group").tab_groups.is_empty());
    }

    #[test]
    fn a_tab_dropped_inside_a_tab_group_of_another_group_joins_it() {
        let (mut groups, first, second, id) = with_tab_group();
        groups.insert(second, 0, 7);
        groups.insert_joining(first, 1, 7, None);
        let group = groups.get(first).expect("a group");
        assert_eq!(group.tab_group_tabs(id), [1, 7, 2]);
        assert_eq!(group.active_tab(), Some(&7));
    }

    #[test]
    fn a_tab_dropped_at_the_end_of_a_tab_group_joins_only_when_asked() {
        let (mut groups, first, second, id) = with_tab_group();
        groups.insert(second, 0, 7);
        groups.insert(second, 0, 8);
        groups.insert(first, 2, 7);
        assert_eq!(
            groups.get(first).expect("a group").tab_group_tabs(id),
            [1, 2]
        );
        groups.insert_joining(first, 2, 8, Some(id));
        assert_eq!(
            groups.get(first).expect("a group").tab_group_tabs(id),
            [1, 2, 8]
        );
    }

    #[test]
    fn joining_every_group_keeps_each_tab_group_apart_and_whole() {
        let (mut groups, first, second, id) = with_tab_group();
        groups.insert(second, usize::MAX, 4);
        groups.insert(second, usize::MAX, 5);
        groups
            .get_mut(second)
            .expect("a group")
            .group_tabs(&[0, 1], None)
            .expect("grouped");
        groups.join_all();
        let group = groups.get(first).expect("a group");
        assert_eq!(group.tabs, [1, 2, 3, 4, 5]);
        assert_eq!(group.tab_groups.spans().len(), 2);
        assert_eq!(group.tab_group_tabs(id), [1, 2]);
        let others: Vec<_> = group
            .tab_groups
            .spans()
            .into_iter()
            .filter(|(group_id, _)| *group_id != id)
            .map(|(_, span)| (span.start, span.end))
            .collect();
        assert_eq!(others, [(3, 5)]);
    }

    #[test]
    fn closing_the_only_tabs_of_the_first_group_leaves_the_others_alone() {
        let (mut groups, first, second, _) = with_tab_group();
        groups.insert(second, 0, 7);
        for tab in [1, 2, 3] {
            groups.take(&tab);
        }
        assert!(groups.get(first).expect("a group").tab_groups.is_empty());
        assert_eq!(groups.get(second).expect("a group").tabs, [7]);
    }
}
