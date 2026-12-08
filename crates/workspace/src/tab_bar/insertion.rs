//! Where a dragged tab or tab group would land in a strip, and how fast the
//! strip scrolls to bring more of it under the pointer.
//!
//! All of it is arithmetic on the positions of what the strip draws, so it
//! is exact and testable without a window. Positions are in pixels along the
//! strip, all measured from the same point: the strip of tabs runs left to
//! right and the list of tabs down the side runs top to bottom, and the
//! arithmetic does not tell them apart.

use std::ops::Range;

use super::wrap;
use crate::group::{TabGroupId, landing};

/// How near an end of the strip the pointer must be for it to scroll.
const EDGE: f32 = 56.0;

/// The speed the strip scrolls at, in pixels a second, with the pointer on
/// its very edge or past it.
const TOP_SPEED: f32 = 900.0;

/// One thing a strip draws, and where.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Item {
    pub start: f32,
    pub end: f32,
    pub kind: Kind,
}

/// What an [`Item`] is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kind {
    /// The tab at this position, and the tab group it is in.
    Tab {
        index: usize,
        group: Option<TabGroupId>,
    },
    /// The label of a tab group, over the positions of its tabs.
    Label {
        group: TabGroupId,
        tabs: Range<usize>,
    },
    /// The line break that starts a row of a strip that wraps. It takes no room, and is
    /// nowhere to drop.
    Break,
}

impl Kind {
    /// The tab group the item belongs to.
    fn group(&self) -> Option<TabGroupId> {
        match self {
            Self::Tab { group, .. } => *group,
            Self::Label { group, .. } => Some(*group),
            Self::Break => None,
        }
    }

    /// The position of the tab at the item, or of the first one it heads.
    fn index(&self) -> usize {
        match self {
            Self::Tab { index, .. } => *index,
            Self::Label { tabs, .. } => tabs.start,
            Self::Break => 0,
        }
    }
}

/// What is being dragged over a strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dragged {
    /// A tab, with its position and tab group when it comes from this strip
    /// alone: tabs from another strip, or carried with others, always land.
    /// A pinned one lands among the pinned tabs and no other does.
    Tab {
        from: Option<(usize, Option<TabGroupId>)>,
        pinned: bool,
    },
    /// A whole tab group, over the positions `first` to `end` of this strip
    /// when it comes from it, else from another strip, where it always lands.
    Group { from: Option<(usize, usize)> },
}

/// The gap a drop would put the dragged item in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Insertion {
    /// The tab the item would go before: the number of tabs for the end.
    pub index: usize,
    /// The tab group it would be in, if any.
    pub join: Option<TabGroupId>,
    /// Where the gap is along the strip.
    pub x: f32,
}

/// The gap at pointer position `x` for a tab, among `items` in strip order
/// with `count` tabs in all. The pointer picks the gap by the middle of each
/// item: left of it is before the item. Where a tab group ends, its right
/// half joins the group and the next item's left half leaves it.
pub(crate) fn tab_insertion(items: &[Item], count: usize, x: f32) -> Insertion {
    let at = items.partition_point(|item| f32::midpoint(item.start, item.end) <= x);
    let before = at.checked_sub(1).map(|place| &items[place]);
    let after = items.get(at);
    let next_group = after.and_then(|item| match item.kind {
        Kind::Tab { group, .. } => group,
        Kind::Label { .. } | Kind::Break => None,
    });
    let join = match (before.and_then(|item| item.kind.group()), next_group) {
        (Some(inside), Some(next)) if inside == next => Some(inside),
        (Some(inside), _) => before.and_then(|item| (x < item.end).then_some(inside)),
        (None, _) => None,
    };
    Insertion {
        index: after.map_or(count, |item| item.kind.index()),
        join,
        x: gap_x(before, after, x),
    }
}

/// The gap at `x` for `dragged`.
pub(crate) fn insertion_for(dragged: Dragged, items: &[Item], count: usize, x: f32) -> Insertion {
    match dragged {
        Dragged::Tab { .. } => tab_insertion(items, count, x),
        Dragged::Group { .. } => group_insertion(items, count, x),
    }
}

/// `insertion` moved to the boundary after the first `pinned` tabs when it is on the wrong side of
/// it for `dragged`: a pinned tab stays among the pinned ones, and nothing else lands among
/// them. A drop among the pinned tabs joins no tab group.
pub(crate) fn keep_pinned_apart(
    insertion: Insertion,
    dragged: Dragged,
    items: &[Item],
    pinned: usize,
) -> Insertion {
    let among = matches!(dragged, Dragged::Tab { pinned: true, .. });
    let wrong_side = if among {
        insertion.index > pinned
    } else {
        insertion.index < pinned
    };
    let boundary = pinned
        .checked_sub(1)
        .and_then(|last| {
            items
                .iter()
                .find(|item| matches!(item.kind, Kind::Tab { index, .. } if index == last))
        })
        .map(|item| item.end);
    match boundary {
        Some(x) if wrong_side => Insertion {
            index: pinned,
            join: None,
            x,
        },
        Some(_) if among => Insertion {
            join: None,
            ..insertion
        },
        _ => insertion,
    }
}

/// The gap at `x` for a tab group: between tabs and whole tab groups, never
/// inside another group, so a group that is dropped on one goes to its
/// nearer end.
fn group_insertion(items: &[Item], count: usize, x: f32) -> Insertion {
    let mut units: Vec<Item> = Vec::with_capacity(items.len());
    for item in items {
        match (&item.kind, units.last_mut()) {
            (Kind::Tab { group: Some(_), .. }, Some(unit)) => unit.end = item.end,
            _ => units.push(item.clone()),
        }
    }
    let at = units.partition_point(|unit| f32::midpoint(unit.start, unit.end) <= x);
    let before = at.checked_sub(1).map(|place| &units[place]);
    let after = units.get(at);
    Insertion {
        index: after.map_or(count, |unit| unit.kind.index()),
        join: None,
        x: gap_x(before, after, x),
    }
}

/// Where the gap between two neighbors is: after the one before it, or before the one after it
/// when the two are in different rows and the pointer `x` is in the row of the second, so that
/// the gap shows where the pointer is.
fn gap_x(before: Option<&Item>, after: Option<&Item>, x: f32) -> f32 {
    match (before, after) {
        (Some(before), Some(after))
            if wrap::split(before.end).0 != wrap::split(after.start).0
                && wrap::split(x).0 == wrap::split(after.start).0 =>
        {
            after.start
        }
        (Some(before), _) => before.end,
        (None, Some(after)) => after.start,
        (None, None) => 0.0,
    }
}

/// Whether dropping `dragged` at `insertion` would change nothing.
pub(crate) fn changes_nothing(dragged: Dragged, insertion: &Insertion) -> bool {
    match dragged {
        Dragged::Tab {
            from: Some((from, group)),
            ..
        } => landing(from, insertion.index) == from && insertion.join == group,
        Dragged::Tab { from: None, .. } | Dragged::Group { from: None } => false,
        Dragged::Group {
            from: Some((first, end)),
        } => (first..=end).contains(&insertion.index),
    }
}

/// How fast a strip spanning `left` to `right` scrolls with the pointer at
/// `x`, in pixels a second: negative toward its start, positive toward its
/// end, and zero away from both ends. It eases in, so a pointer just
/// touching the zone barely moves the strip.
pub(crate) fn auto_scroll(x: f32, left: f32, right: f32) -> f32 {
    let zone = EDGE.min((right - left) / 3.0);
    if zone <= 0.0 {
        return 0.0;
    }
    let depth = |distance: f32| (distance / zone).clamp(0.0, 1.0).powi(2);
    (depth(x - (right - zone)) - depth(left + zone - x)) * TOP_SPEED
}

/// The scroll offset after `seconds` at `speed`, kept within `0` and
/// `-max`: offsets are negative as content moves left.
pub(crate) fn scrolled(offset: f32, speed: f32, seconds: f32, max: f32) -> f32 {
    (offset - speed * seconds).clamp(-max.max(0.0), 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::TabGroups;

    /// Ids for groups numbered from one, made the way the model makes them.
    fn ids() -> (TabGroupId, TabGroupId) {
        let mut groups = TabGroups::default();
        for at in 0..2 {
            groups.insert_slot(at, None);
        }
        let (first, _) = groups.group_tabs(&[0], None).expect("grouped");
        let (second, _) = groups.group_tabs(&[1], None).expect("grouped");
        (first, second)
    }

    fn tab(index: usize, left: f32, group: Option<TabGroupId>) -> Item {
        Item {
            start: left,
            end: left + 100.0,
            kind: Kind::Tab { index, group },
        }
    }

    fn label(group: TabGroupId, tabs: Range<usize>, left: f32) -> Item {
        Item {
            start: left,
            end: left + 40.0,
            kind: Kind::Label { group, tabs },
        }
    }

    /// Three plain tabs: 0..100, 100..200, 200..300.
    fn plain() -> Vec<Item> {
        vec![tab(0, 0.0, None), tab(1, 100.0, None), tab(2, 200.0, None)]
    }

    #[test]
    fn the_gap_is_before_the_tab_whose_middle_is_right_of_the_pointer() {
        let items = plain();
        let at = |x| tab_insertion(&items, 3, x);
        assert_eq!((at(10.0).index, at(10.0).x), (0, 0.0));
        assert_eq!((at(49.0).index, at(49.0).x), (0, 0.0));
        assert_eq!((at(51.0).index, at(51.0).x), (1, 100.0));
        assert_eq!((at(149.0).index, at(149.0).x), (1, 100.0));
        assert_eq!((at(151.0).index, at(151.0).x), (2, 200.0));
        assert_eq!((at(280.0).index, at(280.0).x), (3, 300.0));
        assert_eq!(at(900.0).index, 3);
        assert_eq!(at(-30.0).index, 0);
    }

    #[test]
    fn rows_of_tabs_are_one_run_and_the_gap_shows_in_the_row_of_the_pointer() {
        // Two tabs in the first row, two in the second.
        let row = |index, row, left| Item {
            start: wrap::along(row, left),
            end: wrap::along(row, left + 100.0),
            kind: Kind::Tab { index, group: None },
        };
        let items = [
            row(0, 0, 0.0),
            row(1, 0, 100.0),
            row(2, 1, 0.0),
            row(3, 1, 100.0),
        ];
        let at = |row, x| tab_insertion(&items, 4, wrap::along(row, x));
        // Within a row it is as in a strip of one.
        assert_eq!(at(0, 30.0).index, 0);
        assert_eq!(at(1, 140.0).index, 3);
        // Past the end of the first row the gap is at its end, from the second row's start it is
        // there: the same place in the run, shown where the pointer is.
        let end_of_first = at(0, 190.0);
        let start_of_second = at(1, 20.0);
        assert_eq!(end_of_first.index, 2);
        assert_eq!(start_of_second.index, 2);
        assert_eq!(wrap::split(end_of_first.x), (0, 200.0));
        assert_eq!(wrap::split(start_of_second.x), (1, 0.0));
        // The end of the last row is the end of the run.
        let end = at(1, 900.0);
        assert_eq!((end.index, wrap::split(end.x)), (4, (1, 200.0)));
        // A pointer above the strip is over the first row, and below it the last.
        assert_eq!(at(0, -5.0).index, 0);
    }

    #[test]
    fn an_empty_strip_takes_a_tab_at_the_start() {
        let at = tab_insertion(&[], 0, 40.0);
        assert_eq!((at.index, at.join, at.x), (0, None, 0.0));
    }

    #[test]
    fn plain_tabs_never_join_a_group() {
        for x in [0.0, 120.0, 260.0, 500.0] {
            assert_eq!(tab_insertion(&plain(), 3, x).join, None);
        }
    }

    /// A tab, the group `a` of two tabs with its label, then a tab:
    /// tab 0 at 0, label at 100, tabs 1 and 2 at 140 and 240, tab 3 at 340.
    fn grouped(a: TabGroupId) -> Vec<Item> {
        vec![
            tab(0, 0.0, None),
            label(a, 1..3, 100.0),
            tab(1, 140.0, Some(a)),
            tab(2, 240.0, Some(a)),
            tab(3, 340.0, None),
        ]
    }

    #[test]
    fn between_the_tabs_of_a_group_joins_it() {
        let (a, _) = ids();
        let items = grouped(a);
        let between = tab_insertion(&items, 4, 235.0);
        assert_eq!((between.index, between.join), (2, Some(a)));
        // Between the label and the first tab is inside as well.
        let first = tab_insertion(&items, 4, 150.0);
        assert_eq!((first.index, first.join, first.x), (1, Some(a), 140.0));
        let after_label = tab_insertion(&items, 4, 125.0);
        assert_eq!((after_label.index, after_label.join), (1, Some(a)));
    }

    #[test]
    fn before_the_label_is_outside_the_group() {
        let (a, _) = ids();
        let before = tab_insertion(&grouped(a), 4, 110.0);
        assert_eq!((before.index, before.join, before.x), (1, None, 100.0));
    }

    #[test]
    fn at_the_end_of_a_group_the_last_tab_joins_and_the_next_leaves() {
        let (a, _) = ids();
        let items = grouped(a);
        let joins = tab_insertion(&items, 4, 300.0);
        assert_eq!((joins.index, joins.join, joins.x), (3, Some(a), 340.0));
        let leaves = tab_insertion(&items, 4, 360.0);
        assert_eq!((leaves.index, leaves.join, leaves.x), (3, None, 340.0));
    }

    #[test]
    fn the_end_of_the_strip_is_outside_unless_over_the_last_tab_of_a_group() {
        let (a, _) = ids();
        let items = vec![
            tab(0, 0.0, None),
            label(a, 1..2, 100.0),
            tab(1, 140.0, Some(a)),
        ];
        assert_eq!(tab_insertion(&items, 2, 200.0).join, Some(a));
        assert_eq!(tab_insertion(&items, 2, 600.0).join, None);
    }

    #[test]
    fn a_collapsed_group_is_joined_from_the_right_half_of_its_label() {
        let (a, _) = ids();
        let items = vec![label(a, 0..3, 0.0), tab(3, 40.0, None)];
        let right = tab_insertion(&items, 4, 30.0);
        assert_eq!((right.index, right.join), (3, Some(a)));
        let left = tab_insertion(&items, 4, 10.0);
        assert_eq!((left.index, left.join), (0, None));
    }

    #[test]
    fn a_group_moves_between_whole_groups_and_tabs() {
        let (a, b) = ids();
        let items = vec![
            tab(0, 0.0, None),
            label(a, 1..3, 100.0),
            tab(1, 140.0, Some(a)),
            tab(2, 240.0, Some(a)),
            label(b, 3..4, 340.0),
            tab(3, 380.0, Some(b)),
        ];
        // Over the first group's tabs, the nearer side of the whole group.
        let group = Dragged::Group { from: None };
        let over_start = insertion_for(group, &items, 4, 150.0);
        assert_eq!(
            (over_start.index, over_start.join, over_start.x),
            (1, None, 100.0)
        );
        let over_end = insertion_for(group, &items, 4, 300.0);
        assert_eq!((over_end.index, over_end.x), (3, 340.0));
        let end = insertion_for(group, &items, 4, 900.0);
        assert_eq!((end.index, end.x), (4, 480.0));
    }

    #[test]
    fn dropping_a_tab_where_it_is_changes_nothing() {
        let (a, _) = ids();
        let at = |index, join| Insertion {
            index,
            join,
            x: 0.0,
        };
        let from = |position, group| Dragged::Tab {
            pinned: false,
            from: Some((position, group)),
        };
        assert!(changes_nothing(from(2, None), &at(2, None)));
        assert!(changes_nothing(from(2, None), &at(3, None)));
        assert!(!changes_nothing(from(2, None), &at(1, None)));
        assert!(!changes_nothing(from(2, None), &at(4, None)));
        // Joining or leaving a group in place is a change.
        assert!(!changes_nothing(from(2, None), &at(2, Some(a))));
        assert!(!changes_nothing(from(2, Some(a)), &at(3, None)));
        assert!(changes_nothing(from(2, Some(a)), &at(3, Some(a))));
        // A tab from another strip always lands.
        assert!(!changes_nothing(
            Dragged::Tab {
                from: None,
                pinned: false
            },
            &at(2, None)
        ));
    }

    #[test]
    fn dropping_a_group_beside_itself_changes_nothing() {
        let at = |index| Insertion {
            index,
            join: None,
            x: 0.0,
        };
        let group = Dragged::Group { from: Some((2, 4)) };
        for index in 2..=4 {
            assert!(changes_nothing(group, &at(index)));
        }
        assert!(!changes_nothing(group, &at(1)));
        assert!(!changes_nothing(group, &at(5)));
        // A group from another strip always lands.
        assert!(!changes_nothing(Dragged::Group { from: None }, &at(3)));
    }

    #[test]
    fn the_strip_scrolls_only_near_its_ends() {
        assert_eq!(auto_scroll(300.0, 0.0, 600.0), 0.0);
        assert_eq!(auto_scroll(100.0, 0.0, 600.0), 0.0);
        assert!(auto_scroll(30.0, 0.0, 600.0) < 0.0);
        assert!(auto_scroll(570.0, 0.0, 600.0) > 0.0);
    }

    #[test]
    fn scrolling_speeds_up_toward_the_edge_and_tops_out() {
        let slow = auto_scroll(40.0, 0.0, 600.0);
        let fast = auto_scroll(10.0, 0.0, 600.0);
        assert!(fast < slow && slow < 0.0);
        assert_eq!(auto_scroll(0.0, 0.0, 600.0), -TOP_SPEED);
        assert_eq!(auto_scroll(-80.0, 0.0, 600.0), -TOP_SPEED);
        assert_eq!(auto_scroll(680.0, 0.0, 600.0), TOP_SPEED);
    }

    #[test]
    fn a_short_strip_still_has_a_middle() {
        // The zone is a third of the strip at most.
        assert_eq!(auto_scroll(50.0, 0.0, 100.0), 0.0);
        assert_eq!(auto_scroll(5.0, 10.0, 10.0), 0.0);
    }

    #[test]
    fn scrolling_stops_at_the_ends_of_the_content() {
        assert_eq!(scrolled(0.0, -100.0, 0.5, 300.0), 0.0);
        assert_eq!(scrolled(-290.0, 100.0, 0.5, 300.0), -300.0);
        assert_eq!(scrolled(-100.0, 100.0, 0.5, 300.0), -150.0);
        assert_eq!(scrolled(-100.0, -100.0, 0.5, 300.0), -50.0);
        assert_eq!(scrolled(-5.0, 100.0, 0.5, -3.0), 0.0);
    }

    fn at(index: usize, x: f32) -> Insertion {
        Insertion {
            index,
            join: None,
            x,
        }
    }

    const PIN: Dragged = Dragged::Tab {
        from: None,
        pinned: true,
    };
    const LOOSE: Dragged = Dragged::Tab {
        from: None,
        pinned: false,
    };

    #[test]
    fn a_pinned_tab_cannot_be_dropped_after_the_pinned_ones() {
        // Two pinned tabs of three: the boundary is where the second ends.
        let moved = keep_pinned_apart(at(3, 300.0), PIN, &plain(), 2);
        assert_eq!((moved.index, moved.x), (2, 200.0));
        let kept = keep_pinned_apart(at(1, 100.0), PIN, &plain(), 2);
        assert_eq!((kept.index, kept.x), (1, 100.0));
        let edge = keep_pinned_apart(at(2, 200.0), PIN, &plain(), 2);
        assert_eq!((edge.index, edge.x), (2, 200.0));
    }

    #[test]
    fn an_ordinary_tab_cannot_be_dropped_among_the_pinned_ones() {
        let moved = keep_pinned_apart(at(0, 0.0), LOOSE, &plain(), 2);
        assert_eq!((moved.index, moved.x), (2, 200.0));
        let moved = keep_pinned_apart(at(1, 100.0), LOOSE, &plain(), 2);
        assert_eq!(moved.index, 2);
        let kept = keep_pinned_apart(at(3, 300.0), LOOSE, &plain(), 2);
        assert_eq!(kept.index, 3);
    }

    #[test]
    fn with_no_pinned_tabs_nothing_moves() {
        let kept = keep_pinned_apart(at(0, 0.0), LOOSE, &plain(), 0);
        assert_eq!((kept.index, kept.x), (0, 0.0));
        let kept = keep_pinned_apart(at(3, 300.0), PIN, &plain(), 0);
        assert_eq!(kept.index, 3);
    }

    #[test]
    fn a_drop_among_the_pinned_tabs_joins_no_tab_group() {
        let (group, _) = ids();
        let joining = Insertion {
            index: 1,
            join: Some(group),
            x: 100.0,
        };
        assert_eq!(keep_pinned_apart(joining, PIN, &plain(), 2).join, None);
        // After the pinned tabs the drop is as it was.
        let after = Insertion {
            index: 3,
            join: Some(group),
            x: 300.0,
        };
        assert_eq!(
            keep_pinned_apart(after, LOOSE, &plain(), 2).join,
            Some(group)
        );
    }
}
