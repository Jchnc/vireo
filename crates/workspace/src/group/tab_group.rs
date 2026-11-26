//! Named, colored runs of neighboring tabs inside one editor group.
//!
//! [`TabGroups`] records, for each tab of a group by position, the tab
//! group it belongs to. The members of a tab group are always neighbors:
//! the operations that could break that move tabs to keep it, and report the
//! new order as a list of old positions for the owner of the tabs to apply.

use std::ops::Range;

use serde::{Deserialize, Serialize};

/// The new order of a group's tabs, as the old position of each.
pub(crate) type Order = Vec<usize>;

/// Names a tab group for as long as its editor group lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TabGroupId(u32);

impl TabGroupId {
    pub(crate) fn get(self) -> u32 {
        self.0
    }
}

/// The colors a tab group can have; how each looks is up to the theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TabGroupColor {
    #[default]
    Blue,
    Cyan,
    Green,
    Yellow,
    Orange,
    Red,
    Pink,
    Purple,
}

impl TabGroupColor {
    /// Every color, in the order they are offered.
    pub(crate) const ALL: [Self; 8] = [
        Self::Blue,
        Self::Cyan,
        Self::Green,
        Self::Yellow,
        Self::Orange,
        Self::Red,
        Self::Pink,
        Self::Purple,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Blue => "Blue",
            Self::Cyan => "Cyan",
            Self::Green => "Green",
            Self::Yellow => "Yellow",
            Self::Orange => "Orange",
            Self::Red => "Red",
            Self::Pink => "Pink",
            Self::Purple => "Purple",
        }
    }
}

/// The icons a tab group can wear before its name; how each is drawn is up
/// to the tab bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GroupIcon {
    Code,
    Folder,
    File,
    Terminal,
    Test,
    Bug,
    Wrench,
    Database,
    Globe,
    Server,
    Cloud,
    Package,
    Lock,
    Star,
    Bookmark,
    Rocket,
    Lightbulb,
    Settings,
    Branch,
    Book,
}

impl GroupIcon {
    /// Every icon, in the order they are offered.
    pub(crate) const ALL: [Self; 20] = [
        Self::Code,
        Self::Folder,
        Self::File,
        Self::Terminal,
        Self::Test,
        Self::Bug,
        Self::Wrench,
        Self::Database,
        Self::Globe,
        Self::Server,
        Self::Cloud,
        Self::Package,
        Self::Lock,
        Self::Star,
        Self::Bookmark,
        Self::Rocket,
        Self::Lightbulb,
        Self::Settings,
        Self::Branch,
        Self::Book,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Code => "Code",
            Self::Folder => "Folder",
            Self::File => "File",
            Self::Terminal => "Terminal",
            Self::Test => "Tests",
            Self::Bug => "Bug",
            Self::Wrench => "Tools",
            Self::Database => "Database",
            Self::Globe => "Web",
            Self::Server => "Server",
            Self::Cloud => "Cloud",
            Self::Package => "Package",
            Self::Lock => "Lock",
            Self::Star => "Star",
            Self::Bookmark => "Bookmark",
            Self::Rocket => "Rocket",
            Self::Lightbulb => "Idea",
            Self::Settings => "Settings",
            Self::Branch => "Branch",
            Self::Book => "Docs",
        }
    }
}

/// What a tab group is, apart from which tabs are in it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TabGroup {
    pub id: TabGroupId,
    /// May be empty: the group is then drawn as a color dot, or as its icon.
    pub name: String,
    pub color: TabGroupColor,
    pub icon: Option<GroupIcon>,
    /// Whether its tabs are hidden, leaving only its label.
    pub collapsed: bool,
    /// Whether the commands that close tabs in bulk leave its tabs open.
    pub locked: bool,
}

/// How a tab group is named and dressed, which a change to it can bring
/// back.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Look {
    pub name: String,
    pub color: TabGroupColor,
    pub icon: Option<GroupIcon>,
}

/// Everything about a tab group but its tabs, for one that is made again.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Kept {
    pub look: Look,
    pub collapsed: bool,
    pub locked: bool,
}

impl TabGroup {
    pub(crate) fn look(&self) -> Look {
        Look {
            name: self.name.clone(),
            color: self.color,
            icon: self.icon,
        }
    }

    pub(crate) fn kept(&self) -> Kept {
        Kept {
            look: self.look(),
            collapsed: self.collapsed,
            locked: self.locked,
        }
    }

    /// The name a menu or list calls the group by: its own, or its color.
    pub(crate) fn title(&self) -> String {
        if self.name.is_empty() {
            format!("{} group", self.color.label())
        } else {
            self.name.clone()
        }
    }

    /// Gives the group the name, color and icon of `look`.
    pub(crate) fn dress(&mut self, look: Look) {
        self.name = look.name;
        self.color = look.color;
        self.icon = look.icon;
    }

    /// Gives the group everything of `kept`.
    pub(crate) fn restore(&mut self, kept: Kept) {
        self.collapsed = kept.collapsed;
        self.locked = kept.locked;
        self.dress(kept.look);
    }
}

/// For `skip_serializing_if`, which hands over a reference.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "the signature serde asks for"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

/// A tab group as it is written to disk: its looks and the tabs it spans,
/// as the position of the first and how many follow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct TabGroupShape {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub color: TabGroupColor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<GroupIcon>,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    pub start: usize,
    pub len: usize,
}

/// What a tab strip draws, left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entry {
    /// The label that heads a tab group.
    Label(TabGroupId),
    /// The tab at this position.
    Tab(usize),
}

/// The tab groups of one editor group.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct TabGroups {
    groups: Vec<TabGroup>,
    /// The group of each tab, by position.
    slots: Vec<Option<TabGroupId>>,
    next: u32,
}

impl TabGroups {
    /// Tab groups over `count` tabs as `shapes` describe them. A shape that
    /// reaches past the last tab is cut short, and one that overlaps an
    /// earlier shape keeps only the tabs after it; one left with no tab is
    /// left out.
    pub(crate) fn from_shapes(count: usize, shapes: &[TabGroupShape]) -> Self {
        let defs = shapes.iter().map(|shape| {
            let end = shape.start.saturating_add(shape.len).min(count);
            (shape, (shape.start.min(end)..end).collect())
        });
        Self::build(count, defs)
    }

    /// As [`Self::from_shapes`], for tabs that are not where the shapes
    /// were written: `positions` gives the place of each tab they number,
    /// or none for one that is gone. A group that is no longer made of
    /// neighbors is left out, and one that overlaps an earlier group keeps
    /// only the tabs after it.
    pub(crate) fn from_positions(
        count: usize,
        shapes: &[TabGroupShape],
        positions: &[Option<usize>],
    ) -> Self {
        let defs = shapes.iter().map(|shape| {
            let end = shape.start.saturating_add(shape.len).min(positions.len());
            let members = positions
                .get(shape.start..end)
                .unwrap_or_default()
                .iter()
                .flatten()
                .copied()
                .collect();
            (shape, members)
        });
        Self::build(count, defs)
    }

    /// The group that the tab written at `written` was in, when some other tab of the group it
    /// was written in is where `positions` says: for a tab that opens later, which is to join
    /// the group. `shapes` and `positions` are as for [`Self::from_positions`].
    pub(crate) fn of_written(
        &self,
        shapes: &[TabGroupShape],
        positions: &[Option<usize>],
        written: usize,
    ) -> Option<TabGroupId> {
        let shape = shapes.iter().find(|shape| {
            (shape.start..shape.start.saturating_add(shape.len)).contains(&written)
        })?;
        let end = shape.start.saturating_add(shape.len).min(positions.len());
        positions
            .get(shape.start..end)?
            .iter()
            .flatten()
            .find_map(|&at| self.of(at))
    }

    fn build<'a>(
        count: usize,
        defs: impl Iterator<Item = (&'a TabGroupShape, Vec<usize>)>,
    ) -> Self {
        let mut built = Self {
            slots: vec![None; count],
            ..Self::default()
        };
        for (shape, mut members) in defs {
            members.sort_unstable();
            members.dedup();
            let neighbors = members.windows(2).all(|pair| pair[1] == pair[0] + 1);
            if !neighbors {
                continue;
            }
            // Tabs an earlier group has are not this one's: the first run of
            // free tabs is.
            let free = |at: &usize| built.slots.get(*at).is_some_and(Option::is_none);
            let members: Vec<usize> = members
                .into_iter()
                .skip_while(|at| !free(at))
                .take_while(free)
                .collect();
            if members.is_empty() {
                continue;
            }
            let id = built.create();
            if let Some(group) = built.get_mut(id) {
                group.name.clone_from(&shape.name);
                group.color = shape.color;
                group.icon = shape.icon;
                group.collapsed = shape.collapsed;
                group.locked = shape.locked;
            }
            for at in members {
                built.slots[at] = Some(id);
            }
        }
        built
    }

    /// The groups as they are written to disk, in strip order.
    pub(crate) fn shapes(&self) -> Vec<TabGroupShape> {
        self.spans()
            .into_iter()
            .filter_map(|(id, span)| {
                let group = self.get(id)?;
                Some(TabGroupShape {
                    name: group.name.clone(),
                    color: group.color,
                    icon: group.icon,
                    collapsed: group.collapsed,
                    locked: group.locked,
                    start: span.start,
                    len: span.len(),
                })
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub(crate) fn get(&self, id: TabGroupId) -> Option<&TabGroup> {
        self.groups.iter().find(|group| group.id == id)
    }

    pub(crate) fn get_mut(&mut self, id: TabGroupId) -> Option<&mut TabGroup> {
        self.groups.iter_mut().find(|group| group.id == id)
    }

    /// The group the tab at `index` is in.
    pub(crate) fn of(&self, index: usize) -> Option<TabGroupId> {
        self.slots.get(index).copied().flatten()
    }

    /// Whether the tab at `index` is hidden by a collapsed group.
    pub(crate) fn hidden(&self, index: usize) -> bool {
        self.of(index)
            .and_then(|id| self.get(id))
            .is_some_and(|group| group.collapsed)
    }

    /// Whether the tab at `index` is in a locked group.
    pub(crate) fn is_locked(&self, index: usize) -> bool {
        self.of(index)
            .and_then(|id| self.get(id))
            .is_some_and(|group| group.locked)
    }

    /// The positions of the tabs of group `id`.
    pub(crate) fn span(&self, id: TabGroupId) -> Option<Range<usize>> {
        let start = self.slots.iter().position(|slot| *slot == Some(id))?;
        let len = self.slots[start..]
            .iter()
            .take_while(|slot| **slot == Some(id))
            .count();
        Some(start..start + len)
    }

    /// Every group with the positions of its tabs, in strip order.
    pub(crate) fn spans(&self) -> Vec<(TabGroupId, Range<usize>)> {
        let mut spans: Vec<(TabGroupId, Range<usize>)> = Vec::new();
        for (at, slot) in self.slots.iter().enumerate() {
            match (slot, spans.last_mut()) {
                (Some(id), Some((last, span))) if last == id => span.end = at + 1,
                (Some(id), _) => spans.push((*id, at..at + 1)),
                (None, _) => {}
            }
        }
        spans
    }

    /// What a strip draws: each tab not hidden, and a label before the
    /// first tab of each group.
    pub(crate) fn entries(&self) -> Vec<Entry> {
        let mut entries = Vec::with_capacity(self.slots.len() + self.groups.len());
        let mut previous = None;
        for (at, slot) in self.slots.iter().enumerate() {
            if *slot != previous {
                entries.extend(slot.map(Entry::Label));
                previous = *slot;
            }
            if !self.hidden(at) {
                entries.push(Entry::Tab(at));
            }
        }
        entries
    }

    /// The position a tab opened from the one at `index` goes to, so that it
    /// is in no tab group: right after that tab, or after the last tab of the
    /// tab group it is in.
    pub(crate) fn past(&self, index: usize) -> usize {
        let end = self
            .of(index)
            .and_then(|id| self.span(id))
            .map_or(index + 1, |span| span.end);
        end.min(self.slots.len())
    }

    /// The gap nearest to the one before the tab at `gap` that is not inside
    /// a tab group: `gap`, or the nearer end of the group it is inside of.
    pub(crate) fn outside(&self, gap: usize) -> usize {
        let rest = self.identity();
        self.settle(&rest, gap.min(rest.len()))
    }

    /// Opens the group of the tab at `index` if it is collapsed.
    pub(crate) fn reveal(&mut self, index: usize) {
        if let Some(group) = self.of(index).and_then(|id| self.get_mut(id)) {
            group.collapsed = false;
        }
    }

    /// Makes room for a tab at `index`. It joins `join` when that group is
    /// next to it, and always the group it lands inside of.
    pub(crate) fn insert_slot(&mut self, index: usize, join: Option<TabGroupId>) {
        let index = index.min(self.slots.len());
        let slot = slot_in(&self.slots, index, join);
        self.slots.insert(index, slot);
    }

    /// Takes the room of the tab at `index`; a group left without tabs goes.
    pub(crate) fn remove_slot(&mut self, index: usize) {
        if index < self.slots.len() {
            self.slots.remove(index);
            self.prune();
        }
    }

    /// Puts the tabs at `selected` in group `target`, or in a new one, next
    /// to each other: after the tabs `target` has, or where the first of them
    /// was. Returns the group and the new order of the tabs.
    pub(crate) fn group_tabs(
        &mut self,
        selected: &[usize],
        target: Option<TabGroupId>,
    ) -> Option<(TabGroupId, Order)> {
        if target.is_some_and(|id| self.get(id).is_none()) {
            return None;
        }
        let mut moving: Vec<usize> = selected
            .iter()
            .copied()
            .filter(|&at| {
                at < self.slots.len() && target.is_none_or(|id| self.slots[at] != Some(id))
            })
            .collect();
        moving.sort_unstable();
        moving.dedup();
        let Some(&first) = moving.first() else {
            return target.map(|id| (id, self.identity()));
        };
        let rest = self.others(&moving);
        let end_of_target = target.and_then(|id| {
            let last = rest.iter().rposition(|&at| self.slots[at] == Some(id))?;
            Some(last + 1)
        });
        let dest = end_of_target.unwrap_or_else(|| {
            let wanted = rest.partition_point(|&at| at < first);
            self.settle(&rest, wanted)
        });
        let order = splice(&rest, dest, &moving);
        let id = target.unwrap_or_else(|| self.create());
        self.slots = order
            .iter()
            .map(|at| {
                if moving.binary_search(at).is_ok() {
                    Some(id)
                } else {
                    self.slots[*at]
                }
            })
            .collect();
        self.prune();
        Some((id, order))
    }

    /// Takes the tabs at `selected` out of their groups. One from the middle
    /// of a group goes after the group's last tab, so the group stays whole.
    /// Returns the new order of the tabs.
    pub(crate) fn ungroup_tabs(&mut self, selected: &[usize]) -> Order {
        let mut leaving: Vec<usize> = selected
            .iter()
            .copied()
            .filter(|&at| self.of(at).is_some())
            .collect();
        leaving.sort_unstable();
        leaving.dedup();
        let stays = |id: TabGroupId, at: usize| {
            self.slots[at] == Some(id) && leaving.binary_search(&at).is_err()
        };
        // Tabs with members of their group on both sides, with the last of
        // those members, which they go after.
        let mut displaced: Vec<(usize, usize)> = Vec::new();
        for &at in &leaving {
            let Some(id) = self.of(at) else { continue };
            let last = (at + 1..self.slots.len()).rfind(|&other| stays(id, other));
            let any_before = (0..at).any(|other| stays(id, other));
            if let (true, Some(last)) = (any_before, last) {
                displaced.push((at, last));
            }
        }
        let mut order = Order::with_capacity(self.slots.len());
        for at in 0..self.slots.len() {
            if displaced.iter().any(|&(tab, _)| tab == at) {
                continue;
            }
            order.push(at);
            order.extend(
                displaced
                    .iter()
                    .filter(|&&(_, last)| last == at)
                    .map(|&(tab, _)| tab),
            );
        }
        self.slots = order
            .iter()
            .map(|at| {
                if leaving.binary_search(at).is_ok() {
                    None
                } else {
                    self.slots[*at]
                }
            })
            .collect();
        self.prune();
        order
    }

    /// Makes `id` an ordinary run of tabs again.
    pub(crate) fn dissolve(&mut self, id: TabGroupId) {
        for slot in &mut self.slots {
            if *slot == Some(id) {
                *slot = None;
            }
        }
        self.prune();
    }

    /// Moves the tabs at `selected`, keeping their order, to just before the
    /// tab at `gap`, or to the end when `gap` is the number of tabs. They
    /// all land in the group they land inside of, or in `join` when that is
    /// next to the place, and leave their own otherwise. Returns the new
    /// order of the tabs.
    pub(crate) fn move_tabs(
        &mut self,
        selected: &[usize],
        gap: usize,
        join: Option<TabGroupId>,
    ) -> Order {
        let mut moving: Vec<usize> = selected
            .iter()
            .copied()
            .filter(|&at| at < self.slots.len())
            .collect();
        moving.sort_unstable();
        moving.dedup();
        if moving.is_empty() {
            return self.identity();
        }
        let rest = self.others(&moving);
        let dest = rest.partition_point(|&at| at < gap);
        let mut slots: Vec<_> = rest.iter().map(|&at| self.slots[at]).collect();
        let slot = slot_in(&slots, dest, join);
        slots.splice(dest..dest, moving.iter().map(|_| slot));
        self.slots = slots;
        self.prune();
        splice(&rest, dest, &moving)
    }

    /// Moves the whole group `id` to just before the tab at `gap`, or to the
    /// end when `gap` is the number of tabs. It never lands inside another
    /// group: it goes to that group's nearer end. Returns the new order of
    /// the tabs.
    pub(crate) fn move_group(&mut self, id: TabGroupId, gap: usize) -> Order {
        let Some(span) = self.span(id) else {
            return self.identity();
        };
        let members: Vec<usize> = span.clone().collect();
        let rest = self.others(&members);
        let wanted = rest.partition_point(|&at| at < gap);
        let dest = self.settle(&rest, wanted);
        let order = splice(&rest, dest, &members);
        self.slots = order.iter().map(|&at| self.slots[at]).collect();
        order
    }

    /// Adds the groups of `other`, whose tabs now follow this one's.
    pub(crate) fn append(&mut self, other: Self) {
        let shift = self.next;
        let moved = |id: TabGroupId| TabGroupId(id.0 + shift);
        self.groups
            .extend(other.groups.into_iter().map(|group| TabGroup {
                id: moved(group.id),
                ..group
            }));
        self.slots
            .extend(other.slots.into_iter().map(|slot| slot.map(moved)));
        self.next += other.next;
    }

    /// A new group with no tabs yet, in the first color not yet taken.
    fn create(&mut self) -> TabGroupId {
        let id = TabGroupId(self.next);
        self.next += 1;
        let color = TabGroupColor::ALL
            .into_iter()
            .find(|color| self.groups.iter().all(|group| group.color != *color))
            .unwrap_or(TabGroupColor::ALL[id.0 as usize % TabGroupColor::ALL.len()]);
        self.groups.push(TabGroup {
            id,
            name: String::new(),
            color,
            icon: None,
            collapsed: false,
            locked: false,
        });
        id
    }

    /// Forgets groups that have no tabs.
    fn prune(&mut self) {
        let slots = &self.slots;
        self.groups.retain(|group| slots.contains(&Some(group.id)));
    }

    fn identity(&self) -> Order {
        (0..self.slots.len()).collect()
    }

    /// The positions of the tabs not in the sorted list `except`.
    fn others(&self, except: &[usize]) -> Vec<usize> {
        (0..self.slots.len())
            .filter(|at| except.binary_search(at).is_err())
            .collect()
    }

    /// Where a run of tabs inserted at `at` among `rest` can go without
    /// splitting a group: `at`, or the nearer end of the group it is inside.
    fn settle(&self, rest: &[usize], at: usize) -> usize {
        let group = |place: usize| self.slots[rest[place]];
        if at == 0 || at >= rest.len() || group(at - 1).is_none() || group(at - 1) != group(at) {
            return at;
        }
        let id = group(at);
        let mut start = at;
        while start > 0 && group(start - 1) == id {
            start -= 1;
        }
        let mut end = at;
        while end < rest.len() && group(end) == id {
            end += 1;
        }
        if at - start < end - at { start } else { end }
    }
}

/// Where a tab taken out of position `from` ends up when dropped in the gap
/// before the tab at `gap`: the gap counts the tab itself.
pub(crate) fn landing(from: usize, gap: usize) -> usize {
    if from < gap { gap - 1 } else { gap }
}

/// `run` inserted into `rest` at `at`.
fn splice(rest: &[usize], at: usize, run: &[usize]) -> Order {
    rest[..at]
        .iter()
        .chain(run)
        .chain(&rest[at..])
        .copied()
        .collect()
}

/// The group a tab inserted at `at` among tabs of the groups `slots` is in:
/// the one it lands inside of, else `join` if that is next to it.
fn slot_in(
    slots: &[Option<TabGroupId>],
    at: usize,
    join: Option<TabGroupId>,
) -> Option<TabGroupId> {
    let before = at
        .checked_sub(1)
        .and_then(|place| slots.get(place))
        .copied()
        .flatten();
    let after = slots.get(at).copied().flatten();
    if before.is_some() && before == after {
        return before;
    }
    join.filter(|id| Some(*id) == before || Some(*id) == after)
}

/// Keeps what the shapes say of the tabs `kept` flags, renumbering their
/// positions; a shape left with no tab goes.
pub(crate) fn retain_shapes(shapes: Vec<TabGroupShape>, kept: &[bool]) -> Vec<TabGroupShape> {
    let count = |range: Range<usize>| {
        kept.get(range)
            .unwrap_or_default()
            .iter()
            .filter(|k| **k)
            .count()
    };
    shapes
        .into_iter()
        .filter_map(|shape| {
            let end = shape.start.saturating_add(shape.len);
            let len = count(shape.start..end.min(kept.len()));
            let start = count(0..shape.start.min(kept.len()));
            (len > 0).then_some(TabGroupShape {
                start,
                len,
                ..shape
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tab groups over `slots`, where the number names the group a tab is
    /// in and zero is none.
    fn groups(slots: &[u32]) -> TabGroups {
        let mut groups = TabGroups::default();
        let mut ids = std::collections::HashMap::new();
        for &slot in slots {
            if slot != 0 && !ids.contains_key(&slot) {
                ids.insert(slot, groups.create());
            }
            groups.slots.push((slot != 0).then(|| ids[&slot]));
        }
        groups
    }

    /// The slots as numbers, in the order groups were made: 1 for the
    /// first group of the strip, and so on.
    fn view(groups: &TabGroups) -> Vec<usize> {
        let spans = groups.spans();
        groups
            .slots
            .iter()
            .map(|slot| {
                slot.and_then(|id| spans.iter().position(|(other, _)| *other == id))
                    .map_or(0, |at| at + 1)
            })
            .collect()
    }

    fn id(groups: &TabGroups, n: usize) -> TabGroupId {
        groups.spans()[n - 1].0
    }

    fn assert_neighbors(groups: &TabGroups) {
        let spans = groups.spans();
        let mut seen = Vec::new();
        for (id, _) in &spans {
            assert!(!seen.contains(id), "{id:?} is split in {:?}", groups.slots);
            seen.push(*id);
        }
    }

    #[test]
    fn landing_counts_the_tab_taken_out() {
        assert_eq!(landing(0, 3), 2);
        assert_eq!(landing(2, 2), 2);
        assert_eq!(landing(2, 3), 2);
        assert_eq!(landing(3, 1), 1);
        assert_eq!(landing(0, 0), 0);
    }

    #[test]
    fn spans_follow_the_strip() {
        let g = groups(&[0, 1, 1, 0, 2]);
        let ids: Vec<_> = g.spans().into_iter().map(|(_, span)| span).collect();
        assert_eq!(ids, [1..3, 4..5]);
        assert_eq!(g.span(id(&g, 2)), Some(4..5));
    }

    #[test]
    fn entries_put_a_label_before_each_group_and_hide_collapsed_tabs() {
        let mut g = groups(&[0, 1, 1, 2, 0]);
        let (first, second) = (id(&g, 1), id(&g, 2));
        assert_eq!(
            g.entries(),
            [
                Entry::Tab(0),
                Entry::Label(first),
                Entry::Tab(1),
                Entry::Tab(2),
                Entry::Label(second),
                Entry::Tab(3),
                Entry::Tab(4),
            ]
        );
        g.get_mut(first).expect("exists").collapsed = true;
        assert_eq!(
            g.entries(),
            [
                Entry::Tab(0),
                Entry::Label(first),
                Entry::Label(second),
                Entry::Tab(3),
                Entry::Tab(4),
            ]
        );
        assert!(g.hidden(1) && g.hidden(2) && !g.hidden(3));
        g.reveal(2);
        assert!(!g.hidden(1));
    }

    #[test]
    fn a_tab_inserted_inside_a_group_joins_it() {
        let mut g = groups(&[0, 1, 1, 0]);
        g.insert_slot(2, None);
        assert_eq!(view(&g), [0, 1, 1, 1, 0]);
    }

    #[test]
    fn a_tab_at_the_edge_of_a_group_joins_only_when_asked() {
        let mut g = groups(&[0, 1, 1, 0]);
        let first = id(&g, 1);
        g.insert_slot(3, None);
        assert_eq!(view(&g), [0, 1, 1, 0, 0]);
        g.insert_slot(3, Some(first));
        assert_eq!(view(&g), [0, 1, 1, 1, 0, 0]);
        g.insert_slot(1, Some(first));
        assert_eq!(view(&g), [0, 1, 1, 1, 1, 0, 0]);
        // A group that is not beside the tab is not joined.
        let mut far = groups(&[1, 0, 0, 2]);
        let other = id(&far, 2);
        far.insert_slot(1, Some(other));
        assert_eq!(view(&far), [1, 0, 0, 0, 2]);
    }

    #[test]
    fn removing_the_last_tab_of_a_group_removes_the_group() {
        let mut g = groups(&[0, 1, 0]);
        g.remove_slot(1);
        assert!(g.is_empty());
        assert_eq!(view(&g), [0, 0]);
    }

    #[test]
    fn grouping_tabs_gathers_them_where_the_first_was() {
        let mut g = groups(&[0, 0, 0, 0, 0]);
        let (new, order) = g.group_tabs(&[3, 1], None).expect("grouped");
        assert_eq!(order, [0, 1, 3, 2, 4]);
        assert_eq!(view(&g), [0, 1, 1, 0, 0]);
        assert_eq!(g.span(new), Some(1..3));
    }

    #[test]
    fn a_new_group_takes_the_first_color_not_in_use() {
        let mut g = groups(&[0, 0, 0]);
        let (first, _) = g.group_tabs(&[0], None).expect("grouped");
        let (second, _) = g.group_tabs(&[1], None).expect("grouped");
        assert_eq!(g.get(first).expect("exists").color, TabGroupColor::Blue);
        assert_eq!(g.get(second).expect("exists").color, TabGroupColor::Cyan);
    }

    #[test]
    fn grouping_into_a_group_puts_the_tabs_after_its_last() {
        let mut g = groups(&[1, 1, 0, 0, 2]);
        let target = id(&g, 1);
        let (_, order) = g.group_tabs(&[3], Some(target)).expect("grouped");
        assert_eq!(order, [0, 1, 3, 2, 4]);
        assert_eq!(view(&g), [1, 1, 1, 0, 2]);
        // Tabs already in the group stay where they are.
        let (_, order) = g.group_tabs(&[0, 1], Some(target)).expect("grouped");
        assert_eq!(order, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn grouping_never_splits_another_group() {
        let mut g = groups(&[1, 1, 1, 1, 0]);
        // The new group would start inside group 1, so it goes after it.
        let (_, order) = g.group_tabs(&[2, 4], None).expect("grouped");
        assert_eq!(order, [0, 1, 3, 2, 4]);
        assert_eq!(view(&g), [1, 1, 1, 2, 2]);
        assert_neighbors(&g);
    }

    #[test]
    fn grouping_a_tab_out_of_a_group_leaves_the_rest_whole() {
        let mut g = groups(&[1, 1, 1, 0]);
        let (_, order) = g.group_tabs(&[1], None).expect("grouped");
        assert_eq!(order, [0, 2, 1, 3]);
        assert_eq!(view(&g), [1, 1, 2, 0]);
    }

    #[test]
    fn grouping_nothing_or_into_nothing_is_refused() {
        let mut g = groups(&[0, 0]);
        assert!(g.group_tabs(&[], None).is_none());
        assert!(g.group_tabs(&[9], None).is_none());
        let gone = {
            let mut other = groups(&[1]);
            let id = id(&other, 1);
            other.dissolve(id);
            id
        };
        assert!(g.group_tabs(&[0], Some(gone)).is_none());
    }

    #[test]
    fn ungrouping_the_edge_of_a_group_leaves_it_in_place() {
        let mut g = groups(&[0, 1, 1, 1, 0]);
        assert_eq!(g.ungroup_tabs(&[1, 3]), [0, 1, 2, 3, 4]);
        assert_eq!(view(&g), [0, 0, 1, 0, 0]);
    }

    #[test]
    fn ungrouping_a_middle_tab_moves_it_past_the_group() {
        let mut g = groups(&[0, 1, 1, 1, 0]);
        assert_eq!(g.ungroup_tabs(&[2]), [0, 1, 3, 2, 4]);
        assert_eq!(view(&g), [0, 1, 1, 0, 0]);
        assert_neighbors(&g);
    }

    #[test]
    fn ungrouping_every_tab_removes_the_group() {
        let mut g = groups(&[1, 1]);
        g.ungroup_tabs(&[0, 1]);
        assert!(g.is_empty());
        assert_eq!(g.ungroup_tabs(&[0]), [0, 1]);
    }

    #[test]
    fn dissolving_keeps_the_tabs() {
        let mut g = groups(&[0, 1, 1, 2]);
        let first = id(&g, 1);
        g.dissolve(first);
        assert_eq!(view(&g), [0, 0, 0, 1]);
    }

    #[test]
    fn moving_a_tab_into_a_group_joins_it() {
        let mut g = groups(&[0, 1, 1, 0]);
        let order = g.move_tabs(&[0], 2, None);
        assert_eq!(order, [1, 0, 2, 3]);
        assert_eq!(view(&g), [1, 1, 1, 0]);
    }

    #[test]
    fn moving_a_tab_out_of_a_group_leaves_it() {
        let mut g = groups(&[1, 1, 1, 0]);
        let order = g.move_tabs(&[1], 4, None);
        assert_eq!(order, [0, 2, 3, 1]);
        assert_eq!(view(&g), [1, 1, 0, 0]);
    }

    #[test]
    fn moving_a_tab_beside_a_group_joins_it_only_when_asked() {
        let mut g = groups(&[1, 1, 0, 0]);
        let first = id(&g, 1);
        g.move_tabs(&[3], 2, None);
        assert_eq!(view(&g), [1, 1, 0, 0]);
        g.move_tabs(&[3], 2, Some(first));
        assert_eq!(view(&g), [1, 1, 1, 0]);
    }

    #[test]
    fn several_tabs_move_together_and_keep_their_order() {
        let mut g = groups(&[0, 0, 0, 0, 0]);
        // Picked in the order 3, 0: they land in strip order.
        let order = g.move_tabs(&[3, 0], 2, None);
        assert_eq!(order, [1, 0, 3, 2, 4]);
        assert_eq!(view(&g), [0, 0, 0, 0, 0]);
        // At the end of the strip, and past it.
        assert_eq!(g.move_tabs(&[1, 2], 5, None), [0, 3, 4, 1, 2]);
        assert_eq!(g.move_tabs(&[0, 1], 99, None), [2, 3, 4, 0, 1]);
    }

    #[test]
    fn several_tabs_dropped_inside_a_group_all_join_it() {
        let mut g = groups(&[0, 0, 1, 1, 0]);
        let order = g.move_tabs(&[0, 1], 3, None);
        assert_eq!(order, [2, 0, 1, 3, 4]);
        assert_eq!(view(&g), [1, 1, 1, 1, 0]);
    }

    #[test]
    fn several_tabs_leave_their_group_and_join_another_beside_the_place() {
        let mut g = groups(&[1, 1, 0, 2, 2]);
        let first = id(&g, 1);
        // The group they land beside is joined only when asked.
        assert_eq!(g.move_tabs(&[0, 1], 3, None), [2, 0, 1, 3, 4]);
        assert_eq!(view(&g), [0, 0, 0, 1, 1]);
        assert!(g.get(first).is_none());
        let mut g = groups(&[1, 1, 0, 2, 2]);
        let second = id(&g, 2);
        g.move_tabs(&[0, 1], 3, Some(second));
        assert_eq!(view(&g), [0, 1, 1, 1, 1]);
    }

    #[test]
    fn moving_no_tab_or_unknown_ones_changes_nothing() {
        let mut g = groups(&[0, 1, 1]);
        assert_eq!(g.move_tabs(&[], 2, None), [0, 1, 2]);
        assert_eq!(g.move_tabs(&[7], 0, None), [0, 1, 2]);
        assert_eq!(view(&g), [0, 1, 1]);
    }

    #[test]
    fn moving_the_only_tab_of_a_group_away_removes_the_group() {
        let mut g = groups(&[0, 1, 0]);
        g.move_tabs(&[1], 3, None);
        assert!(g.is_empty());
    }

    #[test]
    fn a_tab_that_stays_in_its_group_keeps_the_group() {
        let mut g = groups(&[1, 1, 1]);
        let first = id(&g, 1);
        let order = g.move_tabs(&[0], 2, Some(first));
        assert_eq!(order, [1, 0, 2]);
        assert_eq!(view(&g), [1, 1, 1]);
        assert!(g.get(first).is_some());
    }

    #[test]
    fn moving_a_group_takes_all_its_tabs() {
        let mut g = groups(&[1, 1, 0, 0, 2]);
        let first = id(&g, 1);
        let order = g.move_group(first, 4);
        assert_eq!(order, [2, 3, 0, 1, 4]);
        assert_eq!(view(&g), [0, 0, 1, 1, 2]);
        assert_eq!(g.span(first), Some(2..4));
    }

    #[test]
    fn moving_a_group_to_where_it_is_changes_nothing() {
        let mut g = groups(&[0, 1, 1, 0]);
        let first = id(&g, 1);
        for gap in 1..=3 {
            assert_eq!(g.move_group(first, gap), [0, 1, 2, 3]);
        }
    }

    #[test]
    fn a_group_dropped_inside_another_goes_to_its_nearer_end() {
        let mut g = groups(&[1, 1, 1, 1, 0, 2]);
        let second = id(&g, 2);
        // Just inside the first group, near its start.
        assert_eq!(g.move_group(second, 1), [5, 0, 1, 2, 3, 4]);
        assert_neighbors(&g);
        let mut g = groups(&[1, 1, 1, 1, 0, 2]);
        let second = id(&g, 2);
        assert_eq!(g.move_group(second, 3), [0, 1, 2, 3, 5, 4]);
        assert_neighbors(&g);
    }

    #[test]
    fn appending_renumbers_the_groups_of_the_other() {
        let mut g = groups(&[1, 0]);
        g.append(groups(&[0, 1, 1]));
        assert_eq!(view(&g), [1, 0, 0, 2, 2]);
        assert_eq!(g.spans().len(), 2);
        let (first, second) = (id(&g, 1), id(&g, 2));
        assert_ne!(first, second);
    }

    fn shape(name: &str, start: usize, len: usize) -> TabGroupShape {
        TabGroupShape {
            name: name.to_owned(),
            color: TabGroupColor::Green,
            icon: None,
            collapsed: false,
            locked: false,
            start,
            len,
        }
    }

    #[test]
    fn shapes_round_trip_with_names_colors_and_collapsing() {
        let mut shapes = vec![shape("api", 1, 2), shape("", 3, 1)];
        shapes[1].collapsed = true;
        shapes[1].color = TabGroupColor::Red;
        let g = TabGroups::from_shapes(5, &shapes);
        assert_eq!(g.shapes(), shapes);
        let text = serde_json::to_string(&shapes).expect("serializes");
        let back: Vec<TabGroupShape> = serde_json::from_str(&text).expect("parses");
        assert_eq!(TabGroups::from_shapes(5, &back).shapes(), shapes);
    }

    #[test]
    fn a_shape_needs_only_its_span() {
        let shape: TabGroupShape =
            serde_json::from_str(r#"{ "start": 2, "len": 3 }"#).expect("parses");
        assert_eq!(shape.name, "");
        assert_eq!(shape.color, TabGroupColor::Blue);
        assert_eq!(shape.icon, None);
        assert!(!shape.collapsed);
        assert!(!shape.locked);
    }

    #[test]
    fn icons_and_locks_are_written_only_when_set() {
        let plain = serde_json::to_string(&shape("a", 0, 1)).expect("serializes");
        assert!(
            !plain.contains("icon") && !plain.contains("locked"),
            "{plain}"
        );
        let mut set = shape("a", 0, 1);
        set.icon = Some(GroupIcon::Rocket);
        set.locked = true;
        let text = serde_json::to_string(&set).expect("serializes");
        assert!(text.contains(r#""icon":"rocket""#), "{text}");
        assert!(text.contains(r#""locked":true"#), "{text}");
        assert_eq!(
            serde_json::from_str::<TabGroupShape>(&text).expect("parses"),
            set
        );
        let g = TabGroups::from_shapes(2, &[set.clone()]);
        assert_eq!(g.shapes(), [set]);
    }

    #[test]
    fn every_icon_has_its_own_name_in_the_file_and_in_the_menu() {
        let mut files = std::collections::HashSet::new();
        let mut labels = std::collections::HashSet::new();
        for icon in GroupIcon::ALL {
            let text = serde_json::to_string(&icon).expect("serializes");
            let back: GroupIcon = serde_json::from_str(&text).expect("parses");
            assert_eq!(back, icon);
            assert!(files.insert(text));
            assert!(labels.insert(icon.label()));
        }
        assert_eq!(
            serde_json::to_string(&GroupIcon::Lightbulb).unwrap(),
            r#""lightbulb""#
        );
        assert!(serde_json::from_str::<GroupIcon>(r#""unknown""#).is_err());
    }

    #[test]
    fn only_tabs_of_a_locked_group_are_locked() {
        let mut g = groups(&[0, 1, 1, 2]);
        let (first, second) = (id(&g, 1), id(&g, 2));
        assert!((0..4).all(|at| !g.is_locked(at)));
        g.get_mut(first).expect("a group").locked = true;
        assert_eq!(
            (0..5).map(|at| g.is_locked(at)).collect::<Vec<_>>(),
            [false, true, true, false, false]
        );
        g.get_mut(second).expect("a group").locked = true;
        assert!(g.is_locked(3));
    }

    #[test]
    fn a_look_is_put_back_without_touching_the_rest() {
        let mut g = groups(&[1, 1]);
        let first = id(&g, 1);
        let group = g.get_mut(first).expect("a group");
        group.collapsed = true;
        let before = group.look();
        group.dress(Look {
            name: "api".to_owned(),
            color: TabGroupColor::Red,
            icon: Some(GroupIcon::Bug),
        });
        assert_ne!(group.look(), before);
        group.dress(before.clone());
        assert_eq!(group.look(), before);
        assert!(group.collapsed);
        let kept = group.kept();
        group.locked = true;
        group.collapsed = false;
        group.restore(kept);
        assert!(group.collapsed && !group.locked);
    }

    /// The groups of `shapes` over `count` tabs as names and spans.
    fn repaired(count: usize, shapes: &[TabGroupShape]) -> Vec<(String, Range<usize>)> {
        let g = TabGroups::from_shapes(count, shapes);
        g.spans()
            .into_iter()
            .map(|(id, span)| (g.get(id).expect("exists").name.clone(), span))
            .collect()
    }

    #[test]
    fn empty_and_unreachable_shapes_are_left_out() {
        let shapes = [
            shape("empty", 0, 0),
            shape("far", 9, 2),
            shape("at the end", 5, 1),
            shape("ok", 1, 2),
        ];
        assert_eq!(repaired(5, &shapes), [("ok".to_owned(), 1..3)]);
        assert_eq!(repaired(0, &[shape("a", 0, 1)]), []);
        assert_eq!(repaired(3, &[]), []);
    }

    #[test]
    fn a_shape_reaching_past_the_last_tab_is_cut_short() {
        assert_eq!(
            repaired(5, &[shape("long", 3, 4)]),
            [("long".to_owned(), 3..5)]
        );
        // A length that would overflow cannot panic.
        let huge = shape("huge", 2, usize::MAX);
        assert_eq!(repaired(4, &[huge]), [("huge".to_owned(), 2..4)]);
    }

    #[test]
    fn a_shape_overlapping_an_earlier_one_keeps_the_tabs_after_it() {
        let shapes = [shape("a", 0, 2), shape("b", 1, 3), shape("c", 2, 1)];
        assert_eq!(
            repaired(5, &shapes),
            [("a".to_owned(), 0..2), ("b".to_owned(), 2..4)]
        );
        // One inside another leaves nothing.
        let shapes = [shape("outer", 0, 4), shape("inner", 1, 2)];
        assert_eq!(repaired(4, &shapes), [("outer".to_owned(), 0..4)]);
    }

    #[test]
    fn repaired_groups_keep_their_look_and_lock() {
        let mut long = shape("long", 1, 9);
        long.collapsed = true;
        long.locked = true;
        let g = TabGroups::from_shapes(3, &[long]);
        let id = id(&g, 1);
        let group = g.get(id).expect("exists");
        assert!(group.collapsed && group.locked);
        assert_eq!(g.span(id), Some(1..3));
    }

    #[test]
    fn groups_follow_their_tabs_to_new_positions() {
        let shapes = [shape("a", 0, 2), shape("b", 2, 2)];
        // The tab numbered 1 is gone and the rest are shifted.
        let positions = [Some(0), None, Some(1), Some(2)];
        let g = TabGroups::from_positions(3, &shapes, &positions);
        let spans: Vec<_> = g.spans().into_iter().map(|(_, span)| span).collect();
        assert_eq!(spans, [0..1, 1..3]);
        // Tabs that no longer neighbor one another do not stay a group.
        let apart = [Some(0), Some(2)];
        let g = TabGroups::from_positions(4, &[shape("a", 0, 2)], &apart);
        assert!(g.is_empty());
    }

    #[test]
    fn retaining_shapes_renumbers_and_drops_empty_ones() {
        let shapes = vec![shape("a", 0, 2), shape("b", 2, 2), shape("c", 4, 1)];
        let kept = [true, false, false, false, true];
        let shapes = retain_shapes(shapes, &kept);
        let spans: Vec<_> = shapes
            .iter()
            .map(|shape| (shape.name.as_str(), shape.start, shape.len))
            .collect();
        assert_eq!(spans, [("a", 0, 1), ("c", 1, 1)]);
    }

    #[test]
    fn groups_that_overlap_after_their_tabs_moved_keep_what_the_first_left() {
        let shapes = [shape("a", 0, 2), shape("b", 1, 4)];
        let positions = [Some(0), Some(1), Some(2), Some(3), Some(4)];
        let g = TabGroups::from_positions(5, &shapes, &positions);
        let spans: Vec<_> = g.spans().into_iter().map(|(_, span)| span).collect();
        assert_eq!(spans, [0..2, 2..5]);
        // Tabs still apart are left out, with or without an overlap.
        let apart = [Some(0), Some(1), Some(3), Some(4), Some(5)];
        let g = TabGroups::from_positions(6, &[shape("a", 0, 2), shape("b", 1, 4)], &apart);
        assert_eq!(g.spans().len(), 1);
    }

    #[test]
    fn a_tab_that_opens_later_is_of_the_group_its_neighbors_are_in() {
        // The tab written at 2, a page that is read first, was the last of the group of 0..3.
        let shapes = [shape("a", 0, 3), shape("b", 3, 1)];
        let positions = [Some(0), Some(1), None, Some(2)];
        let g = TabGroups::from_positions(3, &shapes, &positions);
        assert_eq!(g.of_written(&shapes, &positions, 2), g.of(0));
        assert!(g.of_written(&shapes, &positions, 2).is_some());
        // Outside of every group, or with no tab of its group yet, it joins none.
        assert_eq!(g.of_written(&shapes, &positions, 4), None);
        let alone = [Some(0), None];
        let g = TabGroups::from_positions(1, &[shape("a", 1, 1)], &alone);
        assert_eq!(g.of_written(&[shape("a", 1, 1)], &alone, 1), None);
    }

    #[test]
    fn tabs_listed_twice_still_make_one_group() {
        // A file listed twice in a saved group is one tab.
        let g = TabGroups::from_positions(2, &[shape("a", 0, 3)], &[Some(0), Some(1), Some(1)]);
        assert_eq!(g.spans().len(), 1);
        assert_eq!(g.span(id(&g, 1)), Some(0..2));
    }

    #[test]
    fn a_tab_opened_from_a_tab_goes_past_its_tab_group() {
        let g = groups(&[0, 1, 1, 1, 0]);
        // Out of a group: after its last tab, wherever in it the tab is.
        for at in 1..=3 {
            assert_eq!(g.past(at), 4);
        }
        // Out of no group: right after.
        assert_eq!(g.past(0), 1);
        assert_eq!(g.past(4), 5);
        // Past the strip, and over no tabs, it is the end.
        assert_eq!(g.past(9), 5);
        assert_eq!(TabGroups::default().past(0), 0);
        let mut g = g;
        g.insert_slot(4, None);
        assert_eq!(view(&g), [0, 1, 1, 1, 0, 0]);
    }

    #[test]
    fn a_tab_opened_beside_two_groups_joins_neither() {
        let mut g = groups(&[1, 1, 2, 2]);
        let at = g.past(0);
        assert_eq!(at, 2);
        g.insert_slot(at, None);
        assert_eq!(view(&g), [1, 1, 0, 2, 2]);
        assert_neighbors(&g);
    }

    #[test]
    fn a_gap_inside_a_group_is_moved_to_its_nearer_end() {
        let g = groups(&[0, 1, 1, 1, 1, 0]);
        assert_eq!(g.outside(0), 0);
        assert_eq!(g.outside(1), 1);
        assert_eq!(g.outside(2), 1);
        assert_eq!(g.outside(4), 5);
        assert_eq!(g.outside(5), 5);
        assert_eq!(g.outside(6), 6);
        assert_eq!(g.outside(99), 6);
        assert_eq!(TabGroups::default().outside(3), 0);
    }

    #[test]
    fn closing_tabs_at_the_start_the_end_and_the_middle_keeps_the_group() {
        for closed in [1, 2, 3] {
            let mut g = groups(&[0, 1, 1, 1, 0]);
            g.remove_slot(closed);
            assert_eq!(view(&g), [0, 1, 1, 0], "closed {closed}");
        }
    }

    #[test]
    fn closing_every_tab_of_a_collapsed_group_removes_it_and_its_label() {
        let mut g = groups(&[0, 1, 1, 0]);
        let first = id(&g, 1);
        g.get_mut(first).expect("exists").collapsed = true;
        g.remove_slot(1);
        assert!(!g.is_empty());
        g.remove_slot(1);
        assert!(g.is_empty());
        assert!(
            g.entries()
                .iter()
                .all(|entry| matches!(entry, Entry::Tab(_)))
        );
        assert_eq!(g.entries().len(), 2);
    }

    #[test]
    fn groups_next_to_each_other_stay_apart() {
        let mut g = groups(&[1, 1, 2, 2]);
        g.remove_slot(1);
        g.remove_slot(0);
        assert_eq!(view(&g), [1, 1]);
        assert_eq!(g.spans().len(), 1);
    }

    #[test]
    fn a_collapsed_group_labels_without_its_tabs() {
        let mut g = groups(&[1, 1, 2]);
        let (first, second) = (id(&g, 1), id(&g, 2));
        g.get_mut(first).expect("exists").collapsed = true;
        g.get_mut(second).expect("exists").collapsed = true;
        assert_eq!(g.entries(), [Entry::Label(first), Entry::Label(second)]);
    }

    #[test]
    fn retaining_shapes_that_reach_past_the_tabs_cannot_panic() {
        let shapes = vec![
            shape("a", 3, 9),
            shape("b", 40, 2),
            shape("c", 0, usize::MAX),
        ];
        let shapes = retain_shapes(shapes, &[true, true, true, true]);
        let spans: Vec<_> = shapes
            .iter()
            .map(|shape| (shape.name.as_str(), shape.start, shape.len))
            .collect();
        assert_eq!(spans, [("a", 3, 1), ("c", 0, 4)]);
    }

    #[test]
    fn a_group_without_a_name_is_called_by_its_color() {
        let mut g = groups(&[1]);
        let id = id(&g, 1);
        let group = g.get_mut(id).expect("exists");
        assert_eq!(group.title(), "Blue group");
        group.name = "api".to_owned();
        assert_eq!(group.title(), "api");
        group.dress(Look {
            name: String::new(),
            color: TabGroupColor::Pink,
            icon: None,
        });
        assert_eq!(group.title(), "Pink group");
    }
}
