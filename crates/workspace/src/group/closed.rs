//! The tabs closed lately, kept so that they can be opened again where they
//! were.
//!
//! One closing step, such as "close others" or closing a tab group, is one
//! [`Closure`]: opening it again brings back all its tabs together. The
//! history is bounded, and a tab that is closed again after it was reopened
//! replaces its older entry rather than piling up beside it.

use std::collections::VecDeque;
use std::path::PathBuf;

use super::{GroupId, Kept, TabGroupId, TabGroups};

/// How many closing steps are kept; the oldest go first.
pub(crate) const CAPACITY: usize = 50;

/// What a closed tab showed.
///
/// Documents that were never saved are not kept: closing them asked to save
/// or discard, so there is nothing to open again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Page {
    File(PathBuf),
    Settings,
    Commits,
    Shortcuts,
    /// A web page, by its address.
    Browser(String),
}

/// The tab group a closed tab was in, with what it takes to make the group
/// again once all its tabs are gone.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Membership {
    pub id: TabGroupId,
    pub kept: Kept,
}

impl Membership {
    /// The tab group the tab at `index` is in.
    pub(crate) fn of(tab_groups: &TabGroups, index: usize) -> Option<Self> {
        let id = tab_groups.of(index)?;
        Some(Self {
            id,
            kept: tab_groups.get(id)?.kept(),
        })
    }
}

/// A tab as it was when it closed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ClosedTab {
    pub page: Page,
    /// The editor group it was in, which may be gone by now.
    pub group: GroupId,
    /// Its place among the tabs of that group when it closed.
    pub index: usize,
    pub membership: Option<Membership>,
    /// Which editor group it was in, counted from 1 in reading order, when the window had
    /// several.
    pub group_number: Option<usize>,
    /// When it closed, in seconds since the Unix epoch.
    pub closed_at: u64,
}

/// Names one closing step while it is under way, so that the tabs it closes
/// one after another end up in one entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Batch(u64);

/// The tabs one closing step closed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Closure {
    batch: Batch,
    tabs: Vec<ClosedTab>,
}

impl Closure {
    /// The tabs in the order they closed, which is the order they had in
    /// their strips when the step closes tabs from left to right.
    pub(crate) fn tabs(&self) -> &[ClosedTab] {
        &self.tabs
    }

    /// When the step closed its last tab, in seconds since the Unix epoch.
    pub(crate) fn closed_at(&self) -> u64 {
        self.tabs.iter().map(|tab| tab.closed_at).max().unwrap_or(0)
    }

    /// Where the tabs were: the editor groups, when the window had several, and the tab groups
    /// they were in, as `Group 2 · api`. Empty for tabs that were in neither.
    pub(crate) fn places(&self) -> String {
        let mut groups: Vec<usize> = Vec::new();
        let mut tab_groups: Vec<&str> = Vec::new();
        for tab in &self.tabs {
            if let Some(number) = tab.group_number
                && !groups.contains(&number)
            {
                groups.push(number);
            }
            if let Some(membership) = &tab.membership {
                let name = membership.kept.look.name.as_str();
                let name = if name.is_empty() { "Unnamed" } else { name };
                if !tab_groups.contains(&name) {
                    tab_groups.push(name);
                }
            }
        }
        let mut parts: Vec<String> = Vec::new();
        match groups.as_slice() {
            [] => {}
            [number] => parts.push(format!("Group {number}")),
            many => parts.push(format!("{} groups", many.len())),
        }
        match tab_groups.as_slice() {
            [] => {}
            [name] => parts.push((*name).to_owned()),
            many => parts.push(format!("{} tab groups", many.len())),
        }
        parts.join(" \u{b7} ")
    }

    /// The tabs in the order to open them again: the last closed first, so
    /// that each finds the tabs around it where they were and takes the
    /// place it recorded.
    pub(crate) fn reopening(&self) -> impl Iterator<Item = &ClosedTab> {
        self.tabs.iter().rev()
    }
}

/// The closing steps of a window, the latest last.
#[derive(Debug, Default)]
pub(crate) struct ClosedTabs {
    next: u64,
    closures: VecDeque<Closure>,
}

impl ClosedTabs {
    /// Starts a closing step: the tabs recorded under the batch it returns
    /// are one entry.
    pub(crate) fn begin(&mut self) -> Batch {
        self.next += 1;
        Batch(self.next)
    }

    /// Notes a tab closed in `batch`. The file it showed is no longer
    /// listed by earlier steps, and the oldest step goes when there are too
    /// many.
    pub(crate) fn record(&mut self, batch: Batch, tab: ClosedTab) {
        for closure in &mut self.closures {
            if closure.batch != batch {
                closure.tabs.retain(|other| other.page != tab.page);
            }
        }
        self.closures.retain(|closure| !closure.tabs.is_empty());
        match self.closures.back_mut() {
            Some(latest) if latest.batch == batch => latest.tabs.push(tab),
            _ => {
                self.closures.push_back(Closure {
                    batch,
                    tabs: vec![tab],
                });
                if self.closures.len() > CAPACITY {
                    self.closures.pop_front();
                }
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.closures.is_empty()
    }

    /// The closing steps, the latest first.
    pub(crate) fn recent(&self) -> impl Iterator<Item = &Closure> {
        self.closures.iter().rev()
    }

    /// Takes the `nth` latest step out of the history, `0` being the latest.
    pub(crate) fn take(&mut self, nth: usize) -> Option<Closure> {
        let at = self.closures.len().checked_sub(nth + 1)?;
        self.closures.remove(at)
    }

    /// Notes that the tab group `old` of `group` was made again as `new`,
    /// so that the tabs it had still rejoin it.
    pub(crate) fn rebind(&mut self, group: GroupId, old: TabGroupId, new: TabGroupId) {
        let members = self
            .closures
            .iter_mut()
            .flat_map(|closure| &mut closure.tabs)
            .filter(|tab| tab.group == group)
            .filter_map(|tab| tab.membership.as_mut())
            .filter(|membership| membership.id == old);
        for membership in members {
            membership.id = new;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{TabGroupColor, TabGroupShape};
    use super::*;

    fn file(name: &str, index: usize) -> ClosedTab {
        ClosedTab {
            page: Page::File(PathBuf::from(name)),
            group: GroupId(0),
            index,
            membership: None,
            group_number: None,
            closed_at: 0,
        }
    }

    fn pages(closure: &Closure) -> Vec<String> {
        closure
            .tabs()
            .iter()
            .map(|tab| match &tab.page {
                Page::File(path) => path.display().to_string(),
                Page::Settings => "settings".to_owned(),
                Page::Commits => "commits".to_owned(),
                Page::Shortcuts => "shortcuts".to_owned(),
                Page::Browser(url) => format!("browser {url}"),
            })
            .collect()
    }

    /// Closes each of `names` in a step of its own.
    fn closed(names: &[&str]) -> ClosedTabs {
        let mut closed = ClosedTabs::default();
        for (index, name) in names.iter().enumerate() {
            let batch = closed.begin();
            closed.record(batch, file(name, index));
        }
        closed
    }

    fn shape(start: usize, len: usize) -> TabGroupShape {
        TabGroupShape {
            name: "core".to_owned(),
            color: TabGroupColor::Blue,
            icon: None,
            collapsed: false,
            locked: true,
            start,
            len,
        }
    }

    #[test]
    fn nothing_is_closed_at_first() {
        let mut closed = ClosedTabs::default();
        assert!(closed.is_empty());
        assert!(closed.take(0).is_none());
        assert_eq!(closed.recent().count(), 0);
    }

    #[test]
    fn the_latest_step_comes_first_and_taking_it_forgets_it() {
        let mut closed = closed(&["a", "b", "c"]);
        let order: Vec<_> = closed.recent().map(pages).collect();
        assert_eq!(order, [["c"], ["b"], ["a"]]);
        assert_eq!(pages(&closed.take(0).expect("a step")), ["c"]);
        assert_eq!(closed.recent().count(), 2);
        // Taking an older step leaves the others in order.
        assert_eq!(pages(&closed.take(1).expect("a step")), ["a"]);
        assert_eq!(pages(&closed.take(0).expect("a step")), ["b"]);
        assert!(closed.take(0).is_none());
    }

    #[test]
    fn taking_past_the_oldest_step_takes_nothing() {
        let mut closed = closed(&["a", "b"]);
        assert!(closed.take(2).is_none());
        assert_eq!(closed.recent().count(), 2);
    }

    #[test]
    fn tabs_closed_in_one_batch_are_one_step() {
        let mut closed = ClosedTabs::default();
        let batch = closed.begin();
        for (index, name) in ["a", "b", "c"].iter().enumerate() {
            closed.record(batch, file(name, index));
        }
        assert_eq!(closed.recent().count(), 1);
        let step = closed.take(0).expect("a step");
        assert_eq!(pages(&step), ["a", "b", "c"]);
    }

    #[test]
    fn a_batch_reopens_from_the_last_tab_closed_to_the_first() {
        let mut closed = ClosedTabs::default();
        let batch = closed.begin();
        // Closing a, b and e of [a b c d e] one after another.
        closed.record(batch, file("a", 0));
        closed.record(batch, file("b", 0));
        closed.record(batch, file("e", 2));
        let step = closed.take(0).expect("a step");
        let order: Vec<_> = step.reopening().map(|tab| tab.index).collect();
        assert_eq!(order, [2, 0, 0]);
    }

    #[test]
    fn a_step_that_comes_later_is_not_part_of_the_batch_before_it() {
        let mut closed = ClosedTabs::default();
        let first = closed.begin();
        closed.record(first, file("a", 0));
        let second = closed.begin();
        closed.record(second, file("b", 0));
        closed.record(first, file("c", 1));
        assert_eq!(closed.recent().count(), 3);
    }

    #[test]
    fn the_oldest_steps_go_when_there_are_too_many() {
        let names: Vec<String> = (0..CAPACITY + 5).map(|n| format!("f{n}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let closed = closed(&names);
        assert_eq!(closed.recent().count(), CAPACITY);
        let oldest = closed.recent().last().expect("a step");
        assert_eq!(pages(oldest), ["f5"]);
        let latest = closed.recent().next().expect("a step");
        assert_eq!(pages(latest), [format!("f{}", CAPACITY + 4)]);
    }

    #[test]
    fn a_file_closed_again_is_listed_once() {
        let mut closed = closed(&["a", "b"]);
        let batch = closed.begin();
        closed.record(batch, file("a", 3));
        let order: Vec<_> = closed.recent().map(pages).collect();
        assert_eq!(order, [["a"], ["b"]]);
        assert_eq!(closed.recent().next().expect("a step").tabs()[0].index, 3);
    }

    #[test]
    fn a_file_closed_again_leaves_the_rest_of_an_older_step() {
        let mut closed = ClosedTabs::default();
        let batch = closed.begin();
        closed.record(batch, file("a", 0));
        closed.record(batch, file("b", 1));
        let later = closed.begin();
        closed.record(later, file("b", 0));
        let order: Vec<_> = closed.recent().map(pages).collect();
        assert_eq!(order, [vec!["b"], vec!["a"]]);
    }

    #[test]
    fn a_file_shown_in_two_groups_is_kept_for_both_in_one_step() {
        let mut closed = ClosedTabs::default();
        let batch = closed.begin();
        closed.record(batch, file("a", 0));
        closed.record(
            batch,
            ClosedTab {
                group: GroupId(1),
                ..file("a", 0)
            },
        );
        assert_eq!(closed.take(0).expect("a step").tabs().len(), 2);
    }

    #[test]
    fn settings_and_commits_are_remembered_like_files() {
        let mut closed = ClosedTabs::default();
        let batch = closed.begin();
        for (index, page) in [Page::Settings, Page::Commits].into_iter().enumerate() {
            closed.record(
                batch,
                ClosedTab {
                    page,
                    group: GroupId(0),
                    index,
                    ..file("", 0)
                },
            );
        }
        let again = closed.begin();
        closed.record(
            again,
            ClosedTab {
                page: Page::Settings,
                group: GroupId(0),
                index: 4,
                ..file("", 0)
            },
        );
        let order: Vec<_> = closed.recent().map(pages).collect();
        assert_eq!(order, [vec!["settings"], vec!["commits"]]);
    }

    #[test]
    fn a_step_is_as_old_as_its_last_tab() {
        let mut closed = ClosedTabs::default();
        let batch = closed.begin();
        for (name, at) in [("a", 100), ("b", 130), ("c", 120)] {
            closed.record(
                batch,
                ClosedTab {
                    closed_at: at,
                    ..file(name, 0)
                },
            );
        }
        assert_eq!(closed.recent().next().map(Closure::closed_at), Some(130));
    }

    fn step(tabs: impl IntoIterator<Item = ClosedTab>) -> Closure {
        let mut closed = ClosedTabs::default();
        let batch = closed.begin();
        for tab in tabs {
            closed.record(batch, tab);
        }
        closed.take(0).expect("a step")
    }

    fn placed(group_number: Option<usize>, tab_group: Option<&str>) -> ClosedTab {
        let groups = TabGroups::from_shapes(1, &[shape(0, 1)]);
        let membership = tab_group.map(|name| {
            let mut membership = Membership::of(&groups, 0).expect("in a group");
            membership.kept.look.name = name.to_owned();
            membership
        });
        ClosedTab {
            membership,
            group_number,
            ..file("a", 0)
        }
    }

    #[test]
    fn a_step_says_the_groups_its_tabs_were_in() {
        assert_eq!(step([placed(None, None)]).places(), "");
        assert_eq!(step([placed(Some(2), None)]).places(), "Group 2");
        assert_eq!(step([placed(None, Some("api"))]).places(), "api");
        assert_eq!(
            step([placed(Some(1), Some("api"))]).places(),
            "Group 1 \u{b7} api"
        );
        assert_eq!(step([placed(None, Some(""))]).places(), "Unnamed");
    }

    #[test]
    fn a_step_of_several_tabs_names_each_group_once() {
        let same = step([placed(Some(1), Some("api")), placed(Some(1), Some("api"))]);
        assert_eq!(same.places(), "Group 1 \u{b7} api");
        let groups = step([placed(Some(1), None), placed(Some(2), Some("api"))]);
        assert_eq!(groups.places(), "2 groups \u{b7} api");
        let tab_groups = step([placed(None, Some("api")), placed(None, Some("ui"))]);
        assert_eq!(tab_groups.places(), "2 tab groups");
    }

    #[test]
    fn a_tab_remembers_the_tab_group_it_was_in() {
        let groups = TabGroups::from_shapes(3, &[shape(1, 2)]);
        assert_eq!(Membership::of(&groups, 0), None);
        let membership = Membership::of(&groups, 2).expect("in a group");
        assert_eq!(Some(membership.id), groups.of(1));
        assert!(membership.kept.locked);
        assert_eq!(membership.kept.look.name, "core");
        assert_eq!(Membership::of(&groups, 9), None);
    }

    #[test]
    fn rebinding_moves_the_tabs_of_a_remade_tab_group_to_the_new_one() {
        let groups = TabGroups::from_shapes(4, &[shape(0, 2), shape(2, 2)]);
        let spans = groups.spans();
        let (old, other) = (spans[0].0, spans[1].0);
        let rebuilt = TabGroups::from_shapes(1, &[shape(0, 1)]).spans()[0].0;
        let mut closed = ClosedTabs::default();
        for (index, group) in [(0, GroupId(0)), (1, GroupId(1)), (2, GroupId(0))] {
            let batch = closed.begin();
            let at = if index == 2 { 2 } else { 0 };
            closed.record(
                batch,
                ClosedTab {
                    group,
                    membership: Membership::of(&groups, at),
                    ..file(&format!("f{index}"), index)
                },
            );
        }
        closed.rebind(GroupId(0), old, rebuilt);
        let ids: Vec<_> = closed
            .recent()
            .map(|closure| closure.tabs()[0].membership.as_ref().map(|m| m.id))
            .collect();
        // Latest first: the tab of the other tab group, the one of another
        // editor group that shares the old id, then the rebound one.
        assert_eq!(ids, [Some(other), Some(old), Some(rebuilt)]);
    }
}
