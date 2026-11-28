//! How often and how lately the files of a folder, and places in them, were
//! visited, which decides what the go-to picker offers first.
//!
//! Every visit adds one to a score that halves each [`HALF_LIFE`], so a file
//! used a lot lately outranks one used once long ago, and one used long ago
//! a lot fades out. A score is kept as of the time of its last visit and
//! decayed when read, which needs no sweep to keep ranks current.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::view_state::same_path;

/// Seconds after which a visit counts for half as much: a week.
const HALF_LIFE: f64 = 7.0 * 24.0 * 60.0 * 60.0;

/// `score` after `age` seconds, when it halves each `half_life` seconds.
pub(super) fn faded(score: f64, age: u64, half_life: f64) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "seconds fit a float's mantissa")]
    let age = age as f64;
    score * (-age / half_life * std::f64::consts::LN_2).exp()
}

/// How many folders are remembered; the least recently visited go first.
pub(crate) const MAX_FOLDERS: usize = 30;

/// How many files and places a folder remembers; the lowest scores go first.
pub(crate) const MAX_VISITS: usize = 300;

/// Places of one file within this many lines of each other count as one.
const PLACE_REACH: u32 = 8;

/// How many places a file keeps besides the file itself.
const MAX_PLACES: usize = 2;

/// A file, or a line in it, as it is visited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Spot<'a> {
    /// Relative to the folder, `/`-separated.
    pub path: &'a str,
    /// The 0-based line of a place; `None` for the file as a whole.
    pub line: Option<u32>,
    /// What is there, such as `fn parse`, for a place.
    pub label: &'a str,
}

/// A visited file or place with how well it ranks now.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ranked {
    pub path: String,
    pub line: Option<u32>,
    pub label: String,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Visit {
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    line: Option<u32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    label: String,
    /// The score as of `at`, in seconds since the Unix epoch.
    score: f64,
    at: u64,
}

impl Visit {
    /// The score at `now`, after fading since the last visit.
    fn score_at(&self, now: u64) -> f64 {
        faded(self.score, now.saturating_sub(self.at), HALF_LIFE)
    }

    fn is_file(&self) -> bool {
        self.line.is_none()
    }

    fn is_at(&self, spot: Spot<'_>) -> bool {
        if !same_path(&self.path, spot.path) {
            return false;
        }
        match (self.line, spot.line) {
            (None, None) => true,
            (Some(a), Some(b)) => a.abs_diff(b) <= PLACE_REACH,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Folder {
    folder: String,
    visits: Vec<Visit>,
}

/// The visits to the files of each folder, folders visited last first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Frecency {
    folders: Vec<Folder>,
}

impl Frecency {
    pub(crate) fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    /// How many files and places are remembered, in every folder.
    pub(crate) fn len(&self) -> usize {
        self.folders.iter().map(|folder| folder.visits.len()).sum()
    }

    /// Forgets every visit, so the recent files start over.
    pub(crate) fn clear(&mut self) {
        self.folders.clear();
    }

    fn folder(&self, folder: &Path) -> Option<&Folder> {
        let folder = folder.to_str()?;
        self.folders
            .iter()
            .find(|known| same_path(&known.folder, folder))
    }

    /// Notes a visit at `now` (seconds since the Unix epoch): the folder
    /// moves to the front and the spot gains a point.
    pub(crate) fn visit(&mut self, folder: &Path, spot: Spot<'_>, now: u64) {
        let Some(folder) = folder.to_str() else {
            return;
        };
        let mut entry = match self
            .folders
            .iter()
            .position(|known| same_path(&known.folder, folder))
        {
            Some(at) => self.folders.remove(at),
            None => Folder {
                folder: folder.to_owned(),
                visits: Vec::new(),
            },
        };
        entry.note(spot, now);
        self.folders.insert(0, entry);
        self.folders.truncate(MAX_FOLDERS);
    }

    /// The files and places visited in `folder`, best first.
    pub(crate) fn ranked(&self, folder: &Path, now: u64) -> Vec<Ranked> {
        let Some(folder) = self.folder(folder) else {
            return Vec::new();
        };
        let mut ranked: Vec<Ranked> = folder
            .visits
            .iter()
            .map(|visit| Ranked {
                path: visit.path.clone(),
                line: visit.line,
                label: visit.label.clone(),
                score: visit.score_at(now),
            })
            .collect();
        ranked.sort_by(|a, b| b.score.total_cmp(&a.score));
        ranked
    }

    /// Keeps what a file edited by hand may have grown past the limits.
    pub(crate) fn truncate(&mut self) {
        self.folders.truncate(MAX_FOLDERS);
        for folder in &mut self.folders {
            folder.visits.truncate(MAX_VISITS);
        }
    }
}

impl Folder {
    fn note(&mut self, spot: Spot<'_>, now: u64) {
        let at = self
            .visits
            .iter()
            .position(|visit| visit.is_at(spot))
            .unwrap_or_else(|| {
                self.visits.push(Visit {
                    path: spot.path.to_owned(),
                    line: spot.line,
                    label: String::new(),
                    score: 0.0,
                    at: now,
                });
                self.visits.len() - 1
            });
        let visit = &mut self.visits[at];
        visit.score = visit.score_at(now) + 1.0;
        visit.at = now;
        // A place near an older one replaces it: the latest line and label.
        visit.line = spot.line;
        spot.label.clone_into(&mut visit.label);
        if spot.line.is_some() {
            self.limit_places(spot.path, at, now);
        }
        self.limit_visits(now);
    }

    /// Drops the lowest places of a file beyond [`MAX_PLACES`], never the
    /// one just visited, at `current`: a new place has to be able to grow.
    fn limit_places(&mut self, path: &str, current: usize, now: u64) {
        let mut places: Vec<(usize, f64)> = self
            .visits
            .iter()
            .enumerate()
            .filter(|&(at, visit)| {
                at != current && !visit.is_file() && same_path(&visit.path, path)
            })
            .map(|(at, visit)| (at, visit.score_at(now)))
            .collect();
        if places.len() < MAX_PLACES {
            return;
        }
        places.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut dropped: Vec<usize> = places[MAX_PLACES - 1..].iter().map(|&(at, _)| at).collect();
        dropped.sort_unstable_by(|a, b| b.cmp(a));
        for at in dropped {
            self.visits.remove(at);
        }
    }

    /// Drops the lowest scores beyond [`MAX_VISITS`].
    fn limit_visits(&mut self, now: u64) {
        if self.visits.len() <= MAX_VISITS {
            return;
        }
        self.visits
            .sort_by(|a, b| b.score_at(now).total_cmp(&a.score_at(now)));
        self.visits.truncate(MAX_VISITS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60;
    const NOW: u64 = 1_800_000_000;

    fn file(path: &str) -> Spot<'_> {
        Spot {
            path,
            line: None,
            label: "",
        }
    }

    fn place<'a>(path: &'a str, line: u32, label: &'a str) -> Spot<'a> {
        Spot {
            path,
            line: Some(line),
            label,
        }
    }

    fn folder() -> &'static Path {
        Path::new("project")
    }

    fn order(frecency: &Frecency, now: u64) -> Vec<String> {
        frecency
            .ranked(folder(), now)
            .into_iter()
            .map(|ranked| match ranked.line {
                Some(line) => format!("{}:{line}", ranked.path),
                None => ranked.path,
            })
            .collect()
    }

    #[test]
    fn a_score_halves_every_half_life() {
        let mut frecency = Frecency::default();
        frecency.visit(folder(), file("a.rs"), NOW);
        let now = frecency.ranked(folder(), NOW)[0].score;
        let later = frecency.ranked(folder(), NOW + 7 * DAY)[0].score;
        assert!((now - 1.0).abs() < 1e-9);
        assert!((later - 0.5).abs() < 1e-9);
        let much_later = frecency.ranked(folder(), NOW + 14 * DAY)[0].score;
        assert!((much_later - 0.25).abs() < 1e-9);
    }

    #[test]
    fn the_latest_visit_leads_when_the_counts_are_equal() {
        let mut frecency = Frecency::default();
        frecency.visit(folder(), file("old.rs"), NOW);
        frecency.visit(folder(), file("new.rs"), NOW + DAY);
        assert_eq!(order(&frecency, NOW + DAY), ["new.rs", "old.rs"]);
    }

    #[test]
    fn a_file_used_often_outranks_one_used_once_just_now() {
        let mut frecency = Frecency::default();
        for day in 0..5 {
            frecency.visit(folder(), file("often.rs"), NOW + day * DAY);
        }
        frecency.visit(folder(), file("once.rs"), NOW + 5 * DAY);
        assert_eq!(order(&frecency, NOW + 5 * DAY)[0], "often.rs");
    }

    #[test]
    fn a_file_used_long_ago_fades_below_a_recent_one() {
        let mut frecency = Frecency::default();
        for _ in 0..4 {
            frecency.visit(folder(), file("ancient.rs"), NOW);
        }
        frecency.visit(folder(), file("lately.rs"), NOW + 56 * DAY);
        assert_eq!(order(&frecency, NOW + 56 * DAY)[0], "lately.rs");
    }

    #[test]
    fn visits_keep_adding_to_a_score_that_has_faded() {
        let mut frecency = Frecency::default();
        frecency.visit(folder(), file("a.rs"), NOW);
        frecency.visit(folder(), file("a.rs"), NOW + 7 * DAY);
        let score = frecency.ranked(folder(), NOW + 7 * DAY)[0].score;
        assert!((score - 1.5).abs() < 1e-9);
    }

    #[test]
    fn places_near_each_other_are_one_place() {
        let mut frecency = Frecency::default();
        frecency.visit(folder(), place("a.rs", 40, "fn parse"), NOW);
        frecency.visit(folder(), place("a.rs", 44, "fn parse"), NOW + 1);
        frecency.visit(folder(), place("a.rs", 200, "fn run"), NOW + 2);
        let ranked = frecency.ranked(folder(), NOW + 2);
        assert_eq!(ranked.len(), 2);
        let parse = ranked
            .iter()
            .find(|ranked| ranked.label == "fn parse")
            .expect("kept");
        assert_eq!(parse.line, Some(44));
        assert!(parse.score > 1.9);
    }

    #[test]
    fn a_place_is_not_the_file_it_is_in() {
        let mut frecency = Frecency::default();
        frecency.visit(folder(), file("a.rs"), NOW);
        frecency.visit(folder(), place("a.rs", 3, ""), NOW);
        assert_eq!(order(&frecency, NOW).len(), 2);
    }

    #[test]
    fn a_file_keeps_its_newest_place_and_the_best_of_the_others() {
        let mut frecency = Frecency::default();
        for (line, visits) in [(10, 1), (100, 3), (200, 2), (300, 1)] {
            for _ in 0..visits {
                frecency.visit(folder(), place("a.rs", line, "x"), NOW);
            }
        }
        assert_eq!(order(&frecency, NOW), ["a.rs:100", "a.rs:300"]);
    }

    #[test]
    fn a_folder_keeps_only_its_best_visits() {
        let mut frecency = Frecency::default();
        for index in 0..MAX_VISITS + 20 {
            let path = format!("f{index}.rs");
            frecency.visit(folder(), file(&path), NOW + index as u64);
        }
        let ranked = frecency.ranked(folder(), NOW + 1000);
        assert_eq!(ranked.len(), MAX_VISITS);
        // The earliest visits are the ones forgotten.
        assert!(ranked.iter().all(|ranked| ranked.path != "f0.rs"));
    }

    #[test]
    fn the_least_recently_visited_folders_are_forgotten() {
        let mut frecency = Frecency::default();
        for index in 0..=MAX_FOLDERS {
            frecency.visit(Path::new(&format!("p{index}")), file("a.rs"), NOW);
        }
        assert_eq!(frecency.ranked(Path::new("p0"), NOW).len(), 0);
        assert_eq!(frecency.ranked(Path::new("p1"), NOW).len(), 1);
    }

    #[test]
    fn folders_are_kept_apart() {
        let mut frecency = Frecency::default();
        frecency.visit(Path::new("one"), file("a.rs"), NOW);
        assert_eq!(frecency.ranked(Path::new("two"), NOW).len(), 0);
    }

    #[test]
    fn windows_paths_ignore_case() {
        let mut frecency = Frecency::default();
        frecency.visit(Path::new("C:\\Dev"), file("Main.rs"), NOW);
        frecency.visit(Path::new("c:\\dev"), file("main.rs"), NOW);
        let ranked = frecency.ranked(Path::new("C:\\Dev"), NOW);
        if cfg!(windows) {
            assert_eq!(ranked.len(), 1);
            assert!(ranked[0].score > 1.9);
        } else {
            assert!(ranked.len() <= 2);
        }
    }

    #[test]
    fn visits_survive_a_round_trip_and_unknown_fields_are_tolerated() {
        let mut frecency = Frecency::default();
        frecency.visit(folder(), file("a.rs"), NOW);
        frecency.visit(folder(), place("b.rs", 41, "fn parse"), NOW);
        let text = serde_json::to_string(&frecency).expect("serializes");
        let read: Frecency = serde_json::from_str(&text).expect("reads");
        assert_eq!(read, frecency);

        let extra = r#"[{"folder":"project","later":1,"visits":[{"path":"a.rs","score":2.0,"at":5,"x":1}]}]"#;
        let read: Frecency = serde_json::from_str(extra).expect("tolerates");
        assert_eq!(read.ranked(folder(), 5)[0].path, "a.rs");
    }

    #[test]
    fn clearing_forgets_the_visits_of_every_folder() {
        let mut frecency = Frecency::default();
        frecency.visit(folder(), file("a.rs"), NOW);
        frecency.visit(folder(), place("a.rs", 40, "fn parse"), NOW);
        frecency.visit(Path::new("other"), file("b.rs"), NOW);
        assert_eq!(frecency.len(), 3);
        frecency.clear();
        assert!(frecency.is_empty());
        assert_eq!(frecency.len(), 0);
        assert_eq!(frecency.ranked(folder(), NOW).len(), 0);
    }

    #[test]
    fn nothing_visited_is_empty_and_writes_nothing_worth_keeping() {
        let frecency = Frecency::default();
        assert!(frecency.is_empty());
        assert_eq!(serde_json::to_string(&frecency).expect("serializes"), "[]");
    }

    #[test]
    fn a_hand_edited_file_is_cut_to_the_limits() {
        let visits: Vec<String> = (0..MAX_VISITS + 5)
            .map(|index| format!(r#"{{"path":"f{index}","score":1.0,"at":1}}"#))
            .collect();
        let text = format!(
            r#"[{{"folder":"project","visits":[{}]}}]"#,
            visits.join(",")
        );
        let mut read: Frecency = serde_json::from_str(&text).expect("reads");
        read.truncate();
        assert_eq!(read.ranked(folder(), 1).len(), MAX_VISITS);
    }
}
