//! What the Test Explorer knows about tests: the cases a runner listed, how
//! their last runs went, and the events a run's output turns into.

use std::collections::{HashMap, HashSet};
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
    /// A fixture of the group of tests whose filters begin with the event's
    /// name, such as the `setUpClass` of a class, failed: the tests under it
    /// either could not run (`setup`) or could not be cleaned up after.
    Fixture {
        failure: Failure,
        setup: bool,
    },
    /// The test exists, which the listing did not know: a loop or a table
    /// of cases made it, so that only running the tests tells their names.
    Declared(Box<TestCase>),
    /// The test exists, as for [`Declared`](Self::Declared), but from a tool
    /// that tells the tests as they run: a run of some tests tells only
    /// those, which does not say that the others are gone.
    Found(Box<TestCase>),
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
    /// What a report says of a test it names: that it exists, as `case`.
    pub fn declared(case: TestCase) -> Self {
        Self {
            scope: case.scope.clone(),
            name: case.filter.clone(),
            what: What::Declared(Box::new(case)),
        }
    }

    /// What a run says of a test it ran that the listing did not know.
    pub fn found(case: TestCase) -> Self {
        Self {
            scope: case.scope.clone(),
            name: case.filter.clone(),
            what: What::Found(Box::new(case)),
        }
    }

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
    /// The cases a run found that the listing did not know, by their ids.
    generated: HashSet<String>,
}

impl Suite {
    /// The suite of `cases`, which keeps the outcomes `previous` has of
    /// the same tests, and the tests its runs found that the listing, which
    /// reads the source, cannot know.
    pub fn new(mut cases: Vec<TestCase>, previous: &Self) -> Self {
        let listed: HashSet<String> = cases.iter().map(TestCase::id).collect();
        let found = previous.cases.iter().filter(|case| {
            let id = case.id();
            previous.generated.contains(&id) && !listed.contains(&id)
        });
        cases.extend(found.cloned());
        let generated = previous.generated.clone();
        Self::build(cases, previous, generated)
    }

    /// The suite of `cases` with what `previous` knew of them.
    fn build(mut cases: Vec<TestCase>, previous: &Self, mut generated: HashSet<String>) -> Self {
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
        let ids: HashSet<String> = cases.iter().map(TestCase::id).collect();
        generated.retain(|id| ids.contains(id));
        Self {
            cases,
            outcomes,
            by_filter,
            focus: previous.focus.clone(),
            generated,
        }
    }

    /// The suite with the tests `events` declare that it does not have, and
    /// without the tests it found before in the files they speak of that
    /// they no longer declare; `None` when that changes nothing. A tool that
    /// reports every test of a file tells all the tests a table of cases or
    /// a loop makes, and the tree shows them from then on.
    pub fn with_declared(&self, events: &[Event]) -> Option<Self> {
        let project = self
            .focus
            .as_ref()
            .map(|(_, project)| project.clone())
            .unwrap_or_default();
        let mut declared: Vec<TestCase> = Vec::new();
        let mut ids: HashSet<String> = HashSet::new();
        // The units whose tests the events tell all of.
        let mut complete: HashSet<(&'static str, String, String)> = HashSet::new();
        for event in events {
            let (What::Declared(case) | What::Found(case)) = &event.what else {
                continue;
            };
            let mut case = (**case).clone();
            case.project.clone_from(&project);
            self.like_siblings(&mut case);
            if matches!(event.what, What::Declared(_)) {
                complete.insert((case.runner, case.project.clone(), case.unit.clone()));
            }
            if ids.insert(case.id()) {
                declared.push(case);
            }
        }
        if declared.is_empty() {
            return None;
        }
        let units: HashSet<(&str, &str, &str)> = complete
            .iter()
            .map(|(runner, project, unit)| (*runner, project.as_str(), unit.as_str()))
            .collect();
        let gone = |case: &TestCase| {
            let id = case.id();
            self.generated.contains(&id)
                && units.contains(&(case.runner, case.project.as_str(), case.unit.as_str()))
                && !ids.contains(&id)
        };
        let mut cases: Vec<TestCase> = self
            .cases
            .iter()
            .filter(|case| !gone(case))
            .cloned()
            .collect();
        let known: HashSet<String> = self.cases.iter().map(TestCase::id).collect();
        let fresh: Vec<TestCase> = declared
            .into_iter()
            .filter(|case| !known.contains(&case.id()))
            .collect();
        if fresh.is_empty() && cases.len() == self.cases.len() {
            return None;
        }
        let mut generated = self.generated.clone();
        generated.extend(fresh.iter().map(TestCase::id));
        cases.extend(fresh);
        Some(Self::build(cases, self, generated))
    }

    /// Puts `case` in the groups its tool's other tests of the project are
    /// in above their own: the tool's, when the folder has several.
    fn like_siblings(&self, case: &mut TestCase) {
        let sibling = self
            .cases
            .iter()
            .find(|other| other.runner == case.runner && other.project == case.project);
        if let Some(Group {
            kind: GroupKind::Tool(tool),
            label,
        }) = sibling.and_then(|other| other.groups.first())
            && !matches!(
                case.groups.first(),
                Some(Group {
                    kind: GroupKind::Tool(_),
                    ..
                })
            )
        {
            case.groups
                .insert(0, Group::new(GroupKind::Tool(tool), label.clone()));
        }
    }

    pub fn cases(&self) -> &[TestCase] {
        &self.cases
    }

    /// The case among those at `indices` that is declared where `key` and
    /// `line` say, in the editor's terms: the one the gutter's item of that
    /// key stands for or, for the tools that tell no key, the one declared
    /// on its line (counted from 0).
    pub fn declared_as(&self, indices: &[usize], key: &str, line: usize) -> Option<usize> {
        let place = |index: &&usize| self.cases[**index].location.as_ref();
        indices
            .iter()
            .find(|index| place(index).is_some_and(|at| at.key.as_deref() == Some(key)))
            .or_else(|| {
                indices.iter().find(|index| {
                    place(index).is_some_and(|at| at.key.is_none() && at.line == line)
                })
            })
            .copied()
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
        if let What::Fixture { failure, setup } = &event.what {
            return self.apply_fixture(&event.name, failure, *setup);
        }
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
            What::Fixture { .. } | What::Declared(_) | What::Found(_) => {}
        }
        *outcome != before
    }

    /// A fixture of the tests whose filters are under `group` failed. Those
    /// that were to run and did not get to fail with it; after a failed clean-up only
    /// the tests that had passed do, the others have their own reasons.
    fn apply_fixture(&mut self, group: &str, failure: &Failure, setup: bool) -> bool {
        let under = format!("{group}.");
        let mut changed = false;
        for (case, outcome) in self.cases.iter().zip(&mut self.outcomes) {
            let here = self
                .focus
                .as_ref()
                .is_none_or(|(runner, project)| case.runner == *runner && case.project == *project);
            let reached = if setup {
                outcome.status == Status::Running
            } else {
                outcome.status == Status::Passed
            };
            if here && reached && case.filter.starts_with(&under) {
                *outcome = Outcome {
                    status: Status::Failed,
                    failure: Some(failure.clone()),
                    ..outcome.clone()
                };
                changed = true;
            }
        }
        changed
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
    fn tests_a_run_found_are_added_without_taking_the_others_away() {
        let made = |name: &str| TestCase {
            runner: "rust",
            groups: Vec::new(),
            name: name.to_owned(),
            project: String::new(),
            unit: "u".to_owned(),
            scope: None,
            filter: name.to_owned(),
            location: None,
        };
        let suite = Suite::new(vec![made("listed")], &Suite::default());
        // Another run tells all of a unit's tests, and the first one of a
        // table is not one of them any more.
        let all = suite
            .with_declared(&[Event::declared(made("one")), Event::declared(made("two"))])
            .expect("tests are added");
        assert_eq!(all.len(), 3);

        // A run of one test tells only that one.
        let some = all
            .with_declared(&[Event::found(made("three"))])
            .expect("a test is added");

        let names: Vec<&str> = some.cases().iter().map(|case| case.name.as_str()).collect();
        assert_eq!(names, ["listed", "one", "three", "two"]);
        // The same test found again changes nothing.
        assert!(some.with_declared(&[Event::found(made("three"))]).is_none());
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
    fn a_failing_fixture_fails_the_tests_it_was_to_run_or_had_passed() {
        let dotted = |class: &str, name: &str| TestCase {
            filter: format!("m.{class}.{name}"),
            ..case("u", "", &[class], name)
        };
        let mut suite = Suite::new(
            vec![
                dotted("A", "one"),
                dotted("A", "two"),
                dotted("B", "one"),
                dotted("B", "two"),
            ],
            &Suite::default(),
        );
        let fixture = |name: &str, setup| Event {
            scope: None,
            name: name.to_owned(),
            what: What::Fixture {
                failure: Failure {
                    message: "boom".to_owned(),
                    place: None,
                },
                setup,
            },
        };
        suite.mark(0..2, Status::Running);
        suite.mark(2..4, Status::Running);
        suite.apply(&finished(None, "m.B.one", Status::Passed));
        suite.apply(&finished(None, "m.B.two", Status::Failed));

        assert!(suite.apply(&fixture("m.A", true)));
        assert!(suite.apply(&fixture("m.B", false)));

        let statuses: Vec<Status> = (0..4).map(|index| suite.status(index)).collect();
        assert_eq!(statuses, [Status::Failed; 4]);
        assert_eq!(
            suite
                .outcome(0)
                .failure
                .as_ref()
                .map(|f| f.message.as_str()),
            Some("boom")
        );
        // The test that failed on its own keeps its own reason.
        assert_eq!(suite.outcome(3).failure, None);
        // A test that did not run is not told it failed.
        suite.mark(0..4, Status::NotRun);
        assert!(!suite.apply(&fixture("m.A", true)));
        assert_eq!(suite.status(0), Status::NotRun);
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

    fn declared(unit: &str, name: &str) -> Event {
        Event::declared(case(unit, "", &["t"], name))
    }

    fn names(suite: &Suite) -> Vec<&str> {
        suite
            .cases()
            .iter()
            .map(|case| case.name.as_str())
            .collect()
    }

    #[test]
    fn a_run_adds_the_tests_the_listing_did_not_know_and_keeps_what_it_knew() {
        let mut suite = Suite::new(vec![case("c", "", &["t"], "x")], &Suite::default());
        suite.apply(&finished(None, "t::x", Status::Passed));
        let events = [declared("c", "x"), declared("c", "y (1)")];

        let found = suite.with_declared(&events).expect("a new test");

        assert_eq!(names(&found), ["x", "y (1)"]);
        assert_eq!(found.status(0), Status::Passed);
        assert_eq!(found.status(1), Status::NotRun);
        // Nothing is new the second time.
        assert!(found.with_declared(&events).is_none());
    }

    #[test]
    fn a_run_that_knows_every_test_declares_nothing() {
        let suite = Suite::new(vec![case("c", "", &["t"], "x")], &Suite::default());

        assert!(suite.with_declared(&[declared("c", "x")]).is_none());
        assert!(suite.with_declared(&[]).is_none());
    }

    #[test]
    fn the_tests_a_run_found_stay_when_the_listing_is_made_again() {
        let suite = Suite::new(vec![case("c", "", &["t"], "x")], &Suite::default());
        let found = suite
            .with_declared(&[declared("c", "y (1)")])
            .expect("a new test");

        let listed_again = Suite::new(vec![case("c", "", &["t"], "x")], &found);

        assert_eq!(names(&listed_again), ["x", "y (1)"]);
    }

    #[test]
    fn a_test_a_run_found_goes_when_a_later_run_of_its_file_does_not_name_it() {
        let suite = Suite::new(vec![case("c", "", &["t"], "x")], &Suite::default());
        let found = suite
            .with_declared(&[declared("c", "y (1)"), declared("d", "z")])
            .expect("new tests");

        let later = found
            .with_declared(&[declared("c", "x"), declared("c", "y (2)")])
            .expect("a change");

        // `y (1)` is of the file the run told about; `z` is of another.
        assert_eq!(names(&later), ["x", "y (2)", "z"]);
        // A listing that has lost it does not bring it back.
        let listed = Suite::new(vec![case("c", "", &["t"], "x")], &later);
        assert_eq!(names(&listed), ["x", "y (2)", "z"]);
    }

    #[test]
    fn a_test_found_belongs_to_the_project_that_ran_and_the_tools_group() {
        let mut listed = case("c", "", &["t"], "x");
        listed.runner = "jest";
        listed.project = "packages/a".to_owned();
        listed
            .groups
            .insert(0, Group::new(GroupKind::Tool("jest"), "Jest"));
        let mut suite = Suite::new(vec![listed], &Suite::default());
        suite.focus("jest", "packages/a");
        let mut new = case("c", "", &["t"], "y (1)");
        new.runner = "jest";

        let found = suite
            .with_declared(&[Event::declared(new)])
            .expect("a new test");

        let added = found
            .cases()
            .iter()
            .find(|case| case.name == "y (1)")
            .expect("the test");
        assert_eq!(added.project, "packages/a");
        assert_eq!(added.groups[0].kind, GroupKind::Tool("jest"));
        assert_eq!(found.status(0), Status::NotRun);
        // Its events find it.
        let mut found = found;
        found.apply(&Event {
            scope: None,
            name: "t::y (1)".to_owned(),
            what: What::Finished(Status::Failed),
        });
        assert_eq!(found.counts().failed, 1);
    }

    #[test]
    fn the_case_of_a_gutter_item_is_found_by_its_key_or_else_its_line() {
        let at = |line, key: Option<&str>| Location {
            file: PathBuf::from("a.rb"),
            line,
            key: key.map(str::to_owned),
        };
        let mut keyed = case("a", "", &["MathTest"], "test_adds");
        keyed.location = Some(at(1, Some("test:MathTest::test_adds")));
        let mut plain = case("a", "", &["spec"], "adds");
        plain.location = Some(at(5, None));
        let suite = Suite::new(vec![keyed, plain], &Suite::default());
        let all = [0, 1];
        let name = |found: Option<usize>| found.map(|index| suite.cases()[index].name.as_str());

        assert_eq!(
            name(suite.declared_as(&all, "test:MathTest::test_adds", 9)),
            Some("test_adds")
        );
        assert_eq!(name(suite.declared_as(&all, "test:x", 5)), Some("adds"));
        assert_eq!(name(suite.declared_as(&all, "test:x", 6)), None);
        assert_eq!(suite.declared_as(&[], "test:x", 5), None);
    }

    #[test]
    fn a_run_that_declares_thousands_of_tests_is_taken_in_without_comparing_each_pair() {
        let known: Vec<TestCase> = (0..2_000)
            .map(|n| case("c", "", &["t"], &format!("known {n}")))
            .collect();
        let suite = Suite::new(known.clone(), &Suite::default());
        // The tests the listing knew, and 8,000 more that a table of cases makes, each said twice.
        let events: Vec<Event> = (0..8_000)
            .map(|n| declared("c", &format!("made {n}")))
            .chain(known.into_iter().map(Event::declared))
            .chain((0..8_000).map(|n| declared("c", &format!("made {n}"))))
            .collect();

        let started = std::time::Instant::now();
        let found = suite.with_declared(&events).expect("new tests");
        let took = started.elapsed();
        eprintln!("10,000 declared tests, twice: {took:?}");

        assert_eq!(found.len(), 10_000);
        assert!(took < Duration::from_secs(2), "{took:?}");
    }
}
