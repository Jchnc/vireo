//! Where the user has been in the window, for Back and Forward.
//!
//! The history is a list of places with the one the user is at marked, as in a browser: moving
//! to a new place cuts what lay ahead, and Back and Forward move the mark. A place is a file with
//! the line of the cursor, a comparison, or the Commits tab with its selected commit, so that going
//! back from a commit's diff lands on the commit, in the list where it was left.
//!
//! The model knows nothing of the window: [`crate::workspace`] says where the user is after
//! each change, and the history decides whether that is a new place or the same one moved a little.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vireo_git::FileCommit;

use crate::diff_view::{DiffBase, DiffTarget};
use crate::view_state::{CommitPlace, same_path};

/// How far the cursor of a file may move, in lines, before it counts as another place. Smaller
/// moves, such as a few lines down with the arrow keys, only move the place the user is at.
pub(crate) const NEAR_LINES: u32 = 10;

/// How many places are kept; the oldest give way.
pub(crate) const MAX_PLACES: usize = 100;

/// How many folders keep their history between runs; the least recently used go first.
pub(crate) const MAX_FOLDERS: usize = 30;

/// The comparison of a file that can be shown again.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DiffSpot {
    pub path: PathBuf,
    pub sides: (DiffBase, DiffTarget),
    /// The commit that is compared, for the sides that are about one.
    pub revision: Option<FileCommit>,
}

/// A place in the window that Back and Forward lead to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Location {
    /// A file, at a 0-based line and character column.
    File {
        path: PathBuf,
        line: u32,
        column: u32,
    },
    /// The changes of a file side by side.
    Diff(DiffSpot),
    /// The Commits tab: the commit that was selected, how far the list was scrolled and what
    /// the filter box said.
    Commits { place: CommitPlace, filter: String },
}

impl Location {
    /// Whether `other` is this place moved a little, so that the two are one entry of the history.
    pub(crate) fn is_near(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::File { path, line, .. },
                Self::File {
                    path: other_path,
                    line: other_line,
                    ..
                },
            ) => path == other_path && line.abs_diff(*other_line) <= NEAR_LINES,
            (Self::Diff(spot), Self::Diff(other)) => {
                spot.path == other.path
                    && spot.sides == other.sides
                    && spot.revision.as_ref().map(|commit| &commit.id)
                        == other.revision.as_ref().map(|commit| &commit.id)
            }
            // However the list was scrolled and whichever commit it has selected, it is the
            // one tab.
            (Self::Commits { .. }, Self::Commits { .. }) => true,
            _ => false,
        }
    }

    /// What names the place in a list of places: `main.rs:42`, `main.rs · e61962f` for a
    /// comparison, `Commit e61962f` for the Commits tab.
    pub(crate) fn label(&self) -> String {
        match self {
            Self::File { path, line, .. } => format!("{}:{}", name_of(path), line + 1),
            Self::Diff(spot) => match &spot.revision {
                Some(commit) => format!("{} \u{b7} {}", name_of(&spot.path), commit.short_id),
                None => format!("{} \u{b7} changes", name_of(&spot.path)),
            },
            Self::Commits { place, .. } => match &place.selected {
                Some(id) => format!("Commit {}", short(id)),
                None => "Commits".to_owned(),
            },
        }
    }
}

/// The name of the file at `path`.
fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The first characters of a commit id, as git abbreviates it.
fn short(id: &str) -> &str {
    id.char_indices().nth(7).map_or(id, |(end, _)| &id[..end])
}

/// The places the user has been, and the one the user is at.
#[derive(Debug, Default)]
pub(crate) struct NavHistory {
    places: Vec<Location>,
    /// Which place the user is at, when there are any.
    at: usize,
}

impl NavHistory {
    /// The place the user is at.
    #[cfg(test)]
    pub(crate) fn current(&self) -> Option<&Location> {
        self.places.get(self.at)
    }

    /// The place the user is at, to bring it up to date.
    pub(crate) fn current_mut(&mut self) -> Option<&mut Location> {
        self.places.get_mut(self.at)
    }

    /// Notes that the user is `here` now. A place near the current one moves it, anything else
    /// is a new place after it, and what lay ahead is forgotten. Returns whether it is new.
    pub(crate) fn visit(&mut self, here: Location) -> bool {
        match self.places.get_mut(self.at) {
            None => self.places.push(here),
            Some(current) if current.is_near(&here) => {
                *current = here;
                return false;
            }
            Some(_) => {
                self.places.truncate(self.at + 1);
                self.places.push(here);
                self.at += 1;
            }
        }
        if self.places.len() > MAX_PLACES {
            let surplus = self.places.len() - MAX_PLACES;
            self.places.drain(..surplus);
            self.at = self.places.len() - 1;
        }
        true
    }

    /// Notes that the user is `here`, where Back or Forward led, however far that is from the
    /// place they meant to lead to: nothing is cut and nothing is added.
    pub(crate) fn settle(&mut self, here: Location) {
        match self.places.get_mut(self.at) {
            Some(current) => *current = here,
            None => self.places.push(here),
        }
    }

    /// The history of `folder` as it is written, when there is anything to write. The mark stays
    /// on the place the user is at, or the one before it when that is a comparison.
    fn saved(&self, folder: &str) -> Option<FolderHistory> {
        let mut places = Vec::new();
        let mut at = 0;
        for (index, place) in self.places.iter().enumerate() {
            let Some(saved) = SavedPlace::of(place) else {
                continue;
            };
            if index <= self.at {
                at = places.len();
            }
            places.push(saved);
        }
        (!places.is_empty()).then(|| FolderHistory {
            folder: folder.to_owned(),
            at,
            places,
        })
    }

    pub(crate) fn can_go_back(&self) -> bool {
        self.at > 0
    }

    pub(crate) fn can_go_forward(&self) -> bool {
        self.at + 1 < self.places.len()
    }

    /// The places before the current one, the one just before first, with where each is for
    /// [`Self::go_to`].
    pub(crate) fn behind(&self) -> impl Iterator<Item = (usize, &Location)> {
        self.places[..self.at.min(self.places.len())]
            .iter()
            .enumerate()
            .rev()
    }

    /// The places after the current one, the one just after first.
    pub(crate) fn ahead(&self) -> impl Iterator<Item = (usize, &Location)> {
        let start = (self.at + 1).min(self.places.len());
        self.places[start..]
            .iter()
            .enumerate()
            .map(move |(offset, place)| (start + offset, place))
    }

    /// Moves to the place before or after the current one that is `usable`, and returns it.
    /// Places that are not, such as files that are gone, are dropped on the way.
    ///
    /// `anchored` is whether the user is at the current place. When the window shows nothing the
    /// history keeps, as with the settings open, going back leads to the current place itself.
    pub(crate) fn step(
        &mut self,
        forward: bool,
        anchored: bool,
        usable: impl Fn(&Location) -> bool,
    ) -> Option<Location> {
        if !forward && !anchored {
            return self.go_to(self.at, usable);
        }
        loop {
            let next = if forward {
                self.at + 1
            } else {
                self.at.checked_sub(1)?
            };
            if next >= self.places.len() {
                return None;
            }
            if usable(&self.places[next]) {
                self.at = next;
                return Some(self.places[next].clone());
            }
            self.places.remove(next);
            if !forward {
                self.at -= 1;
            }
        }
    }

    /// Moves to the place at `index`, from a list of places, when it is `usable`. One that is not
    /// is dropped.
    pub(crate) fn go_to(
        &mut self,
        index: usize,
        usable: impl Fn(&Location) -> bool,
    ) -> Option<Location> {
        let place = self.places.get(index)?;
        if usable(place) {
            self.at = index;
            return Some(place.clone());
        }
        self.places.remove(index);
        if index < self.at {
            self.at -= 1;
        }
        self.at = self.at.min(self.places.len().saturating_sub(1));
        None
    }
}

/// A place as it is written to the state file. Comparisons are not written: they are views of
/// what git or the local history can say, which may be gone by the next run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedPlace {
    File {
        path: String,
        line: u32,
        column: u32,
    },
    Commits {
        #[serde(default)]
        selected: Option<String>,
        #[serde(default)]
        top: usize,
        #[serde(default)]
        filter: String,
    },
}

impl SavedPlace {
    /// How `place` is written, when it is a kind that is.
    fn of(place: &Location) -> Option<Self> {
        match place {
            Location::File { path, line, column } => Some(Self::File {
                path: path.to_str()?.to_owned(),
                line: *line,
                column: *column,
            }),
            Location::Commits { place, filter } => Some(Self::Commits {
                selected: place.selected.clone(),
                top: place.top,
                filter: filter.clone(),
            }),
            Location::Diff(_) => None,
        }
    }

    fn place(&self) -> Location {
        match self {
            Self::File { path, line, column } => Location::File {
                path: PathBuf::from(path),
                line: *line,
                column: *column,
            },
            Self::Commits {
                selected,
                top,
                filter,
            } => Location::Commits {
                place: CommitPlace {
                    selected: selected.clone(),
                    top: *top,
                },
                filter: filter.clone(),
            },
        }
    }
}

/// The history of one folder as it is written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct FolderHistory {
    folder: String,
    /// Which place the user was at.
    #[serde(default)]
    at: usize,
    places: Vec<SavedPlace>,
}

impl FolderHistory {
    /// Keeps what a file edited by hand may have grown past the limit, and the mark inside.
    fn truncate(&mut self) {
        let surplus = self.places.len().saturating_sub(MAX_PLACES);
        self.places.drain(..surplus);
        self.at = self
            .at
            .saturating_sub(surplus)
            .min(self.places.len().saturating_sub(1));
    }
}

/// The history of each folder, to bring back the places Back and Forward lead to after the
/// window was closed. Folders used last first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct NavHistories {
    entries: Vec<FolderHistory>,
}

impl NavHistories {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The history kept for `folder`; empty when there is none.
    pub(crate) fn get(&self, folder: &Path) -> NavHistory {
        let Some(folder) = folder.to_str() else {
            return NavHistory::default();
        };
        self.entries
            .iter()
            .find(|entry| same_path(&entry.folder, folder))
            .map_or_else(NavHistory::default, |entry| NavHistory {
                places: entry.places.iter().map(SavedPlace::place).collect(),
                at: entry.at.min(entry.places.len().saturating_sub(1)),
            })
    }

    /// Keeps `history` for `folder`, which then leads the folders. Returns whether what is
    /// kept changed; a folder that is not left changes no order.
    pub(crate) fn record(&mut self, folder: &Path, history: &NavHistory) -> bool {
        let Some(folder) = folder.to_str() else {
            return false;
        };
        let at = self
            .entries
            .iter()
            .position(|entry| same_path(&entry.folder, folder));
        let Some(saved) = history.saved(folder) else {
            return at.is_some_and(|at| {
                self.entries.remove(at);
                true
            });
        };
        if let Some(at) = at {
            if self.entries[at] == saved {
                return false;
            }
            self.entries.remove(at);
        }
        self.entries.insert(0, saved);
        self.entries.truncate(MAX_FOLDERS);
        true
    }

    /// Keeps what a file edited by hand may have grown past the limits.
    pub(crate) fn truncate(&mut self) {
        self.entries.truncate(MAX_FOLDERS);
        self.entries.iter_mut().for_each(FolderHistory::truncate);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, line: u32) -> Location {
        Location::File {
            path: PathBuf::from(name),
            line,
            column: 0,
        }
    }

    fn commits(selected: Option<&str>, top: usize) -> Location {
        Location::Commits {
            place: CommitPlace {
                selected: selected.map(str::to_owned),
                top,
            },
            filter: String::new(),
        }
    }

    fn commit_diff(path: &str, id: &str) -> Location {
        Location::Diff(DiffSpot {
            path: PathBuf::from(path),
            sides: (DiffBase::Parent, DiffTarget::Commit),
            revision: Some(FileCommit {
                id: id.to_owned(),
                short_id: short(id).to_owned(),
                author: String::new(),
                date: String::new(),
                subject: String::new(),
                path: path.to_owned(),
                previous_path: path.to_owned(),
            }),
        })
    }

    fn always(_: &Location) -> bool {
        true
    }

    fn labels<'a>(places: impl Iterator<Item = (usize, &'a Location)>) -> Vec<String> {
        places.map(|(_, place)| place.label()).collect()
    }

    #[test]
    fn small_moves_in_a_file_stay_one_place() {
        let mut history = NavHistory::default();
        assert!(history.visit(file("a.rs", 3)));
        assert!(!history.visit(file("a.rs", 9)));
        assert!(!history.visit(file("a.rs", 19)));
        assert!(!history.can_go_back());
        // The place moved along with the cursor.
        assert_eq!(history.current(), Some(&file("a.rs", 19)));
    }

    #[test]
    fn a_far_move_or_another_file_is_a_new_place() {
        let mut history = NavHistory::default();
        history.visit(file("a.rs", 3));
        assert!(history.visit(file("a.rs", 3 + NEAR_LINES + 1)));
        assert!(history.visit(file("b.rs", 0)));
        assert_eq!(
            labels(history.behind()),
            ["a.rs:15", "a.rs:4"],
            "the places before, the nearest first"
        );
    }

    #[test]
    fn back_and_forward_move_between_places() {
        let mut history = NavHistory::default();
        history.visit(file("a.rs", 1));
        history.visit(file("b.rs", 50));
        history.visit(file("c.rs", 7));
        assert_eq!(history.step(false, true, always), Some(file("b.rs", 50)));
        assert_eq!(history.step(false, true, always), Some(file("a.rs", 1)));
        assert_eq!(history.step(false, true, always), None);
        assert!(!history.can_go_back() && history.can_go_forward());
        assert_eq!(history.step(true, true, always), Some(file("b.rs", 50)));
        assert_eq!(labels(history.ahead()), ["c.rs:8"]);
        assert_eq!(history.step(true, true, always), Some(file("c.rs", 7)));
        assert_eq!(history.step(true, true, always), None);
    }

    #[test]
    fn a_new_place_after_going_back_cuts_what_lay_ahead() {
        let mut history = NavHistory::default();
        history.visit(file("a.rs", 1));
        history.visit(file("b.rs", 1));
        history.visit(file("c.rs", 1));
        history.step(false, true, always);
        history.step(false, true, always);
        assert!(history.visit(file("d.rs", 1)));
        assert!(!history.can_go_forward());
        assert_eq!(labels(history.behind()), ["a.rs:2"]);
    }

    #[test]
    fn settling_after_going_back_cuts_nothing() {
        let mut history = NavHistory::default();
        history.visit(file("a.rs", 1));
        history.visit(file("b.rs", 1));
        history.visit(file("c.rs", 1));
        history.step(false, true, always);
        // The line was gone, so the cursor landed far from where the place said.
        history.settle(file("b.rs", 4));
        assert!(history.can_go_forward());
        assert_eq!(history.current(), Some(&file("b.rs", 4)));
    }

    #[test]
    fn places_that_are_gone_are_skipped_and_dropped() {
        let mut history = NavHistory::default();
        history.visit(file("a.rs", 1));
        history.visit(file("deleted.rs", 1));
        history.visit(file("also-deleted.rs", 1));
        history.visit(file("c.rs", 1));
        let exists = |place: &Location| !place.label().contains("deleted");
        assert_eq!(history.step(false, true, exists), Some(file("a.rs", 1)));
        assert!(!history.can_go_back());
        assert_eq!(labels(history.ahead()), ["c.rs:2"]);
        // Going forward over places that are gone drops them too.
        let mut history = NavHistory::default();
        history.visit(file("a.rs", 1));
        history.visit(file("deleted.rs", 1));
        history.visit(file("c.rs", 1));
        history.step(false, true, always);
        history.step(false, true, always);
        assert_eq!(history.step(true, true, exists), Some(file("c.rs", 1)));
        assert_eq!(labels(history.behind()), ["a.rs:2"]);
    }

    #[test]
    fn nothing_usable_leaves_the_history_where_it_is() {
        let mut history = NavHistory::default();
        history.visit(file("a.rs", 1));
        history.visit(file("b.rs", 1));
        assert_eq!(history.step(false, true, |_| false), None);
        assert_eq!(history.current(), Some(&file("b.rs", 1)));
        assert!(!history.can_go_back());
    }

    #[test]
    fn going_back_from_a_window_that_shows_no_place_leads_to_the_current_one() {
        let mut history = NavHistory::default();
        history.visit(file("a.rs", 1));
        history.visit(file("b.rs", 1));
        // The settings are open: the file left behind is the one before them.
        assert_eq!(history.step(false, false, always), Some(file("b.rs", 1)));
        assert_eq!(history.step(false, true, always), Some(file("a.rs", 1)));
    }

    #[test]
    fn the_history_is_bounded_and_forgets_the_oldest() {
        let mut history = NavHistory::default();
        for at in 0..MAX_PLACES + 20 {
            history.visit(file(&format!("{at}.rs"), 0));
        }
        assert_eq!(history.behind().count(), MAX_PLACES - 1);
        assert_eq!(
            history.current(),
            Some(&file(&format!("{}.rs", MAX_PLACES + 19), 0))
        );
        let oldest = history.behind().last().map(|(_, place)| place.label());
        assert_eq!(oldest.as_deref(), Some("20.rs:1"));
        // The mark is still on the newest place.
        assert!(!history.can_go_forward());
    }

    #[test]
    fn the_commits_tab_is_one_place_whatever_is_selected() {
        let mut history = NavHistory::default();
        history.visit(file("a.rs", 1));
        assert!(history.visit(commits(None, 0)));
        assert!(!history.visit(commits(Some("e61962f0a1"), 12)));
        assert_eq!(
            history.current().map(Location::label).as_deref(),
            Some("Commit e61962f")
        );
        assert_eq!(history.current(), Some(&commits(Some("e61962f0a1"), 12)));
    }

    #[test]
    fn back_from_a_commits_diff_returns_to_the_commit_in_the_list() {
        let mut history = NavHistory::default();
        history.visit(commits(Some("e61962f0a1"), 40));
        history.visit(commit_diff("src/a.rs", "e61962f0a1"));
        // Another file of the same commit is another comparison.
        assert!(history.visit(commit_diff("src/b.rs", "e61962f0a1")));
        assert_eq!(
            labels(history.behind()),
            ["a.rs \u{b7} e61962f", "Commit e61962f"]
        );
        history.step(false, true, always);
        assert_eq!(
            history.step(false, true, always),
            Some(commits(Some("e61962f0a1"), 40))
        );
        assert_eq!(
            history.step(true, true, always),
            Some(commit_diff("src/a.rs", "e61962f0a1"))
        );
    }

    #[test]
    fn a_comparison_of_another_commit_is_another_place() {
        assert!(commit_diff("a.rs", "111").is_near(&commit_diff("a.rs", "111")));
        assert!(!commit_diff("a.rs", "111").is_near(&commit_diff("a.rs", "222")));
        assert!(!commit_diff("a.rs", "111").is_near(&file("a.rs", 0)));
    }

    #[test]
    fn jumping_to_a_listed_place_moves_there_and_drops_it_when_gone() {
        let mut history = NavHistory::default();
        for name in ["a.rs", "b.rs", "c.rs", "d.rs"] {
            history.visit(file(name, 0));
        }
        let (index, _) = history.behind().last().expect("an older place");
        assert_eq!(history.go_to(index, always), Some(file("a.rs", 0)));
        assert_eq!(labels(history.ahead()), ["b.rs:1", "c.rs:1", "d.rs:1"]);
        assert_eq!(history.go_to(2, |place| place.label() != "c.rs:1"), None);
        assert_eq!(labels(history.ahead()), ["b.rs:1", "d.rs:1"]);
        assert_eq!(history.go_to(9, always), None);
    }

    #[test]
    fn places_are_named_for_lists() {
        assert_eq!(file("src/main.rs", 41).label(), "main.rs:42");
        assert_eq!(commits(None, 0).label(), "Commits");
        assert_eq!(commits(Some("abc"), 0).label(), "Commit abc");
        let changes = Location::Diff(DiffSpot {
            path: PathBuf::from("src/main.rs"),
            sides: (DiffBase::Head, DiffTarget::WorkingTree),
            revision: None,
        });
        assert_eq!(changes.label(), "main.rs \u{b7} changes");
    }

    fn spot(path: &str) -> Location {
        Location::Diff(DiffSpot {
            path: PathBuf::from(path),
            sides: (DiffBase::Head, DiffTarget::WorkingTree),
            revision: None,
        })
    }

    #[test]
    fn a_history_is_kept_per_folder_and_comes_back_as_it_was() {
        let mut history = NavHistory::default();
        history.visit(file("a.rs", 1));
        history.visit(commits(Some("e61962f0a1"), 12));
        history.visit(file("c.rs", 40));
        history.step(false, true, always);
        let mut kept = NavHistories::default();
        assert!(kept.record(Path::new("/work/a"), &history));
        // Nothing changed, nothing to write.
        assert!(!kept.record(Path::new("/work/a"), &history));
        let back = kept.get(Path::new("/work/a"));
        assert_eq!(back.current(), Some(&commits(Some("e61962f0a1"), 12)));
        assert_eq!(labels(back.behind()), ["a.rs:2"]);
        assert_eq!(labels(back.ahead()), ["c.rs:41"]);
        assert!(kept.get(Path::new("/work/b")).current().is_none());
    }

    #[test]
    fn comparisons_are_not_kept_and_the_mark_stays_on_the_place_before() {
        let mut history = NavHistory::default();
        history.visit(file("a.rs", 1));
        history.visit(spot("b.rs"));
        history.visit(file("c.rs", 1));
        history.step(false, true, always);
        let mut kept = NavHistories::default();
        kept.record(Path::new("/work"), &history);
        let back = kept.get(Path::new("/work"));
        assert_eq!(back.current(), Some(&file("a.rs", 1)));
        assert_eq!(labels(back.ahead()), ["c.rs:2"]);
        // A history of nothing but comparisons is nothing to keep.
        let mut only = NavHistory::default();
        only.visit(spot("a.rs"));
        assert!(kept.record(Path::new("/work"), &only));
        assert!(kept.is_empty());
        assert!(!kept.record(Path::new("/work"), &only));
    }

    #[test]
    fn the_last_folders_used_lead_and_few_are_kept() {
        let mut history = NavHistory::default();
        history.visit(file("a.rs", 1));
        let mut kept = NavHistories::default();
        for n in 0..MAX_FOLDERS + 3 {
            kept.record(Path::new(&format!("/work/{n}")), &history);
        }
        assert_eq!(kept.entries.len(), MAX_FOLDERS);
        assert!(kept.get(Path::new("/work/0")).current().is_none());
        assert!(kept.get(Path::new("/work/32")).current().is_some());
        assert_eq!(kept.entries[0].folder, "/work/32");
    }

    #[test]
    fn a_history_written_by_hand_is_cut_to_the_limit_and_the_mark_kept_inside() {
        let places: Vec<String> = (0..MAX_PLACES + 20)
            .map(|n| format!(r#"{{"kind":"file","path":"/{n}.rs","line":0,"column":0}}"#))
            .collect();
        let json = format!(
            r#"[{{"folder":"/work","at":{},"places":[{}]}}]"#,
            MAX_PLACES + 30,
            places.join(",")
        );
        let mut kept: NavHistories = serde_json::from_str(&json).expect("readable");
        kept.truncate();
        let back = kept.get(Path::new("/work"));
        assert_eq!(back.behind().count() + 1, MAX_PLACES);
        assert_eq!(
            back.current().map(Location::label).as_deref(),
            Some("119.rs:1")
        );
        assert!(!back.can_go_forward());
        let oldest = back.behind().last().map(|(_, place)| place.label());
        assert_eq!(oldest.as_deref(), Some("20.rs:1"));
    }

    #[test]
    fn a_commits_place_needs_nothing_but_its_kind_and_an_unknown_kind_is_refused() {
        let json = r#"[{"folder":"/w","at":1,"places":[{"kind":"file","path":"/a","line":3,"column":1},
            {"kind":"commits"}]}]"#;
        let kept: NavHistories = serde_json::from_str(json).expect("readable");
        let back = kept.get(Path::new("/w"));
        assert_eq!(back.current(), Some(&commits(None, 0)));
        assert_eq!(labels(back.behind()), ["a:4"]);
        assert!(
            serde_json::from_str::<NavHistories>(r#"[{"folder":"/w","places":[{"kind":"x"}]}]"#)
                .is_err()
        );
    }
}
