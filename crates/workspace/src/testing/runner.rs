//! What the Test Explorer needs of a test tool, and the tools it knows.
//!
//! A [`TestRunner`] lists the tests of a folder, builds the command that
//! runs some of them and reads that command's output. Everything else, the
//! tree, the statuses, the terminal the command runs in, is the same for
//! every tool.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::model::{Event, Group, GroupKind, Suite, TestCase};
use super::walk;
use super::{
    bun, dart, deno, dotnet, elixir, go, java, jest, mocha, node_test, php, playwright, pytest,
    ruby, rust, swift, unittest, vitest,
};
use crate::tasks::{MatcherKind, Source, Task};

/// The tests a run covers.
pub(crate) struct Selection<'a> {
    pub cases: Vec<&'a TestCase>,
    /// Whether they are every test of the units they belong to, so that
    /// the command needs no names.
    pub whole: bool,
    /// Whether they are every test the runner listed in the project.
    pub everything: bool,
}

/// The task that runs `command` with `args` for the Test Explorer, named
/// after the tool. Its output is read by the tool's [`OutputParser`], not
/// by a problem matcher.
pub(crate) fn task(label: &str, command: impl Into<String>, args: Vec<String>) -> Task {
    Task {
        source: Source::Test,
        name: label.to_owned(),
        command: command.into(),
        args,
        cwd: None,
        env: Vec::new(),
        group: None,
        default: false,
        matcher: MatcherKind::None,
        scope: None,
    }
}

/// Why a tool could not list its tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Error {
    /// The tool is not installed: the text says how to get it.
    Missing(String),
    /// The tool ran and failed, or could not run.
    Failed(String),
}

impl Error {
    /// What to tell a person.
    pub fn message(&self) -> &str {
        match self {
            Self::Missing(text) | Self::Failed(text) => text,
        }
    }

    /// For a tool that is not installed, `hint` in place of the plain
    /// statement that it was not found.
    pub fn hinting(self, hint: impl Into<String>) -> Self {
        match self {
            Self::Missing(_) => Self::Missing(hint.into()),
            failed @ Self::Failed(_) => failed,
        }
    }
}

impl From<String> for Error {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

/// How the tests of a tool are debugged: by which of Vireo's debug adapters, and what the
/// debugger starts. A tool with none has no Debug button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Debugger {
    /// The test executables Cargo builds, under LLDB.
    Cargo,
    /// Python run as `python -m <module>`, under debugpy.
    PythonModule(&'static str),
    /// The script of a Node package that the project installed, under js-debug. The tests
    /// run in the process of the debugger, so that a test is not left to a worker that
    /// the debugger does not follow, and does not time out while it waits at a breakpoint:
    /// `in_process` is what the tool is told for that.
    NodePackage {
        package: &'static str,
        bin: &'static str,
        in_process: &'static [&'static str],
    },
    /// The build tool's test task, which Vireo's debugger of the Java machine joins.
    Jvm,
    /// The tests of one Go package, which Delve builds and runs.
    Delve,
    /// Node's own test runner, which js-debug follows into the process of each test file.
    NodeTest,
    /// `deno test`, which js-debug attaches to through the inspector of Deno.
    Deno,
}

impl Debugger {
    /// Whether one debug run follows `cases`, which are of one tool and one project: the tests
    /// of a Rust or Go project are in several executables, which are debugged one after the
    /// other, but the tests of two projects are not one run.
    pub(crate) fn follows(cases: &[TestCase]) -> bool {
        let Some(first) = cases.first() else {
            return false;
        };
        cases
            .iter()
            .all(|case| case.runner == first.runner && case.project == first.project)
    }

    /// Whether the tests `first` and `other`, of one tool and project, are run by one debug
    /// session: a Rust session runs one test executable, which holds the tests of one crate of
    /// one package, and a Go session the tests of one package.
    pub(crate) fn shares_session(self, first: &TestCase, other: &TestCase) -> bool {
        match self {
            Self::Cargo => first.unit == other.unit && crate_of(first) == crate_of(other),
            Self::Delve => first.unit == other.unit,
            _ => true,
        }
    }

    /// Whether what the program prints in a debug session is what the tool's own run prints,
    /// so that the tests' outcomes can be read from it: the human output of Rust's test harness
    /// is, and so is what a Go test binary prints with `-test.v`. The other tools write reports
    /// to files.
    pub(crate) fn reports(self) -> bool {
        matches!(self, Self::Cargo | Self::Delve)
    }

    /// The line the tool's own run prints after the tests of `case`'s unit, which a debugger
    /// does not run and which the outcomes before it wait for: `go test` ends a package with
    /// its own line, which says which package the tests were of, and a test binary run by
    /// itself does not print it.
    pub(crate) fn closing_line(self, case: &TestCase) -> Option<String> {
        (self == Self::Delve).then(|| format!("ok  {}  0s", case.unit))
    }
}

/// The file the crate of a Rust test starts in, as the tree names it: the label of its file
/// group.
pub(crate) fn crate_of(case: &TestCase) -> Option<&str> {
    case.groups
        .iter()
        .find(|group| group.kind == GroupKind::File)
        .map(|group| group.label.as_str())
}

/// A test tool.
pub(crate) trait TestRunner: Sync {
    /// What names the tool in [`TestCase::runner`] and in settings.
    fn id(&self) -> &'static str;

    /// What the tool is called to a person.
    fn label(&self) -> &'static str;

    /// The name of a file whose icon stands for the tool, when the folder
    /// has tests of several tools.
    fn icon(&self) -> &'static str;

    /// Whether the folder `dir` is a project of this tool. Looks at a few
    /// files only.
    fn detects(&self, dir: &Path) -> bool;

    /// Lists the tests of the project at `dir`, with where they are
    /// declared. Runs the tool, so it belongs on a background thread, and
    /// gives up with `Err("Stopped")` once `stop` is set.
    fn discover(&self, dir: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, Error>;

    /// The command that runs `selection`, in the project at `dir`.
    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task;

    /// A reader for the output of one run of that command in `dir`, which
    /// reads the files the tool wrote there when the run ends.
    fn parser(&self, dir: &Path) -> Box<dyn OutputParser>;

    /// How the tests are debugged, when one of the debug adapters follows them.
    fn debugger(&self) -> Option<Debugger> {
        None
    }
}

/// Reads a run's output line by line.
pub(crate) trait OutputParser: Send {
    /// Takes one line, without its line ending, and says what it tells.
    fn feed(&mut self, line: &str) -> Vec<Event>;

    /// The output ended: what the parser held back, and what the tool wrote
    /// to its report.
    fn finish(&mut self) -> Vec<Event>;
}

/// The tools the Test Explorer knows, in the order their tests are listed.
const ALL: [&dyn TestRunner; 19] = [
    &rust::CargoTest,
    &pytest::Pytest,
    &unittest::Unittest,
    &vitest::Vitest,
    &jest::Jest,
    &mocha::Mocha,
    &playwright::Playwright,
    &node_test::NodeTest,
    &bun::Bun,
    &deno::Deno,
    &go::GoTest,
    &dotnet::Dotnet,
    &java::Java,
    &php::Phpunit,
    &ruby::Rspec,
    &ruby::Minitest,
    &elixir::Mix,
    &dart::Dart,
    &swift::Swift,
];

/// The tools the Test Explorer knows.
pub(crate) fn all() -> &'static [&'static dyn TestRunner] {
    &ALL
}

/// The tool called `id`.
pub(crate) fn by_id(id: &str) -> Option<&'static dyn TestRunner> {
    all().iter().copied().find(|runner| runner.id() == id)
}

/// A folder one tool runs tests in.
pub(crate) struct Detected {
    pub runner: &'static dyn TestRunner,
    /// The folder relative to the one listed, with `/`; empty for that one.
    pub project: String,
}

/// How deep below the folder projects are looked for.
const PROJECT_DEPTH: usize = 3;

/// The projects of each tool under `root`: the folder itself and those
/// below it, such as the packages of a monorepo. A tool that has a project
/// in a folder covers the folders below it, which it is not asked about.
pub(crate) fn detected(root: &Path) -> Vec<Detected> {
    let mut found: Vec<Detected> = Vec::new();
    for dir in walk::folders(root, PROJECT_DEPTH) {
        let project = walk::relative(root, &dir);
        for runner in all() {
            let covered = found.iter().any(|known| {
                known.runner.id() == runner.id() && is_inside(&project, &known.project)
            });
            if !covered && runner.detects(&dir) {
                found.push(Detected {
                    runner: *runner,
                    project: project.clone(),
                });
            }
        }
    }
    found
}

/// Whether the project folder `inner` is `outer` or below it.
fn is_inside(inner: &str, outer: &str) -> bool {
    outer.is_empty()
        || inner == outer
        || inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// When the cases come from several tools, puts a group of the tool above
/// each so that the tree shows which tool runs what.
pub(crate) fn group_by_tool(cases: &mut [TestCase]) {
    let tools: HashSet<&str> = cases.iter().map(|case| case.runner).collect();
    if tools.len() < 2 {
        return;
    }
    for case in cases {
        if let Some(runner) = by_id(case.runner) {
            case.groups
                .insert(0, Group::new(GroupKind::Tool(runner.id()), runner.label()));
        }
    }
}

/// The cases of a suite, at `cases`, that one tool runs in one command.
pub(crate) struct Batch {
    pub runner: &'static str,
    /// The folder the command runs in, as [`TestCase::project`].
    pub project: String,
    pub cases: Vec<usize>,
    /// Whether they are every test of the units they belong to.
    pub whole: bool,
    /// Whether they are every test the tool listed in the project.
    pub everything: bool,
}

/// Splits the cases at `indices` of `suite` into the commands that run them:
/// one for each tool and project, in the order they first appear.
pub(crate) fn batches(suite: &Suite, indices: &[usize]) -> Vec<Batch> {
    let key = |index: usize| {
        let case = &suite.cases()[index];
        (case.runner, case.project.as_str())
    };
    let mut units: HashMap<(&str, &str, &str), usize> = HashMap::new();
    for case in suite.cases() {
        *units
            .entry((case.runner, case.project.as_str(), case.unit.as_str()))
            .or_default() += 1;
    }
    let mut order: Vec<(&'static str, &str)> = Vec::new();
    for index in indices {
        let of = key(*index);
        if !order.contains(&of) {
            order.push(of);
        }
    }
    order
        .into_iter()
        .map(|(runner, project)| {
            let cases: Vec<usize> = indices
                .iter()
                .copied()
                .filter(|index| key(*index) == (runner, project))
                .collect();
            let mut chosen: HashMap<&str, usize> = HashMap::new();
            for index in &cases {
                *chosen
                    .entry(suite.cases()[*index].unit.as_str())
                    .or_default() += 1;
            }
            let whole = chosen
                .iter()
                .all(|(unit, count)| units.get(&(runner, project, *unit)) == Some(count));
            let known: HashSet<&str> = units
                .keys()
                .filter(|(of, at, _)| (*of, *at) == (runner, project))
                .map(|(_, _, unit)| *unit)
                .collect();
            let everything = whole && chosen.len() == known.len();
            Batch {
                runner,
                project: project.to_owned(),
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

    fn case(runner: &'static str, project: &str, unit: &str, name: &str) -> TestCase {
        TestCase {
            runner,
            groups: Vec::new(),
            name: name.to_owned(),
            project: project.to_owned(),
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
                case("cargo", "", "a", "t1"),
                case("cargo", "", "a", "t2"),
                case("cargo", "", "b", "t3"),
                case("pytest", "", "pytest", "t4"),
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
    fn each_project_of_a_tool_is_a_command_of_its_own() {
        let suite = Suite::new(
            vec![
                case("vitest", "packages/a", "a", "t1"),
                case("vitest", "packages/b", "b", "t2"),
                case("vitest", "packages/b", "b", "t3"),
            ],
            &Suite::default(),
        );

        let batches = batches(&suite, &[0, 1, 2]);

        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].project, "packages/a");
        assert_eq!(batches[1].project, "packages/b");
        assert_eq!(batches[1].cases, [1, 2]);
        assert!(batches.iter().all(|batch| batch.everything));
    }

    #[test]
    fn only_the_tools_that_a_debug_adapter_follows_have_a_debugger() {
        let mut debugged: Vec<&str> = all()
            .iter()
            .filter(|runner| runner.debugger().is_some())
            .map(|runner| runner.id())
            .collect();
        debugged.sort_unstable();

        assert_eq!(
            debugged,
            [
                "cargo",
                "deno",
                "go",
                "java",
                "jest",
                "mocha",
                "node",
                "playwright",
                "pytest",
                "unittest",
                "vitest"
            ]
        );
    }

    #[test]
    fn a_debug_run_follows_the_tests_of_one_project_and_a_session_those_of_one_executable() {
        let in_file = |unit: &str, file: &str| {
            let mut test = case("cargo", "", unit, "t");
            test.groups = vec![
                Group::new(GroupKind::Package, unit),
                Group::new(GroupKind::File, file),
            ];
            test
        };
        let lib = [in_file("a", "src/lib.rs"), in_file("a", "src/lib.rs")];
        let mixed = [in_file("a", "src/lib.rs"), in_file("a", "tests/api.rs")];
        let other = [in_file("a", "src/lib.rs"), in_file("b", "src/lib.rs")];

        for run in [&lib, &mixed, &other] {
            assert!(Debugger::follows(run));
        }
        assert!(!Debugger::follows(&[]));
        // A session runs the tests of a crate of a package.
        assert!(Debugger::Cargo.shares_session(&lib[0], &lib[1]));
        assert!(!Debugger::Cargo.shares_session(&mixed[0], &mixed[1]));
        assert!(!Debugger::Cargo.shares_session(&other[0], &other[1]));
        // The tools that are run in the one process do not care for the files.
        assert!(Debugger::follows(&mixed));
        assert!(Debugger::PythonModule("pytest").shares_session(&mixed[0], &mixed[1]));
        assert!(Debugger::Cargo.reports() && Debugger::Delve.reports());
        assert!(!Debugger::PythonModule("pytest").reports() && !Debugger::Jvm.reports());
        let elsewhere = [
            case("pytest", "", "pytest", "a"),
            case("pytest", "x", "pytest", "b"),
        ];
        assert!(!Debugger::follows(&elsewhere));
    }

    #[test]
    fn a_tool_is_found_by_its_id() {
        for runner in all() {
            assert_eq!(by_id(runner.id()).map(TestRunner::id), Some(runner.id()));
        }
        assert!(by_id("nothing").is_none());
    }

    #[test]
    fn no_two_tools_share_an_id() {
        let ids: HashSet<&str> = all().iter().map(|runner| runner.id()).collect();

        assert_eq!(ids.len(), all().len());
    }

    #[test]
    fn a_folder_below_a_project_belongs_to_it() {
        assert!(is_inside("a/b", "a"));
        assert!(is_inside("a", "a"));
        assert!(is_inside("a", ""));
        assert!(!is_inside("ab", "a"));
        assert!(!is_inside("a", "a/b"));
    }

    #[test]
    fn tools_get_groups_only_when_there_are_several() {
        let mut one = vec![case("cargo", "", "a", "t1")];
        group_by_tool(&mut one);
        assert_eq!(one[0].groups, []);

        let mut two = vec![case("cargo", "", "a", "t1"), case("pytest", "", "p", "t2")];
        group_by_tool(&mut two);
        assert_eq!(two[0].groups[0].kind, GroupKind::Tool("cargo"));
        assert_eq!(two[1].groups[0].label, "pytest");
    }

    #[test]
    fn a_missing_tool_is_told_how_to_be_had() {
        let error = Error::Missing("x was not found".to_owned()).hinting("Install x");
        assert_eq!(error, Error::Missing("Install x".to_owned()));
        let failed = Error::Failed("boom".to_owned()).hinting("Install x");
        assert_eq!(failed.message(), "boom");
    }
}
