//! What the Test Explorer needs of a test tool, and the tools it knows.
//!
//! A [`TestRunner`] lists the tests of a folder, builds the command that
//! runs some of them and reads that command's output. Everything else, the
//! tree, the statuses, the terminal the command runs in, is the same for
//! every tool.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::model::{Event, Suite, TestCase};
use super::{pytest, rust};
use crate::tasks::Task;

/// The tests a run covers.
pub(crate) struct Selection<'a> {
    pub cases: Vec<&'a TestCase>,
    /// Whether they are every test of the units they belong to, so that
    /// the command needs no names.
    pub whole: bool,
    /// Whether they are every test the runner listed.
    pub everything: bool,
}

/// A test tool.
pub(crate) trait TestRunner: Sync {
    /// What names the tool in [`TestCase::runner`] and in settings.
    fn id(&self) -> &'static str;

    /// What the tool is called to a person.
    fn label(&self) -> &'static str;

    /// Whether the folder at `root` has tests for this tool. Looks at a few
    /// files only.
    fn detects(&self, root: &Path) -> bool;

    /// Lists the tests under `root`, with where they are declared. Runs the
    /// tool, so it belongs on a background thread, and gives up with
    /// `Err("Stopped")` once `stop` is set.
    fn discover(&self, root: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, String>;

    /// The command that runs `selection`.
    fn command(&self, root: &Path, selection: &Selection<'_>) -> Task;

    /// A reader for the output of one run of that command.
    fn parser(&self) -> Box<dyn OutputParser>;
}

/// Reads a run's output line by line.
pub(crate) trait OutputParser: Send {
    /// Takes one line, without its line ending, and says what it tells.
    fn feed(&mut self, line: &str) -> Vec<Event>;

    /// The output ended: what the parser held back.
    fn finish(&mut self) -> Vec<Event>;
}

/// The tools the Test Explorer knows, in the order their tests are listed.
pub(crate) fn all() -> [&'static dyn TestRunner; 2] {
    [&rust::CargoTest, &pytest::Pytest]
}

/// The tool called `id`.
pub(crate) fn by_id(id: &str) -> Option<&'static dyn TestRunner> {
    all().into_iter().find(|runner| runner.id() == id)
}

/// The tools that have tests under `root`.
pub(crate) fn detected(root: &Path) -> Vec<&'static dyn TestRunner> {
    all()
        .into_iter()
        .filter(|runner| runner.detects(root))
        .collect()
}

/// The cases of a suite, at `cases`, that one tool runs in one command.
pub(crate) struct Batch {
    pub runner: &'static str,
    pub cases: Vec<usize>,
    /// Whether they are every test of the units they belong to.
    pub whole: bool,
    /// Whether they are every test the tool listed.
    pub everything: bool,
}

/// Splits the cases at `indices` of `suite` into the commands that run them:
/// one for each tool, in the order the tools first appear.
pub(crate) fn batches(suite: &Suite, indices: &[usize]) -> Vec<Batch> {
    let mut units: HashMap<(&str, &str), usize> = HashMap::new();
    for case in suite.cases() {
        *units.entry((case.runner, case.unit.as_str())).or_default() += 1;
    }
    let mut order: Vec<&'static str> = Vec::new();
    for index in indices {
        let runner = suite.cases()[*index].runner;
        if !order.contains(&runner) {
            order.push(runner);
        }
    }
    order
        .into_iter()
        .map(|runner| {
            let cases: Vec<usize> = indices
                .iter()
                .copied()
                .filter(|index| suite.cases()[*index].runner == runner)
                .collect();
            let mut chosen: HashMap<&str, usize> = HashMap::new();
            for index in &cases {
                *chosen
                    .entry(suite.cases()[*index].unit.as_str())
                    .or_default() += 1;
            }
            let whole = chosen
                .iter()
                .all(|(unit, count)| units.get(&(runner, *unit)) == Some(count));
            let known: HashSet<&str> = units
                .keys()
                .filter(|(of, _)| *of == runner)
                .map(|(_, unit)| *unit)
                .collect();
            let everything = whole && chosen.len() == known.len();
            Batch {
                runner,
                cases,
                whole,
                everything,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(runner: &'static str, unit: &str, name: &str) -> TestCase {
        TestCase {
            runner,
            groups: Vec::new(),
            name: name.to_owned(),
            unit: unit.to_owned(),
            scope: None,
            filter: name.to_owned(),
            location: None,
        }
    }

    /// A suite whose cases sort as they are written.
    fn suite() -> Suite {
        Suite::new(
            vec![
                case("cargo", "a", "t1"),
                case("cargo", "a", "t2"),
                case("cargo", "b", "t3"),
                case("pytest", "pytest", "t4"),
            ],
            &Suite::default(),
        )
    }

    #[test]
    fn everything_is_one_batch_for_each_tool() {
        let batches = batches(&suite(), &[0, 1, 2, 3]);

        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].runner, "cargo");
        assert_eq!(batches[0].cases, [0, 1, 2]);
        assert!(batches[0].whole && batches[0].everything);
        assert_eq!(batches[1].runner, "pytest");
        assert!(batches[1].everything);
    }

    #[test]
    fn a_unit_run_whole_is_not_everything_of_its_tool() {
        let batches = batches(&suite(), &[0, 1]);

        assert_eq!(batches.len(), 1);
        assert!(batches[0].whole);
        assert!(!batches[0].everything);
    }

    #[test]
    fn some_tests_of_a_unit_are_not_whole() {
        let batches = batches(&suite(), &[0, 2]);

        assert!(!batches[0].whole);
        assert!(!batches[0].everything);
    }

    #[test]
    fn no_cases_make_no_batches() {
        assert!(batches(&suite(), &[]).is_empty());
    }

    #[test]
    fn a_tool_is_found_by_its_id() {
        for runner in all() {
            assert_eq!(by_id(runner.id()).map(TestRunner::id), Some(runner.id()));
        }
        assert!(by_id("nothing").is_none());
    }
}
