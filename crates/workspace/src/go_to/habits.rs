//! What the user runs from the palette, the commands and the tools, and how
//! often and how lately, which decides what the palette offers first.
//!
//! It is kept for the user, not for a folder: a command is as useful in one
//! project as in the next. Every run adds one to a score that halves each
//! [`HALF_LIFE`], so what is run a lot lately leads and what was run a lot
//! long ago fades out. A score is kept as of the time of its last run and
//! faded when read, as the visits to files are, which needs no sweep.

use serde::{Deserialize, Serialize};

use super::frecency::faded;

/// Seconds after which a run counts for half as much: two weeks, since a
/// command is run less often than a file is opened.
const HALF_LIFE: f64 = 14.0 * 24.0 * 60.0 * 60.0;

/// How many commands and tools are remembered; the lowest scores go first.
pub(crate) const MAX_HABITS: usize = 120;

/// A score under this has faded so far that the palette no longer offers
/// the thing before it is typed for, though it still breaks ties.
pub(crate) const FADED: f64 = 0.25;

/// What kind of thing was run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    /// A command of the application, by its label.
    Command,
    /// A command an extension adds, by its id.
    Extension,
    /// A tool of the palette, by its name.
    Tool,
    /// Something a later version knew: kept out of every ranking.
    #[serde(other)]
    Unknown,
}

/// A thing that was run, as the picker reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Used {
    pub kind: Kind,
    pub name: String,
    /// What was typed to ask a tool; empty for a command.
    pub request: String,
}

/// A thing that was run, with how well it ranks now.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ranked {
    pub kind: Kind,
    pub name: String,
    /// What a tool was last asked, to ask it again.
    pub request: String,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Habit {
    kind: Kind,
    name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    request: String,
    /// The score as of `at`, in seconds since the Unix epoch.
    score: f64,
    at: u64,
}

impl Habit {
    fn is(&self, kind: Kind, name: &str) -> bool {
        self.kind == kind && self.name == name
    }

    /// The score at `now`, after fading since the last run.
    fn score_at(&self, now: u64) -> f64 {
        faded(self.score, now.saturating_sub(self.at), HALF_LIFE)
    }
}

/// Everything the user ran from the palette, as it is kept.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Habits {
    habits: Vec<Habit>,
}

/// Whether what the tool called `name` was asked may be kept: the tool says so, and a tool that is
/// gone has nothing to say. What a person pastes into a tool, such as a token, is not kept.
fn keeps_requests(name: &str) -> bool {
    vireo_palette_tools::tools()
        .iter()
        .any(|tool| tool.name() == name && tool.remembers_request())
}

impl Habits {
    pub(crate) fn is_empty(&self) -> bool {
        self.habits.is_empty()
    }

    /// How many commands and tools are remembered.
    pub(crate) fn len(&self) -> usize {
        self.habits.len()
    }

    /// Forgets everything that was run, so the palette starts over.
    pub(crate) fn clear(&mut self) {
        self.habits.clear();
    }

    /// Notes that `used` was run at `now` (seconds since the Unix epoch): its
    /// score gains a point. A tool keeps the request it was last asked.
    pub(crate) fn note(&mut self, used: &Used, now: u64) {
        if used.kind == Kind::Unknown || used.name.is_empty() {
            return;
        }
        let at = self
            .habits
            .iter()
            .position(|habit| habit.is(used.kind, &used.name))
            .unwrap_or_else(|| {
                self.habits.push(Habit {
                    kind: used.kind,
                    name: used.name.clone(),
                    request: String::new(),
                    score: 0.0,
                    at: now,
                });
                self.habits.len() - 1
            });
        let habit = &mut self.habits[at];
        habit.score = habit.score_at(now) + 1.0;
        habit.at = now;
        if !used.request.is_empty() && (used.kind != Kind::Tool || keeps_requests(&used.name)) {
            habit.request.clone_from(&used.request);
        }
        self.limit(now);
    }

    /// How well `name` of `kind` ranks at `now`; 0 when it was never run.
    pub(crate) fn score(&self, kind: Kind, name: &str, now: u64) -> f64 {
        self.habits
            .iter()
            .find(|habit| habit.is(kind, name))
            .map_or(0.0, |habit| habit.score_at(now))
    }

    /// What was run and has not faded, best first.
    pub(crate) fn ranked(&self, now: u64) -> Vec<Ranked> {
        let mut ranked: Vec<Ranked> = self
            .habits
            .iter()
            .filter(|habit| habit.kind != Kind::Unknown)
            .map(|habit| Ranked {
                kind: habit.kind,
                name: habit.name.clone(),
                request: habit.request.clone(),
                score: habit.score_at(now),
            })
            .filter(|ranked| ranked.score >= FADED)
            .collect();
        ranked.sort_by(|a, b| b.score.total_cmp(&a.score));
        ranked
    }

    /// The requests the tools were asked that start with a word, best first,
    /// as a keyword does: what the user types again, and so what is worth
    /// suggesting. A sum or a color has no word to start from.
    pub(crate) fn requests(&self, now: u64) -> Vec<String> {
        self.ranked(now)
            .into_iter()
            .filter(|ranked| ranked.kind == Kind::Tool)
            .map(|ranked| ranked.request)
            .filter(|request| request.chars().next().is_some_and(char::is_alphabetic))
            .collect()
    }

    /// Keeps what a file edited by hand may have grown past the limit, and drops the requests
    /// that an earlier version kept of the tools that take what is pasted.
    pub(crate) fn truncate(&mut self) {
        self.habits.truncate(MAX_HABITS);
        for habit in &mut self.habits {
            if habit.kind == Kind::Tool && !keeps_requests(&habit.name) {
                habit.request.clear();
            }
        }
    }

    /// Drops the lowest scores beyond [`MAX_HABITS`].
    fn limit(&mut self, now: u64) {
        if self.habits.len() <= MAX_HABITS {
            return;
        }
        self.habits
            .sort_by(|a, b| b.score_at(now).total_cmp(&a.score_at(now)));
        self.habits.truncate(MAX_HABITS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60;
    const NOW: u64 = 1_800_000_000;

    fn command(name: &str) -> Used {
        Used {
            kind: Kind::Command,
            name: name.to_owned(),
            request: String::new(),
        }
    }

    fn tool(name: &str, request: &str) -> Used {
        Used {
            kind: Kind::Tool,
            name: name.to_owned(),
            request: request.to_owned(),
        }
    }

    fn names(habits: &Habits, now: u64) -> Vec<String> {
        habits
            .ranked(now)
            .into_iter()
            .map(|ranked| ranked.name)
            .collect()
    }

    #[test]
    fn a_score_halves_every_half_life() {
        let mut habits = Habits::default();
        habits.note(&command("Save"), NOW);
        let score = |now| habits.score(Kind::Command, "Save", now);
        assert!((score(NOW) - 1.0).abs() < 1e-9);
        assert!((score(NOW + 14 * DAY) - 0.5).abs() < 1e-9);
        assert!((score(NOW + 28 * DAY) - 0.25).abs() < 1e-9);
    }

    #[test]
    fn clearing_forgets_every_run_and_what_was_asked() {
        let mut habits = Habits::default();
        habits.note(&command("Save"), NOW);
        habits.note(&tool("Password", "password 20"), NOW);
        assert_eq!(habits.len(), 2);
        habits.clear();
        assert!(habits.is_empty());
        assert_eq!(habits.score(Kind::Command, "Save", NOW), 0.0);
        assert_eq!(habits.requests(NOW).len(), 0);
        assert_eq!(habits.ranked(NOW).len(), 0);
        habits.note(&command("Save"), NOW);
        assert_eq!(habits.len(), 1, "it takes new runs again");
    }

    #[test]
    fn what_was_never_run_scores_nothing() {
        let habits = Habits::default();
        assert_eq!(habits.score(Kind::Command, "Save", NOW), 0.0);
        assert!(habits.is_empty());
        assert_eq!(habits.ranked(NOW).len(), 0);
    }

    #[test]
    fn what_is_pasted_into_a_tool_is_not_kept() {
        let mut habits = Habits::default();
        habits.note(&tool("JWT", "jwt eyJhbGciOi.payload.signature"), NOW);
        habits.note(&tool("Password", "password 20"), NOW);
        assert_eq!(habits.requests(NOW), ["password 20"]);
        assert_eq!(habits.len(), 2, "the tool itself is still counted");

        // A file that an earlier version wrote holds the request.
        let mut written: Habits = serde_json::from_str(
            r#"[{"kind":"tool","name":"JWT","request":"jwt eyJ.x.y","score":1.0,"at":1800000000}]"#,
        )
        .expect("a list of habits");
        written.truncate();
        assert_eq!(written.requests(NOW), Vec::<String>::new());
        assert!(
            !serde_json::to_string(&written)
                .expect("json")
                .contains("eyJ")
        );
    }

    #[test]
    fn the_requests_of_tools_that_start_with_a_word_are_listed_best_first() {
        let mut habits = Habits::default();
        habits.note(&tool("Calculator", "2+3"), NOW);
        habits.note(&tool("UUID", "uuid v7"), NOW);
        habits.note(&tool("Password", "password 20"), NOW + 1);
        habits.note(&tool("Password", "password 20"), NOW + 2);
        habits.note(&tool("Color", "#ff8800"), NOW + 3);
        habits.note(&command("Save"), NOW + 4);
        assert_eq!(habits.requests(NOW + 4), ["password 20", "uuid v7"]);
    }

    #[test]
    fn the_latest_run_leads_when_the_counts_are_equal() {
        let mut habits = Habits::default();
        habits.note(&command("Old"), NOW);
        habits.note(&command("New"), NOW + DAY);
        assert_eq!(names(&habits, NOW + DAY), ["New", "Old"]);
    }

    #[test]
    fn a_command_run_often_outranks_one_run_once_just_now() {
        let mut habits = Habits::default();
        for day in 0..5 {
            habits.note(&command("Often"), NOW + day * DAY);
        }
        habits.note(&command("Once"), NOW + 5 * DAY);
        assert_eq!(names(&habits, NOW + 5 * DAY)[0], "Often");
    }

    #[test]
    fn a_command_run_long_ago_fades_below_a_recent_one() {
        let mut habits = Habits::default();
        for _ in 0..4 {
            habits.note(&command("Ancient"), NOW);
        }
        habits.note(&command("Lately"), NOW + 56 * DAY);
        assert_eq!(names(&habits, NOW + 56 * DAY)[0], "Lately");
    }

    #[test]
    fn runs_keep_adding_to_a_score_that_has_faded() {
        let mut habits = Habits::default();
        habits.note(&command("Save"), NOW);
        habits.note(&command("Save"), NOW + 14 * DAY);
        let score = habits.score(Kind::Command, "Save", NOW + 14 * DAY);
        assert!((score - 1.5).abs() < 1e-9);
    }

    #[test]
    fn what_has_faded_is_no_longer_ranked_but_still_scores() {
        let mut habits = Habits::default();
        habits.note(&command("Save"), NOW);
        let later = NOW + 40 * DAY;
        assert_eq!(habits.ranked(later).len(), 0);
        assert!(habits.score(Kind::Command, "Save", later) > 0.0);
    }

    #[test]
    fn a_command_and_a_tool_of_one_name_are_two_things() {
        let mut habits = Habits::default();
        habits.note(&command("Password"), NOW);
        habits.note(&tool("Password", "password 20"), NOW);
        habits.note(&tool("Password", "password 8"), NOW + 1);
        assert_eq!(habits.ranked(NOW + 1).len(), 2);
        assert!(habits.score(Kind::Tool, "Password", NOW + 1) > 1.9);
    }

    #[test]
    fn a_tool_keeps_the_request_it_was_asked_last() {
        let mut habits = Habits::default();
        habits.note(&tool("Password", "password 20"), NOW);
        habits.note(&tool("Password", "password 8"), NOW + 1);
        // A run with no request, such as a command's, leaves it be.
        habits.note(&tool("Password", ""), NOW + 2);
        assert_eq!(habits.ranked(NOW + 2)[0].request, "password 8");
    }

    #[test]
    fn only_the_best_are_kept() {
        let mut habits = Habits::default();
        for index in 0..MAX_HABITS + 20 {
            let at = u64::try_from(index).expect("small");
            habits.note(&command(&format!("c{index}")), NOW + at);
        }
        let ranked = habits.ranked(NOW + 1000);
        assert_eq!(ranked.len(), MAX_HABITS);
        // The earliest are the ones forgotten.
        assert!(ranked.iter().all(|ranked| ranked.name != "c0"));
        assert_eq!(ranked[0].name, format!("c{}", MAX_HABITS + 19));
    }

    #[test]
    fn runs_survive_a_round_trip_and_what_is_not_known_is_tolerated() {
        let mut habits = Habits::default();
        habits.note(&command("Save"), NOW);
        habits.note(&tool("Password", "password 20"), NOW);
        let text = serde_json::to_string(&habits).expect("serializes");
        let read: Habits = serde_json::from_str(&text).expect("reads");
        assert_eq!(read, habits);

        let extra = r#"[{"kind":"widget","name":"x","score":9.0,"at":5},
            {"kind":"command","name":"Save","score":2.0,"at":5,"later":1}]"#;
        let read: Habits = serde_json::from_str(extra).expect("tolerates");
        assert_eq!(names(&read, 5), ["Save"]);
        assert_eq!(read.score(Kind::Command, "Save", 5), 2.0);
    }

    #[test]
    fn nothing_run_writes_nothing_worth_keeping() {
        let habits = Habits::default();
        assert_eq!(serde_json::to_string(&habits).expect("serializes"), "[]");
    }

    #[test]
    fn a_hand_edited_file_is_cut_to_the_limit() {
        let habits: Vec<String> = (0..MAX_HABITS + 5)
            .map(|index| format!(r#"{{"kind":"command","name":"c{index}","score":1.0,"at":1}}"#))
            .collect();
        let mut read: Habits =
            serde_json::from_str(&format!("[{}]", habits.join(","))).expect("reads");
        read.truncate();
        assert_eq!(read.ranked(1).len(), MAX_HABITS);
    }

    #[test]
    fn a_run_of_an_unknown_kind_or_without_a_name_is_not_kept() {
        let mut habits = Habits::default();
        habits.note(
            &Used {
                kind: Kind::Unknown,
                name: "x".into(),
                request: String::new(),
            },
            NOW,
        );
        habits.note(&command(""), NOW);
        assert!(habits.is_empty());
    }
}
