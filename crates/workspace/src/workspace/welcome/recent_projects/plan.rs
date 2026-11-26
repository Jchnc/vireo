//! What the list of recent projects shows and in which order, apart from how it is drawn: the
//! project opened last leads, the pinned ones stay in view under it and the rest wait in a
//! section that is folded away until it is asked for. The keyboard walks the same stops that
//! are on screen.

use crate::workspace::recent::Folder;

/// Where the keyboard can be: on a project of the list, or on the header of the folded section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum Stop {
    /// The project at this position of the recent list.
    Project(usize),
    /// The header that opens and closes the section of the older projects.
    More,
}

/// Where the keyboard goes from a stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum Move {
    Next,
    Previous,
    First,
    Last,
}

/// How the recent list is divided; every position is one in the list it was made from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::workspace) struct Plan {
    /// The project opened last, which is shown larger than the others.
    pub lead: Option<usize>,
    /// The other pinned projects, in the order of the list: they stay in view, folded or not.
    pub pinned: Vec<usize>,
    /// The projects that are neither, newest first, behind the folded section.
    pub older: Vec<usize>,
}

impl Plan {
    /// Divides `folders`, which are listed pinned ones first and each group newest first.
    pub(in crate::workspace) fn of(folders: &[Folder]) -> Self {
        // The newest opening wins, whether pinned or not; an opening that is not known, as
        // an older version left it, counts as the oldest, and the earlier of equals leads.
        let lead = (0..folders.len()).reduce(|best, at| {
            if folders[at].opened > folders[best].opened {
                at
            } else {
                best
            }
        });
        let (pinned, older) = (0..folders.len())
            .filter(|at| Some(*at) != lead)
            .partition(|at| folders[*at].pinned);
        Self {
            lead,
            pinned,
            older,
        }
    }

    /// Whether there is a section to fold: some projects are neither the lead nor pinned.
    pub(in crate::workspace) fn has_more(&self) -> bool {
        !self.older.is_empty()
    }

    /// The projects that are always drawn, in the order they are drawn.
    pub(in crate::workspace) fn shown(&self) -> impl Iterator<Item = usize> + '_ {
        self.lead.into_iter().chain(self.pinned.iter().copied())
    }

    /// Every place the keyboard can stop, top to bottom, with the older projects among them
    /// only when `open`.
    pub(in crate::workspace) fn stops(&self, open: bool) -> Vec<Stop> {
        let mut stops: Vec<Stop> = self.shown().map(Stop::Project).collect();
        if self.has_more() {
            stops.push(Stop::More);
            if open {
                stops.extend(self.older.iter().copied().map(Stop::Project));
            }
        }
        stops
    }
}

/// The stop `to` leads to from `current`, which holds still at either end of `stops`. With no
/// stop to start from, `Next` goes to the first and `Previous` to the last.
pub(in crate::workspace) fn step(stops: &[Stop], current: Option<Stop>, to: Move) -> Option<Stop> {
    let last = stops.len().checked_sub(1)?;
    let at = current.and_then(|stop| stops.iter().position(|other| *other == stop));
    let index = match to {
        Move::First => 0,
        Move::Last => last,
        Move::Next => at.map_or(0, |at| (at + 1).min(last)),
        Move::Previous => at.map_or(last, |at| at.saturating_sub(1)),
    };
    Some(stops[index])
}

/// The text of the header of the folded section.
pub(in crate::workspace) fn more_label(count: usize) -> String {
    format!("More recent ({count})")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn folder(name: &str, opened: Option<u64>, pinned: bool) -> Folder {
        Folder {
            path: PathBuf::from(name),
            opened,
            pinned,
            ..Folder::default()
        }
    }

    /// A list as the recent list keeps it: pinned first, then by age.
    fn list(entries: &[(&str, u64, bool)]) -> Vec<Folder> {
        entries
            .iter()
            .map(|(name, opened, pinned)| folder(name, Some(*opened), *pinned))
            .collect()
    }

    #[test]
    fn the_project_opened_last_leads_and_the_rest_wait_behind_it() {
        let plan = Plan::of(&list(&[("a", 9, false), ("b", 5, false), ("c", 1, false)]));
        assert_eq!(plan.lead, Some(0));
        assert_eq!(plan.pinned, Vec::<usize>::new());
        assert_eq!(plan.older, [1, 2]);
        assert!(plan.has_more());
    }

    #[test]
    fn a_pinned_project_stays_in_view_whatever_its_age() {
        let plan = Plan::of(&list(&[
            ("old", 1, true),
            ("new", 9, false),
            ("mid", 5, false),
        ]));
        // The newest opening leads even though the pinned one is first in the list.
        assert_eq!(plan.lead, Some(1));
        assert_eq!(plan.pinned, [0]);
        assert_eq!(plan.older, [2]);
        assert_eq!(plan.shown().collect::<Vec<_>>(), [1, 0]);
    }

    #[test]
    fn a_pinned_project_can_lead() {
        let plan = Plan::of(&list(&[("a", 9, true), ("b", 5, true), ("c", 1, false)]));
        assert_eq!(plan.lead, Some(0));
        assert_eq!(plan.pinned, [1]);
        assert_eq!(plan.older, [2]);
    }

    #[test]
    fn projects_without_a_time_count_as_the_oldest_and_the_first_leads_among_equals() {
        let folders = vec![
            folder("a", None, false),
            folder("b", None, false),
            folder("c", Some(3), false),
        ];
        assert_eq!(Plan::of(&folders).lead, Some(2));
        assert_eq!(Plan::of(&folders[..2]).lead, Some(0));
        let tied = list(&[("a", 4, false), ("b", 4, false)]);
        assert_eq!(Plan::of(&tied).lead, Some(0));
    }

    #[test]
    fn a_short_list_has_nothing_to_fold() {
        assert_eq!(Plan::of(&[]), Plan::default());
        let one = Plan::of(&list(&[("a", 1, false)]));
        assert_eq!((one.lead, one.has_more()), (Some(0), false));
        let pinned = Plan::of(&list(&[("a", 2, true), ("b", 1, true)]));
        assert!(!pinned.has_more());
        assert_eq!(pinned.stops(true), [Stop::Project(0), Stop::Project(1)]);
    }

    #[test]
    fn the_folded_section_hides_its_projects_from_the_keyboard() {
        let plan = Plan::of(&list(&[("a", 9, true), ("b", 5, false), ("c", 1, false)]));
        let shut = [Stop::Project(0), Stop::More];
        assert_eq!(plan.stops(false), shut);
        let open = [
            Stop::Project(0),
            Stop::More,
            Stop::Project(1),
            Stop::Project(2),
        ];
        assert_eq!(plan.stops(true), open);
    }

    #[test]
    fn the_keyboard_walks_the_stops_and_holds_at_the_ends() {
        let stops = [Stop::Project(3), Stop::Project(0), Stop::More];
        let go = |from, to| step(&stops, from, to);
        assert_eq!(go(None, Move::Next), Some(Stop::Project(3)));
        assert_eq!(go(None, Move::Previous), Some(Stop::More));
        assert_eq!(
            go(Some(Stop::Project(3)), Move::Next),
            Some(Stop::Project(0))
        );
        assert_eq!(go(Some(Stop::More), Move::Next), Some(Stop::More));
        assert_eq!(
            go(Some(Stop::Project(3)), Move::Previous),
            Some(Stop::Project(3))
        );
        assert_eq!(go(Some(Stop::More), Move::First), Some(Stop::Project(3)));
        assert_eq!(go(Some(Stop::Project(3)), Move::Last), Some(Stop::More));
        assert_eq!(step(&[], None, Move::Next), None);
    }

    #[test]
    fn a_stop_that_is_no_longer_there_is_started_from_afresh() {
        // The section was folded while the keyboard was on one of its projects.
        let stops = [Stop::Project(0), Stop::More];
        assert_eq!(
            step(&stops, Some(Stop::Project(2)), Move::Next),
            Some(Stop::Project(0))
        );
        assert_eq!(
            step(&stops, Some(Stop::Project(2)), Move::Previous),
            Some(Stop::More)
        );
    }

    #[test]
    fn the_header_counts_the_projects_it_folds() {
        assert_eq!(more_label(1), "More recent (1)");
        assert_eq!(more_label(7), "More recent (7)");
    }
}
