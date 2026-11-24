//! One level of undo for what is done to tab groups: the last change, with
//! what it takes to bring the group back as it was.

use std::path::PathBuf;

use super::{GroupId, Kept, Look, TabGroupId};

/// A change to a tab group that can be taken back.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Change<T> {
    /// The group was renamed, recolored or given another icon.
    Restyled {
        group: GroupId,
        id: TabGroupId,
        before: Look,
    },
    /// The group was dissolved; `tabs` were its members, still open.
    Ungrouped {
        group: GroupId,
        tabs: Vec<T>,
        kept: Kept,
    },
    /// The group's tabs were closed; `files` are the ones that can be
    /// opened again.
    Closed {
        group: GroupId,
        files: Vec<PathBuf>,
        kept: Kept,
    },
}

impl<T> Change<T> {
    /// Whether there is nothing to bring back.
    fn is_void(&self) -> bool {
        match self {
            Self::Restyled { .. } => false,
            Self::Ungrouped { tabs, .. } => tabs.is_empty(),
            Self::Closed { files, .. } => files.is_empty(),
        }
    }
}

/// The last change made to a tab group.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct History<T> {
    last: Option<Change<T>>,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self { last: None }
    }
}

impl<T> History<T> {
    /// Remembers `change` in place of the one before it, unless it changes
    /// nothing.
    pub(crate) fn record(&mut self, change: Change<T>) {
        if !change.is_void() {
            self.last = Some(change);
        }
    }

    /// Remembers that the look of a group went from `before` to `after`,
    /// unless it did not change.
    pub(crate) fn restyled(&mut self, group: GroupId, id: TabGroupId, before: Look, after: &Look) {
        if before != *after {
            self.record(Change::Restyled { group, id, before });
        }
    }

    /// The change to take back, which is then forgotten.
    pub(crate) fn take(&mut self) -> Option<Change<T>> {
        self.last.take()
    }

    pub(crate) fn can_undo(&self) -> bool {
        self.last.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{GroupIcon, TabGroupColor, TabGroupShape, TabGroups};
    use super::*;

    fn look(name: &str) -> Look {
        Look {
            name: name.to_owned(),
            color: TabGroupColor::Blue,
            icon: None,
        }
    }

    fn kept() -> Kept {
        Kept {
            look: look("core"),
            collapsed: false,
            locked: true,
        }
    }

    /// An editor group and tab group to name in a change.
    fn ids() -> (GroupId, TabGroupId) {
        let shape = TabGroupShape {
            name: String::new(),
            color: TabGroupColor::Blue,
            icon: None,
            collapsed: false,
            locked: false,
            start: 0,
            len: 1,
        };
        let groups = TabGroups::from_shapes(1, &[shape]);
        (GroupId(0), groups.spans()[0].0)
    }

    #[test]
    fn nothing_is_there_to_undo_at_first() {
        let mut history = History::<u32>::default();
        assert!(!history.can_undo());
        assert_eq!(history.take(), None);
    }

    #[test]
    fn only_the_last_change_is_kept_and_taking_it_forgets_it() {
        let (group, id) = ids();
        let mut history = History::<u32>::default();
        history.restyled(group, id, look("a"), &look("b"));
        history.restyled(group, id, look("b"), &look("c"));
        assert!(history.can_undo());
        assert_eq!(
            history.take(),
            Some(Change::Restyled {
                group,
                id,
                before: look("b")
            })
        );
        assert_eq!(history.take(), None);
    }

    #[test]
    fn a_look_that_did_not_change_is_not_a_change() {
        let (group, id) = ids();
        let mut history = History::<u32>::default();
        history.restyled(group, id, look("a"), &look("a"));
        assert!(!history.can_undo());
        let mut after = look("a");
        after.icon = Some(GroupIcon::Star);
        history.restyled(group, id, look("a"), &after);
        assert!(history.can_undo());
    }

    #[test]
    fn a_change_with_nothing_to_bring_back_leaves_the_last_one_alone() {
        let (group, id) = ids();
        let mut history = History::<u32>::default();
        history.restyled(group, id, look("a"), &look("b"));
        history.record(Change::Ungrouped {
            group,
            tabs: Vec::new(),
            kept: kept(),
        });
        history.record(Change::Closed {
            group,
            files: Vec::new(),
            kept: kept(),
        });
        assert!(matches!(history.take(), Some(Change::Restyled { .. })));
    }

    #[test]
    fn closing_and_ungrouping_replace_an_earlier_change() {
        let (group, id) = ids();
        let mut history = History::<u32>::default();
        history.restyled(group, id, look("a"), &look("b"));
        history.record(Change::Ungrouped {
            group,
            tabs: vec![1, 2],
            kept: kept(),
        });
        assert!(matches!(history.take(), Some(Change::Ungrouped { .. })));
        history.record(Change::Closed {
            group,
            files: vec![PathBuf::from("a.rs")],
            kept: kept(),
        });
        assert!(matches!(history.take(), Some(Change::Closed { .. })));
    }
}
