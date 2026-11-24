//! What the Test Explorer knows about tests: the cases a runner listed, how
//! their last runs went, and the events a run's output turns into.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

/// How the last run of a test went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Status {
    #[default]
    NotRun,
    Running,
    Passed,
    Failed,
    /// Ignored, skipped or expected to fail.
    Skipped,
}

/// A place in a file, as a tool printed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    /// The path as printed, relative to where the tool ran or absolute.
    pub path: String,
    /// Counted from 1.
    pub line: u32,
    /// Counted from 1.
    pub column: u32,
}

/// Why a test failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub message: String,
    /// Where the test panicked or the assertion stood, when the output says.
    pub place: Option<Place>,
}

/// What a group in the tree stands for, which picks its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum GroupKind {
    /// A test tool, when the folder has tests of several: the tool's id,
    /// which picks its icon.
    Tool(&'static str),
    /// A package of the project: a Cargo package, a runner's project.
    Package,
    /// A file, or the crate root a test binary starts in.
    File,
    /// A module, a class, a block of tests.
    Module,
}

/// One level of the tree above a test. Groups sort by their labels without
/// regard to case, so `JUnit` is listed with the other J's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub label: String,
    pub kind: GroupKind,
}

impl Ord for Group {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        fn lower(label: &str) -> impl Iterator<Item = u8> + '_ {
            label.bytes().map(|byte| byte.to_ascii_lowercase())
        }
        lower(&self.label)
            .cmp(lower(&other.label))
            .then_with(|| self.label.cmp(&other.label))
            .then_with(|| self.kind.cmp(&other.kind))
    }
}

impl PartialOrd for Group {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Group {
    pub fn new(kind: GroupKind, label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            kind,
        }
    }
}

/// Where a test is declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Location {
    pub file: PathBuf,
    /// Counted from 0.
    pub line: usize,
    /// The key the editor's gutter knows the test by, when it found it.
    pub key: Option<String>,
}

/// A test a runner listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TestCase {
    /// The id of the runner that lists it and runs it.
    pub runner: &'static str,
    /// The groups above it, outermost first.
    pub groups: Vec<Group>,
    /// Its own name in the tree.
    pub name: String,
    /// The folder of the project the tool found it in, relative to the
    /// folder the tests are listed for and written with `/`: empty for the
    /// folder itself. Which of several projects of one tool it is run in.
    pub project: String,
    /// What it is run together with: the Cargo package, for instance.
    pub unit: String,
    /// What tells a test binary from another of the same package.
    pub scope: Option<String>,
    /// The name the runner selects it by.
    pub filter: String,
    pub location: Option<Location>,
}

impl TestCase {
    /// What names the case across discoveries.
    pub fn id(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}",
            self.runner,
            self.project,
            self.unit,
            self.scope.as_deref().unwrap_or_default(),
            self.filter
        )
    }

    /// The groups' names and its own, joined for a person to read and search.
    pub fn full_name(&self) -> String {
        self.groups
            .iter()
            .map(|group| group.label.as_str())
            .chain(std::iter::once(self.name.as_str()))
            .collect::<Vec<_>>()
            .join(" › ")
    }
}

/// What a run found out about one test.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Outcome {
    pub status: Status,
    pub took: Option<Duration>,
    pub failure: Option<Failure>,
}

/// What a line of a run's output says about a test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum What {
    Finished(Status),
    Failure(Failure),
    Took(Duration),
}

/// A statement about the test `name`, as the runner's output names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Event {
    /// Which of several test binaries it came from, when the output says.
    pub scope: Option<String>,
    pub name: String,
    pub what: What,
}

impl Event {
    /// What a test that ended says: the status, how long it took and, for a
    /// failure, why.
    pub fn ended(
        name: impl Into<String>,
        status: Status,
        took: Option<Duration>,
        failure: Option<Failure>,
    ) -> Vec<Self> {
        let name = name.into();
        let event = |what| Self {
            scope: None,
            name: name.clone(),
            what,
        };
        let mut events = vec![event(What::Finished(status))];
        events.extend(took.map(|took| event(What::Took(took))));
        events.extend(failure.map(|failure| event(What::Failure(failure))));
        events
    }
}

/// Every test listed, and how their last runs went.
#[derive(Default)]
pub(crate) struct Suite {
    cases: Vec<TestCase>,
    outcomes: Vec<Outcome>,
    /// Cases by the name their runner selects them with.
    by_filter: HashMap<String, Vec<usize>>,
    /// The tool and project whose command is running: the events its output
    /// gives are about the tests of that project.
    focus: Option<(&'static str, String)>,
}

impl Suite {
    /// The suite of `cases`, which keeps the outcomes `previous` has of
    /// the same tests.
    pub fn new(mut cases: Vec<TestCase>, previous: &Self) -> Self {
        cases.sort_by(|a, b| (&a.groups, &a.name, &a.scope).cmp(&(&b.groups, &b.name, &b.scope)));
        let known: HashMap<String, &Outcome> = previous
            .cases
            .iter()
            .zip(&previous.outcomes)
            .map(|(case, outcome)| (case.id(), outcome))
            .collect();
        let outcomes = cases
            .iter()
            .map(|case| {
                known
                    .get(&case.id())
                    .map_or_else(Outcome::default, |o| (*o).clone())
            })
            .collect();
        let mut by_filter: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, case) in cases.iter().enumerate() {
            by_filter
                .entry(case.filter.clone())
                .or_default()
                .push(index);
        }
        Self {
            cases,
            outcomes,
            by_filter,
            focus: None,
        }
    }

    pub fn cases(&self) -> &[TestCase] {
        &self.cases
    }

    pub fn len(&self) -> usize {
        self.cases.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cases.is_empty()
    }

    pub fn outcome(&self, index: usize) -> &Outcome {
        &self.outcomes[index]
    }

    pub fn status(&self, index: usize) -> Status {
        self.outcomes[index].status
    }

    /// The case an event is about: the one `name` selects, in the binary
    /// the event names or, failing that, the only one.
    fn find(&self, event: &Event) -> Option<usize> {
        let candidates: Vec<usize> = self
            .by_filter
            .get(&event.name)?
            .iter()
            .copied()
            .filter(|index| {
                let case = &self.cases[*index];
                self.focus.as_ref().is_none_or(|(runner, project)| {
                    case.runner == *runner && case.project == *project
                })
            })
            .collect();
        if let Some(scope) = &event.scope
            && let Some(found) = candidates
                .iter()
                .find(|index| self.cases[**index].scope.as_deref() == Some(scope))
        {
            return Some(*found);
        }
        match candidates.as_slice() {
            [only] => Some(*only),
            _ => None,
        }
    }

    /// The command of `runner` in `project` runs: what its output says is
    /// about the tests of that project.
    pub fn focus(&mut self, runner: &'static str, project: &str) {
        self.focus = Some((runner, project.to_owned()));
    }

    /// Takes in what a run's output said. Returns whether anything changed.
    pub fn apply(&mut self, event: &Event) -> bool {
        let Some(index) = self.find(event) else {
            return false;
        };
        let outcome = &mut self.outcomes[index];
        let before = outcome.clone();
        match &event.what {
            // Tools that select tests by name report the others as skipped,
            // which says nothing of them: only the tests of the run count.
            What::Finished(Status::Skipped) if outcome.status != Status::Running => {}
            What::Finished(status) => {
                outcome.status = *status;
                if *status != Status::Failed {
                    outcome.failure = None;
                }
            }
            What::Failure(failure) => {
                outcome.status = Status::Failed;
                outcome.failure = Some(failure.clone());
            }
            What::Took(took) => outcome.took = Some(*took),
        }
        *outcome != before
    }

    /// Sets `status` on the cases at `indices`, forgetting their old
    /// failures and times.
    pub fn mark(&mut self, indices: impl IntoIterator<Item = usize>, status: Status) {
        for index in indices {
            self.outcomes[index] = Outcome {
                status,
                ..Outcome::default()
            };
        }
    }

    /// A run ended: what it left running did not get to report.
    pub fn settle(&mut self) -> bool {
        self.focus = None;
        let mut changed = false;
        for outcome in &mut self.outcomes {
            if outcome.status == Status::Running {
                *outcome = Outcome::default();
                changed = true;
            }
        }
        changed
    }

    /// The indices of the cases that last failed.
    pub fn failed(&self) -> Vec<usize> {
        (0..self.cases.len())
            .filter(|index| self.outcomes[*index].status == Status::Failed)
            .collect()
    }

    /// How many cases are in each status.
    pub fn counts(&self) -> Counts {
        Counts::of(self.outcomes.iter().map(|outcome| outcome.status))
    }
}

/// How many tests are in each status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Counts {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    pub running: usize,
}

impl Counts {
    pub fn of(statuses: impl IntoIterator<Item = Status>) -> Self {
        let mut counts = Self::default();
        for status in statuses {
            counts.total += 1;
            match status {
                Status::Passed => counts.passed += 1,
                Status::Failed => counts.failed += 1,
                Status::Skipped => counts.skipped += 1,
                Status::Running => counts.running += 1,
                Status::NotRun => {}
            }
        }
        counts
    }

    /// The status a group of tests shows: running while any runs, failed
    /// while any failed, passed when every test that ran passed.
    pub fn status(&self) -> Status {
        if self.running > 0 {
            Status::Running
        } else if self.failed > 0 {
            Status::Failed
        } else if self.passed > 0 {
            Status::Passed
        } else if self.skipped > 0 && self.skipped == self.total {
            Status::Skipped
        } else {
            Status::NotRun
        }
    }

    /// How many ran to an end.
    pub fn done(&self) -> usize {
        self.passed + self.failed + self.skipped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn case(unit: &str, scope: &str, groups: &[&str], name: &str) -> TestCase {
        TestCase {
            runner: "rust",
            groups: groups
                .iter()
                .map(|label| Group::new(GroupKind::Module, *label))
                .collect(),
            name: name.to_owned(),
            project: String::new(),
            unit: unit.to_owned(),
            scope: (!scope.is_empty()).then(|| scope.to_owned()),
            filter: format!("{}::{name}", groups.join("::")),
            location: None,
        }
    }

    fn finished(scope: Option<&str>, name: &str, status: Status) -> Event {
        Event {
            scope: scope.map(str::to_owned),
            name: name.to_owned(),
            what: What::Finished(status),
        }
    }

    #[test]
    fn events_find_their_case_by_binary_and_name() {
        let mut suite = Suite::new(
            vec![
                case("core", "core-aa", &["tests"], "adds"),
                case("core", "core-bb", &["tests"], "adds"),
            ],
            &Suite::default(),
        );

        assert!(suite.apply(&finished(Some("core-bb"), "tests::adds", Status::Failed)));

        assert_eq!(suite.status(0), Status::NotRun);
        assert_eq!(suite.status(1), Status::Failed);
        // Which binary is not known: the name alone cannot tell.
        assert!(!suite.apply(&finished(None, "tests::adds", Status::Passed)));
    }

    #[test]
    fn a_name_that_only_one_case_has_needs_no_binary() {
        let mut suite = Suite::new(
            vec![case("core", "core-aa", &["tests"], "adds")],
            &Suite::default(),
        );

        assert!(suite.apply(&finished(None, "tests::adds", Status::Passed)));
        assert_eq!(suite.status(0), Status::Passed);
        assert!(!suite.apply(&finished(None, "tests::unknown", Status::Passed)));
    }

    #[test]
    fn tests_left_out_of_a_run_keep_their_outcome_when_the_tool_calls_them_skipped() {
        let mut suite = Suite::new(
            vec![case("c", "", &["t"], "x"), case("c", "", &["t"], "y")],
            &Suite::default(),
        );
        suite.apply(&finished(None, "t::y", Status::Passed));
        suite.mark([0], Status::Running);

        suite.apply(&finished(None, "t::x", Status::Skipped));
        suite.apply(&finished(None, "t::y", Status::Skipped));

        assert_eq!(suite.status(0), Status::Skipped);
        assert_eq!(suite.status(1), Status::Passed);
    }

    #[test]
    fn a_failure_marks_the_test_failed_and_a_pass_clears_it() {
        let mut suite = Suite::new(vec![case("c", "", &["t"], "x")], &Suite::default());
        let failure = Failure {
            message: "left != right".to_owned(),
            place: None,
        };
        suite.apply(&Event {
            scope: None,
            name: "t::x".to_owned(),
            what: What::Failure(failure.clone()),
        });
        assert_eq!(suite.outcome(0).failure.as_ref(), Some(&failure));

        suite.apply(&finished(None, "t::x", Status::Passed));
        assert_eq!(suite.outcome(0).failure, None);
    }

    #[test]
    fn a_new_suite_keeps_what_the_old_one_knew() {
        let mut old = Suite::new(vec![case("c", "", &["t"], "x")], &Suite::default());
        old.apply(&finished(None, "t::x", Status::Passed));

        let new = Suite::new(
            vec![case("c", "", &["t"], "y"), case("c", "", &["t"], "x")],
            &old,
        );

        assert_eq!(new.cases()[0].name, "x");
        assert_eq!(new.status(0), Status::Passed);
        assert_eq!(new.status(1), Status::NotRun);
    }

    #[test]
    fn what_a_run_left_running_is_settled_as_not_run() {
        let mut suite = Suite::new(
            vec![case("c", "", &["t"], "x"), case("c", "", &["t"], "y")],
            &Suite::default(),
        );
        suite.mark([0, 1], Status::Running);
        suite.apply(&finished(None, "t::x", Status::Passed));

        assert!(suite.settle());

        assert_eq!(suite.status(0), Status::Passed);
        assert_eq!(suite.status(1), Status::NotRun);
        assert!(!suite.settle());
    }

    #[test]
    fn groups_sort_by_their_labels_whatever_the_case() {
        let mut groups = [
            Group::new(GroupKind::Tool("cargo"), "cargo test"),
            Group::new(GroupKind::Tool("junit"), "JUnit"),
            Group::new(GroupKind::Tool("jest"), "Jest"),
            Group::new(GroupKind::Tool("net"), ".NET"),
        ];

        groups.sort();

        let labels: Vec<&str> = groups.iter().map(|group| group.label.as_str()).collect();
        assert_eq!(labels, [".NET", "cargo test", "Jest", "JUnit"]);
    }

    #[test]
    fn a_group_shows_the_worst_of_its_tests() {
        let counts = |statuses: &[Status]| Counts::of(statuses.iter().copied()).status();

        assert_eq!(counts(&[Status::Passed, Status::Failed]), Status::Failed);
        assert_eq!(counts(&[Status::Passed, Status::Running]), Status::Running);
        assert_eq!(counts(&[Status::Passed, Status::NotRun]), Status::Passed);
        assert_eq!(counts(&[Status::Skipped, Status::Skipped]), Status::Skipped);
        assert_eq!(counts(&[Status::Skipped, Status::NotRun]), Status::NotRun);
        assert_eq!(counts(&[]), Status::NotRun);
    }
}
