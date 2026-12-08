//! The groups as they are written to disk.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use super::tab_group::retain_shapes;
use super::{Axis, Child, Group, GroupId, Groups, Node, Split, TabGroupShape, TabGroups};

/// The weights a branch can be written with; others are taken as one.
const WEIGHTS: RangeInclusive<f32> = 0.01..=1000.0;

/// [`Groups`] without ids: the tree with its tabs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Shape<T> {
    Group {
        tabs: Vec<T>,
        /// Index in `tabs` of the tab showing.
        #[serde(default)]
        active: usize,
        /// Whether the group has the focus.
        #[serde(default)]
        focused: bool,
        /// The named runs of neighboring tabs.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tab_groups: Vec<TabGroupShape>,
        /// How many of the first tabs are pinned.
        #[serde(default, skip_serializing_if = "is_zero")]
        pinned: usize,
    },
    Split {
        axis: Axis,
        children: Vec<Branch<T>>,
    },
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// A child of a [`Shape::Split`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Branch<T> {
    pub weight: f32,
    pub shape: Shape<T>,
}

impl<T> Shape<T> {
    /// A single group holding `tabs`, the one at `active` showing.
    pub(crate) fn single(tabs: Vec<T>, active: usize) -> Self {
        Self::Group {
            tabs,
            active,
            focused: true,
            tab_groups: Vec::new(),
            pinned: 0,
        }
    }

    /// The shape with its tabs run through `keep`, which may drop or
    /// convert them. Groups left without tabs go, and so do branches left
    /// without groups; `None` when nothing is left.
    pub(crate) fn filter_map<U>(self, keep: &mut impl FnMut(T) -> Option<U>) -> Option<Shape<U>> {
        match self {
            Self::Group {
                tabs,
                active,
                focused,
                tab_groups,
                pinned,
            } => {
                let mut kept = Vec::new();
                let mut flags = Vec::with_capacity(tabs.len());
                let mut before = 0;
                let mut showing = None;
                let mut pins = 0;
                for (at, tab) in tabs.into_iter().enumerate() {
                    let tab = keep(tab);
                    flags.push(tab.is_some());
                    if let Some(tab) = tab {
                        if at == active {
                            showing = Some(kept.len());
                        }
                        if at < active {
                            before += 1;
                        }
                        if at < pinned {
                            pins += 1;
                        }
                        kept.push(tab);
                    }
                }
                (!kept.is_empty()).then(|| Shape::Group {
                    active: showing.unwrap_or_else(|| before.min(kept.len() - 1)),
                    tabs: kept,
                    focused,
                    tab_groups: retain_shapes(tab_groups, &flags),
                    pinned: pins,
                })
            }
            Self::Split { axis, children } => {
                let children: Vec<_> = children
                    .into_iter()
                    .filter_map(|child| {
                        Some(Branch {
                            weight: child.weight,
                            shape: child.shape.filter_map(keep)?,
                        })
                    })
                    .collect();
                // A branch of one child is that child.
                match <[Branch<U>; 1]>::try_from(children) {
                    Ok([only]) => Some(only.shape),
                    Err(children) => {
                        (!children.is_empty()).then_some(Shape::Split { axis, children })
                    }
                }
            }
        }
    }

    /// The groups in reading order, as tabs, the index of the active one
    /// and whether the group has the focus.
    fn leaves(&self) -> Vec<(&[T], usize, bool)> {
        match self {
            Self::Group {
                tabs,
                active,
                focused,
                ..
            } => vec![(tabs, *active, *focused)],
            Self::Split { children, .. } => children
                .iter()
                .flat_map(|child| child.shape.leaves())
                .collect(),
        }
    }

    /// The tabs of each group in reading order, with the index of the
    /// active one.
    pub(crate) fn groups(&self) -> Vec<(&[T], usize)> {
        self.leaves()
            .into_iter()
            .map(|(tabs, active, _)| (tabs, active))
            .collect()
    }

    /// The tab groups of each group in reading order.
    pub(crate) fn tab_groups(&self) -> Vec<&[TabGroupShape]> {
        match self {
            Self::Group { tab_groups, .. } => vec![tab_groups],
            Self::Split { children, .. } => children
                .iter()
                .flat_map(|child| child.shape.tab_groups())
                .collect(),
        }
    }

    /// How many of the first tabs of each group are pinned, in reading order.
    pub(crate) fn pins(&self) -> Vec<usize> {
        match self {
            Self::Group { pinned, .. } => vec![*pinned],
            Self::Split { children, .. } => children
                .iter()
                .flat_map(|child| child.shape.pins())
                .collect(),
        }
    }

    /// The tab showing in the focused group, or in the first when none is
    /// marked.
    pub(crate) fn showing(&self) -> Option<&T> {
        let leaves = self.leaves();
        let (tabs, active, _) = leaves
            .iter()
            .find(|(_, _, focused)| *focused)
            .or_else(|| leaves.first())?;
        tabs.get(*active)
    }

    /// The same tree with no tabs.
    pub(crate) fn skeleton<U>(&self) -> Shape<U> {
        match self {
            Self::Group { focused, .. } => Shape::Group {
                tabs: Vec::new(),
                active: 0,
                focused: *focused,
                tab_groups: Vec::new(),
                pinned: 0,
            },
            Self::Split { axis, children } => Shape::Split {
                axis: *axis,
                children: children
                    .iter()
                    .map(|child| Branch {
                        weight: child.weight,
                        shape: child.shape.skeleton(),
                    })
                    .collect(),
            },
        }
    }
}

impl<T: Clone> Node<T> {
    fn shape(&self, focused: GroupId) -> Shape<T> {
        match self {
            Self::Group(group) => Shape::Group {
                tabs: group.tabs.clone(),
                active: group.active,
                focused: group.id == focused,
                tab_groups: group.tab_groups.shapes(),
                pinned: group.pinned,
            },
            Self::Split(split) => Shape::Split {
                axis: split.axis,
                children: split
                    .children
                    .iter()
                    .map(|child| Branch {
                        weight: child.weight,
                        shape: child.node.shape(focused),
                    })
                    .collect(),
            },
        }
    }
}

impl<T> Node<T> {
    /// The node for `shape`, numbering groups from `next`. `None` for a
    /// branch with nothing in it.
    fn build(shape: Shape<T>, next: &mut u32, focus: &mut Option<GroupId>) -> Option<Self> {
        match shape {
            Shape::Group {
                tabs,
                active,
                focused,
                tab_groups,
                pinned,
            } => {
                let id = GroupId(*next);
                *next += 1;
                if focused && focus.is_none() {
                    *focus = Some(id);
                }
                let mut group = Group {
                    id,
                    active: active.min(tabs.len().saturating_sub(1)),
                    tab_groups: TabGroups::from_shapes(tabs.len(), &tab_groups),
                    pinned: pinned.min(tabs.len()),
                    tabs,
                };
                group.keep_pins_out_of_tab_groups();
                // The tab showing is never behind a collapsed tab group.
                group.activate(group.active);
                Some(Self::Group(group))
            }
            Shape::Split { axis, children } => {
                let children: Vec<_> = children
                    .into_iter()
                    .filter_map(|child| {
                        let weight = if WEIGHTS.contains(&child.weight) {
                            child.weight
                        } else {
                            1.0
                        };
                        let node = Self::build(child.shape, next, focus)?;
                        Some(Child { weight, node })
                    })
                    .collect();
                (!children.is_empty()).then_some(Self::Split(Split { axis, children }))
            }
        }
    }
}

impl<T: Clone> Groups<T> {
    /// The groups as they are written to disk.
    pub(crate) fn shape(&self) -> Shape<T> {
        self.root.shape(self.focused)
    }
}

impl<T> Groups<T> {
    /// Groups laid out as `shape`; the first group has the focus unless
    /// the shape says another does. Mistakes in a shape written by hand
    /// are mended: odd weights, active tabs past the end, empty branches.
    pub(crate) fn from_shape(shape: Shape<T>) -> Self {
        let mut next = 0;
        let mut focus = None;
        let Some(root) = Node::build(shape, &mut next, &mut focus) else {
            return Self::default();
        };
        let root = root.simplified();
        let mut leaves = Vec::new();
        root.leaves(&mut leaves);
        let first = leaves[0].id;
        Self {
            focused: focus.unwrap_or(first),
            root,
            next,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::{Side, TabGroupColor};

    fn group(tabs: &[u32], active: usize, focused: bool) -> Shape<u32> {
        Shape::Group {
            tabs: tabs.to_vec(),
            active,
            focused,
            tab_groups: Vec::new(),
            pinned: 0,
        }
    }

    fn tab_group(name: &str, start: usize, len: usize) -> TabGroupShape {
        TabGroupShape {
            name: name.to_owned(),
            color: TabGroupColor::Pink,
            icon: None,
            collapsed: false,
            locked: false,
            start,
            len,
        }
    }

    fn with_tab_groups(shape: Shape<u32>, groups: Vec<TabGroupShape>) -> Shape<u32> {
        match shape {
            Shape::Group {
                tabs,
                active,
                focused,
                pinned,
                ..
            } => Shape::Group {
                tabs,
                active,
                focused,
                tab_groups: groups,
                pinned,
            },
            split @ Shape::Split { .. } => split,
        }
    }

    fn split(axis: Axis, children: Vec<(f32, Shape<u32>)>) -> Shape<u32> {
        Shape::Split {
            axis,
            children: children
                .into_iter()
                .map(|(weight, shape)| Branch { weight, shape })
                .collect(),
        }
    }

    #[test]
    fn a_round_trip_keeps_tabs_sizes_and_focus() {
        let shape = split(
            Axis::Horizontal,
            vec![
                (1.0, group(&[1, 2], 1, false)),
                (
                    3.0,
                    split(
                        Axis::Vertical,
                        vec![(2.0, group(&[3], 0, true)), (1.0, group(&[4, 5], 0, false))],
                    ),
                ),
            ],
        );
        let groups = Groups::from_shape(shape.clone());
        assert_eq!(groups.shape(), shape);
        assert_eq!(groups.focused_group().tabs, [3]);
    }

    #[test]
    fn a_shape_survives_json() {
        let shape = split(
            Axis::Horizontal,
            vec![(1.0, group(&[1], 0, true)), (2.0, group(&[2], 0, false))],
        );
        let text = serde_json::to_string(&shape).expect("serializes");
        let back: Shape<u32> = serde_json::from_str(&text).expect("parses");
        assert_eq!(back, shape);
    }

    #[test]
    fn missing_fields_take_their_defaults() {
        let shape: Shape<u32> =
            serde_json::from_str(r#"{ "kind": "group", "tabs": [7, 8] }"#).expect("parses");
        assert_eq!(shape, group(&[7, 8], 0, false));
    }

    #[test]
    fn mistakes_are_mended() {
        let shape = split(
            Axis::Horizontal,
            vec![
                (f32::NAN, group(&[1], 9, false)),
                (-4.0, group(&[2], 0, false)),
                (1.0, split(Axis::Vertical, Vec::new())),
            ],
        );
        let groups = Groups::from_shape(shape);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups.focused(), groups.nth(0).expect("a group"));
        let Node::Split(root) = groups.root() else {
            panic!("two groups form a branch");
        };
        assert_eq!(root.fractions(), [0.5, 0.5]);
        assert_eq!(groups.focused_group().active, 0);
    }

    #[test]
    fn tab_groups_survive_a_round_trip_and_json() {
        let shape = with_tab_groups(
            group(&[1, 2, 3, 4], 0, true),
            vec![tab_group("api", 1, 2), tab_group("", 3, 1)],
        );
        let groups = Groups::from_shape(shape.clone());
        assert_eq!(groups.shape(), shape);
        let text = serde_json::to_string(&shape).expect("serializes");
        let back: Shape<u32> = serde_json::from_str(&text).expect("parses");
        assert_eq!(back, shape);
        assert_eq!(back.tab_groups()[0].len(), 2);
    }

    #[test]
    fn a_shape_without_tab_groups_writes_none() {
        let text = serde_json::to_string(&group(&[1], 0, true)).expect("serializes");
        assert!(!text.contains("tab_groups"), "{text}");
    }

    #[test]
    fn filtering_keeps_tab_groups_on_the_tabs_that_remain() {
        let shape = with_tab_groups(
            group(&[1, 2, 3, 4, 5], 0, true),
            vec![tab_group("a", 0, 2), tab_group("b", 2, 2)],
        );
        let kept = shape
            .filter_map(&mut |tab| (tab != 1 && tab != 3 && tab != 4).then_some(tab))
            .expect("tabs are left");
        let names: Vec<_> = kept.tab_groups()[0]
            .iter()
            .map(|shape| (shape.name.as_str(), shape.start, shape.len))
            .collect();
        // Tab 2 is all that is left of the first, and the second is gone.
        assert_eq!(names, [("a", 0, 1)]);
    }

    #[test]
    fn a_shape_without_groups_gives_one_empty_group() {
        let groups = Groups::<u32>::from_shape(split(Axis::Horizontal, Vec::new()));
        assert_eq!(groups.len(), 1);
        assert_eq!(groups.focused_group().tabs, Vec::<u32>::new());
    }

    #[test]
    fn nested_branches_of_one_axis_merge() {
        let shape = split(
            Axis::Horizontal,
            vec![
                (1.0, group(&[1], 0, false)),
                (
                    1.0,
                    split(
                        Axis::Horizontal,
                        vec![(1.0, group(&[2], 0, false)), (1.0, group(&[3], 0, false))],
                    ),
                ),
            ],
        );
        let groups = Groups::from_shape(shape);
        let Node::Split(root) = groups.root() else {
            panic!("a branch");
        };
        assert_eq!(root.children.len(), 3);
        assert_eq!(root.fractions(), [0.5, 0.25, 0.25]);
    }

    #[test]
    fn filtering_drops_tabs_and_empty_groups_and_follows_the_active_one() {
        let shape = split(
            Axis::Horizontal,
            vec![
                (1.0, group(&[1, 2, 3], 2, true)),
                (1.0, group(&[4], 0, false)),
                (1.0, group(&[5, 6], 1, false)),
            ],
        );
        let kept = shape
            .filter_map(&mut |tab| (tab != 1 && tab != 4 && tab != 6).then_some(tab * 10))
            .expect("tabs are left");
        let groups = kept.groups();
        assert_eq!(groups.len(), 2);
        assert_eq!(kept.showing(), Some(&30));
        assert_eq!(groups[0], (&[20, 30][..], 1));
        // The active tab went: the one that took its place shows.
        assert_eq!(groups[1], (&[50][..], 0));
    }

    #[test]
    fn filtering_everything_leaves_nothing() {
        let shape = group(&[1, 2], 0, true);
        assert!(shape.filter_map(&mut |_| None::<u32>).is_none());
    }

    #[test]
    fn a_skeleton_keeps_the_layout_and_loses_the_tabs() {
        let shape = split(
            Axis::Vertical,
            vec![(2.0, group(&[1], 0, true)), (1.0, group(&[2], 0, false))],
        );
        let groups = Groups::<u32>::from_shape(shape.skeleton());
        assert_eq!(groups.len(), 2);
        assert!(
            groups
                .ids()
                .iter()
                .all(|id| groups.get(*id).is_some_and(|g| g.tabs.is_empty()))
        );
        assert_eq!(groups.focused(), groups.nth(0).expect("a group"));
        let mut groups = groups;
        let first = groups.nth(0).expect("a group");
        assert!(groups.split(first, Side::Right).is_some());
    }

    #[test]
    fn stale_tab_group_spans_are_repaired_when_a_shape_is_loaded() {
        let shape = with_tab_groups(
            group(&[1, 2, 3, 4], 0, true),
            vec![
                tab_group("empty", 0, 0),
                tab_group("a", 0, 2),
                tab_group("overlap", 1, 2),
                tab_group("past the end", 3, 9),
                tab_group("gone", 7, 2),
            ],
        );
        let groups = Groups::from_shape(shape);
        let found: Vec<_> = groups
            .focused_group()
            .tab_groups
            .shapes()
            .into_iter()
            .map(|shape| (shape.name, shape.start, shape.len))
            .collect();
        assert_eq!(
            found,
            [
                ("a".to_owned(), 0, 2),
                ("overlap".to_owned(), 2, 1),
                ("past the end".to_owned(), 3, 1)
            ]
        );
    }

    #[test]
    fn the_tab_showing_is_not_hidden_by_a_loaded_collapsed_tab_group() {
        let mut collapsed = tab_group("a", 1, 2);
        collapsed.collapsed = true;
        let groups = Groups::from_shape(with_tab_groups(
            group(&[1, 2, 3, 4], 2, true),
            vec![collapsed],
        ));
        let group = groups.focused_group();
        assert_eq!(group.active_tab(), Some(&3));
        assert!(!group.tab_groups.hidden(group.active));
    }

    #[test]
    fn a_shape_with_tab_groups_over_no_tabs_loads_with_none() {
        let groups = Groups::<u32>::from_shape(with_tab_groups(
            group(&[], 3, true),
            vec![tab_group("a", 0, 2)],
        ));
        assert!(groups.focused_group().tab_groups.is_empty());
        assert_eq!(groups.focused_group().active, 0);
    }
}
