//! Python's `unittest`: the tests of a project that does not use pytest.
//!
//! Tests are listed by asking the test loader (`python -c`) for the id of
//! each, `tests.test_math.TestMath.test_adds`. They run with `python -m
//! unittest -v`, which prints a line as each test ends and the failures with
//! their tracebacks at the end.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;

use regex::Regex;

use super::exec::{Options, capture_with};
use super::locate::Finder;
use super::model::{Event, Failure, Group, GroupKind, Place, Status, TestCase, What};
use super::pytest::Pytest;
use super::runner::{self, Debugger, Error, OutputParser, Selection, TestRunner};
use crate::tasks::{Task, ansi};

const ID: &str = "unittest";

/// The most test ids a command carries.
const NAMES_BUDGET: usize = 16_000;

/// The script that prints the id of each test the loader finds in the
/// folder.
const LISTER: &str = concat!(
    "import unittest\n",
    "def flat(suite):\n",
    "    for test in suite:\n",
    "        if isinstance(test, unittest.TestSuite):\n",
    "            yield from flat(test)\n",
    "        else:\n",
    "            yield test\n",
    "for test in flat(unittest.defaultTestLoader.discover('.')):\n",
    "    print(test.id())\n",
);

/// The tests of a project that uses `unittest`.
pub(crate) struct Unittest;

impl TestRunner for Unittest {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "unittest"
    }

    fn icon(&self) -> &'static str {
        "tests.py"
    }

    fn detects(&self, dir: &Path) -> bool {
        // pytest runs `unittest` tests as well, and lists them.
        !Pytest.detects(dir)
            && [dir.to_path_buf(), dir.join("tests"), dir.join("test")]
                .iter()
                .any(|folder| holds_unittest_files(folder))
    }

    fn discover(&self, dir: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let program = python();
        let listed = capture_with(&program, &["-c", LISTER], dir, &Options::listing(), stop)
            .map_err(|error| {
                error.hinting(
                    "Python was not found on the PATH.\nInstall it from https://python.org/downloads.",
                )
            })?;
        let ids: Vec<&str> = listed
            .stdout
            .lines()
            .map(str::trim)
            .filter(|id| id.contains('.') && !id.starts_with("unittest.loader."))
            .collect();
        if ids.is_empty() && !listed.success {
            return Err(Error::Failed(format!(
                "unittest could not load the tests.\n{}",
                listed.said()
            )));
        }
        let mut finder = Finder::new();
        Ok(ids
            .into_iter()
            .map(|id| case_of(id, dir, &mut finder))
            .collect())
    }

    fn command(&self, _: &Path, selection: &Selection<'_>) -> Task {
        let mut args: Vec<String> = ["-m", "unittest", "-v"].map(str::to_owned).to_vec();
        if !selection.whole {
            let ids: Vec<&str> = selection
                .cases
                .iter()
                .map(|case| case.filter.as_str())
                .collect();
            if ids.iter().map(|id| id.len() + 1).sum::<usize>() <= NAMES_BUDGET {
                args.extend(ids.into_iter().map(str::to_owned));
            }
        }
        runner::task(self.label(), python(), args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        Box::new(Report {
            dir: dir.to_path_buf(),
            ..Report::default()
        })
    }

    fn debugger(&self) -> Option<Debugger> {
        Some(Debugger::PythonModule("unittest"))
    }
}

/// The program that runs Python: `python3` where there is one.
fn python() -> String {
    if cfg!(windows) || which::which("python3").is_err() {
        "python".to_owned()
    } else {
        "python3".to_owned()
    }
}

/// How many files of a folder are read to see whether it has `unittest`
/// tests.
const FILES_READ: usize = 20;

/// Whether `folder` has a file called `test*.py` or `*_test.py` that uses
/// `unittest`.
fn holds_unittest_files(folder: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            path.extension().is_some_and(|ext| ext == "py")
                && (name.starts_with("test") || name.ends_with("_test.py"))
        })
        .take(FILES_READ)
        .any(|file| {
            std::fs::read_to_string(file).is_ok_and(|text| {
                text.contains("import unittest") || text.contains("from unittest")
            })
        })
}

/// The case for the test `tests.test_math.TestMath.test_adds`: the module
/// is the file, the class a group and the method the test.
fn case_of(id: &str, dir: &Path, finder: &mut Finder) -> TestCase {
    let mut parts: Vec<&str> = id.split('.').collect();
    let method = parts.pop().unwrap_or(id);
    let class = parts.pop().unwrap_or_default();
    let file = format!("{}.py", parts.join("/"));
    let place = finder.find(
        "Python",
        &dir.join(&file),
        &[class.to_owned(), method.to_owned()],
    );
    TestCase {
        runner: ID,
        groups: vec![
            Group::new(GroupKind::Package, ID),
            Group::new(GroupKind::File, &file),
            Group::new(GroupKind::Module, class),
        ],
        name: method.to_owned(),
        project: String::new(),
        unit: ID.to_owned(),
        scope: None,
        filter: id.to_owned(),
        location: place,
    }
}

/// What a test's line says in `-v` output, after its `...`.
const VERDICT: &str = r"ok|FAIL|ERROR|skipped\b.*|expected failure|unexpected success";

/// `test_adds (tests.test_math.TestMath.test_adds) ... ok`. The line goes on
/// after the dots with what the test printed, or ends there, or, for a test
/// with a docstring, is the name alone and the docstring's first line ends
/// with the dots and the verdict. A `subTest` adds its parameters after the
/// id.
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^\s*(?P<fn>\w+) \((?P<id>[\w.]+)\)(?P<sub> \(.+\))?(?: \.\.\. ?(?P<rest>.*))?$|^(?P<doc>.*) \.\.\. (?P<late>{VERDICT})$"
    ))
    .expect("a valid pattern")
});
/// A line that is a verdict and nothing else, which ends a test that
/// printed.
static VERDICT_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("^(?:{VERDICT})$")).expect("a valid pattern"));
static SECTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:FAIL|ERROR): (?P<fn>\w+) \((?P<id>[\w.]+)\)(?: \(.*\))?$")
        .expect("a valid pattern")
});
static FRAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*File "(?P<path>.+)", line (?P<line>\d+)"#).expect("a valid pattern")
});

/// The status a verdict of `-v` output stands for.
fn status_of(verdict: &str) -> Status {
    match verdict {
        "ok" | "unexpected success" => Status::Passed,
        "FAIL" | "ERROR" => Status::Failed,
        _ => Status::Skipped,
    }
}

/// The fixtures whose failure `unittest` tells like a test's, by a line and a
/// section named after them and the class or module they are of.
const FIXTURES: [&str; 4] = [
    "setUpClass",
    "tearDownClass",
    "setUpModule",
    "tearDownModule",
];

/// A failure section being read.
struct Section {
    /// What failed: a test, or a fixture of a class or a module.
    what: String,
    id: String,
    lines: Vec<String>,
}

/// Reads the output of `python -m unittest -v`.
#[derive(Default)]
struct Report {
    dir: std::path::PathBuf,
    section: Option<Section>,
    /// The test whose line has no verdict yet: it printed, or has a
    /// docstring.
    waiting: Option<String>,
    /// The tests a failure was told of, so that the first of a test with
    /// several failing sub-tests stays.
    failed: std::collections::HashSet<String>,
}

impl OutputParser for Report {
    fn feed(&mut self, raw: &str) -> Vec<Event> {
        let line = ansi::strip(raw);
        let line = line.trim_end();
        let mut events = Vec::new();
        if line.starts_with("====") || line.starts_with("Ran ") {
            self.close(&mut events);
        }
        if let Some(found) = SECTION.captures(line) {
            self.close(&mut events);
            self.section = Some(Section {
                what: found["fn"].to_owned(),
                id: found["id"].to_owned(),
                lines: Vec::new(),
            });
        } else if let Some(section) = &mut self.section {
            section.lines.push(line.to_owned());
        } else {
            self.result(line, &mut events);
        }
        events
    }

    fn finish(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        self.close(&mut events);
        events
    }
}

impl Report {
    /// A line outside the failures: it may tell how a test ended.
    fn result(&mut self, line: &str, events: &mut Vec<Event>) {
        if let Some(found) = HEADER.captures(line) {
            // A fixture that failed ends on its line, and its section tells why.
            if found
                .name("fn")
                .is_some_and(|name| FIXTURES.contains(&name.as_str()))
            {
                return;
            }
            if let (Some(doc), Some(late)) = (found.name("doc"), found.name("late"))
                && let Some(id) = self.waiting.take()
                && !doc.as_str().is_empty()
            {
                events.extend(Event::ended(id, status_of(late.as_str()), None, None));
                return;
            }
            let Some(id) = found.name("id").map(|id| id.as_str().to_owned()) else {
                return;
            };
            let verdict = found
                .name("rest")
                .map(|rest| rest.as_str())
                .filter(|rest| VERDICT_LINE.is_match(rest));
            if found.name("sub").is_some() {
                // A failing sub-test fails its test, which prints no verdict.
                if let Some(verdict) =
                    verdict.filter(|verdict| status_of(verdict) == Status::Failed)
                {
                    events.extend(Event::ended(id, status_of(verdict), None, None));
                }
            } else if let Some(verdict) = verdict {
                self.waiting = None;
                events.extend(Event::ended(id, status_of(verdict), None, None));
            } else {
                self.waiting = Some(id);
            }
        } else if VERDICT_LINE.is_match(line)
            && let Some(id) = self.waiting.take()
        {
            events.extend(Event::ended(id, status_of(line), None, None));
        }
    }

    /// Ends the failure section being read, if any.
    fn close(&mut self, events: &mut Vec<Event>) {
        let Some(section) = self.section.take() else {
            return;
        };
        let mut failure = failure(&section.lines, &self.dir);
        let fixture = FIXTURES.contains(&section.what.as_str());
        let key = if fixture {
            format!("{} {}", section.what, section.id)
        } else {
            section.id.clone()
        };
        if !self.failed.insert(key) {
            return;
        }
        let what = if fixture {
            // The tests of the class or the module are what it failed.
            failure.message = format!("{} failed\n{}", section.what, failure.message);
            What::Fixture {
                failure,
                setup: section.what.starts_with("setUp"),
            }
        } else {
            What::Failure(failure)
        };
        events.push(Event {
            scope: None,
            name: section.id,
            what,
        });
    }
}

/// Why a test failed, by its traceback: the lines at the left margin are the
/// exception, and the last frame of the project's own code is where it
/// stood.
fn failure(lines: &[String], dir: &Path) -> Failure {
    let message: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|line| {
            !line.is_empty()
                && !line.starts_with(char::is_whitespace)
                && !line.starts_with("Traceback (")
                && !line.starts_with("----")
        })
        .collect();
    let frames: HashMap<usize, Place> = lines
        .iter()
        .enumerate()
        .filter_map(|(at, line)| {
            let found = FRAME.captures(line)?;
            let path = found["path"].to_owned();
            let own =
                !path.contains("site-packages") && !path.replace('\\', "/").contains("/unittest/");
            own.then(|| {
                (
                    at,
                    Place {
                        path,
                        line: found["line"].parse().unwrap_or(1),
                        column: 1,
                    },
                )
            })
        })
        .collect();
    let place = frames
        .into_iter()
        .max_by_key(|(at, _)| *at)
        .map(|(_, place)| super::place::within(place, dir));
    Failure {
        message: if message.is_empty() {
            "The test failed.".to_owned()
        } else {
            message.join("\n")
        },
        place,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: &str = include_str!("fixtures/unittest-output.txt");

    #[test]
    fn an_id_is_a_module_a_class_and_a_method() {
        let case = case_of(
            "tests.test_math.TestMath.test_adds",
            Path::new("/work/ut"),
            &mut Finder::new(),
        );

        assert_eq!(case.filter, "tests.test_math.TestMath.test_adds");
        assert_eq!(case.name, "test_adds");
        let labels: Vec<&str> = case.groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(labels, ["unittest", "tests/test_math.py", "TestMath"]);
    }

    #[test]
    fn each_test_is_told_as_it_ends_and_each_failure_with_its_traceback() {
        let mut report = Report {
            dir: "/work/ut".into(),
            ..Report::default()
        };

        let mut events: Vec<Event> = OUTPUT.lines().flat_map(|line| report.feed(line)).collect();
        events.extend(report.finish());

        let finished: Vec<(&str, Status)> = events
            .iter()
            .filter_map(|event| match &event.what {
                What::Finished(status) => Some((event.name.as_str(), *status)),
                _ => None,
            })
            .collect();
        assert_eq!(
            finished,
            [
                ("tests.test_math.TestMath.test_adds", Status::Passed),
                ("tests.test_math.TestMath.test_errors", Status::Failed),
                ("tests.test_math.TestMath.test_fails", Status::Failed),
                ("tests.test_math.TestMath.test_skipped", Status::Skipped),
                ("tests.test_math.TestText.test_trims", Status::Passed),
            ]
        );
        let failures: Vec<(&str, &Failure)> = events
            .iter()
            .filter_map(|event| match &event.what {
                What::Failure(failure) => Some((event.name.as_str(), failure)),
                _ => None,
            })
            .collect();
        assert_eq!(failures.len(), 2);
        assert_eq!(failures[0].0, "tests.test_math.TestMath.test_errors");
        assert_eq!(failures[0].1.message, "ValueError: boom");
        assert_eq!(failures[0].1.place.as_ref().map(|p| p.line), Some(15));
        assert_eq!(failures[1].1.message, "AssertionError: 2 != 3");
        assert_eq!(failures[1].1.place.as_ref().map(|p| p.line), Some(8));
    }

    /// What Python 3.15 printed for tests with a docstring, that print,
    /// whose sub-tests fail and that are skipped or expected to fail.
    const ODD: &str = "test_documented (tests.test_math.TestMath.test_documented)
Adds with a docstring, which unittest prints on a line of its own. ... ok
test_expected_to_fail (tests.test_math.TestMath.test_expected_to_fail) ... expected failure
test_prints (tests.test_more.A.test_prints) ... printed out
to stderr
ok
test_skip_inside (tests.test_more.A.test_skip_inside) ... skipped 'later'
test_sub_ok (tests.test_more.A.test_sub_ok) ... ok
test_sub_tests (tests.test_math.TestMath.test_sub_tests) ... 
  test_sub_tests (tests.test_math.TestMath.test_sub_tests) (a=3, b=3) ... FAIL
test_negative (tests.test_math.TestMore.test_negative) ... ok

======================================================================
FAIL: test_sub_tests (tests.test_math.TestMath.test_sub_tests) (a=3, b=3)
----------------------------------------------------------------------
Traceback (most recent call last):
  File \"/work/ut/tests/test_math.py\", line 38, in test_sub_tests
    self.assertEqual(add(a, b), want)
AssertionError: 6 != 7

======================================================================
FAIL: test_sub_tests (tests.test_math.TestMath.test_sub_tests) (a=4, b=4)
----------------------------------------------------------------------
Traceback (most recent call last):
  File \"/work/ut/tests/test_math.py\", line 38, in test_sub_tests
    self.assertEqual(add(a, b), want)
AssertionError: 8 != 9
";

    #[test]
    fn a_docstring_a_print_and_a_sub_test_do_not_hide_a_verdict() {
        let mut report = Report::default();

        let mut events: Vec<Event> = ODD.lines().flat_map(|line| report.feed(line)).collect();
        events.extend(report.finish());

        let finished: Vec<(&str, Status)> = events
            .iter()
            .filter_map(|event| match &event.what {
                What::Finished(status) => Some((event.name.as_str(), *status)),
                _ => None,
            })
            .collect();
        assert_eq!(
            finished,
            [
                ("tests.test_math.TestMath.test_documented", Status::Passed),
                (
                    "tests.test_math.TestMath.test_expected_to_fail",
                    Status::Skipped
                ),
                ("tests.test_more.A.test_prints", Status::Passed),
                ("tests.test_more.A.test_skip_inside", Status::Skipped),
                ("tests.test_more.A.test_sub_ok", Status::Passed),
                ("tests.test_math.TestMath.test_sub_tests", Status::Failed),
                ("tests.test_math.TestMore.test_negative", Status::Passed),
            ]
        );
        // The first failing sub-test tells why.
        let failures: Vec<&Failure> = events
            .iter()
            .filter_map(|event| match &event.what {
                What::Failure(failure) => Some(failure),
                _ => None,
            })
            .collect();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].message, "AssertionError: 6 != 7");
    }

    /// What Python 3.15 printed for a class whose `setUpClass` fails, one
    /// whose `tearDownClass` does and a module whose `setUpModule` does.
    const FIXTURES_OUTPUT: &str = "setUpClass (tests.test_cls.B) ... ERROR
test_c (tests.test_cls.C.test_c) ... ok
tearDownClass (tests.test_cls.C) ... ERROR
setUpModule (tests.test_mod) ... ERROR

======================================================================
ERROR: setUpClass (tests.test_cls.B)
----------------------------------------------------------------------
Traceback (most recent call last):
  File \"/work/ut/tests/test_cls.py\", line 6, in setUpClass
    raise RuntimeError(\"class boom\")
RuntimeError: class boom

======================================================================
ERROR: tearDownClass (tests.test_cls.C)
----------------------------------------------------------------------
Traceback (most recent call last):
  File \"/work/ut/tests/test_cls.py\", line 13, in tearDownClass
    raise RuntimeError(\"tear boom\")
RuntimeError: tear boom

======================================================================
ERROR: setUpModule (tests.test_mod)
----------------------------------------------------------------------
Traceback (most recent call last):
  File \"/work/ut/tests/test_mod.py\", line 4, in setUpModule
    raise RuntimeError(\"module boom\")
RuntimeError: module boom

----------------------------------------------------------------------
Ran 1 test in 0.002s

FAILED (errors=3)
";

    #[test]
    fn a_failing_fixture_is_told_for_the_class_or_the_module_it_is_of() {
        let mut report = Report {
            dir: "/work/ut".into(),
            ..Report::default()
        };

        let mut events: Vec<Event> = FIXTURES_OUTPUT
            .lines()
            .flat_map(|line| report.feed(line))
            .collect();
        events.extend(report.finish());

        // The test that passed is the only one told as ended: a fixture's
        // line is not a test's.
        let finished: Vec<&str> = events
            .iter()
            .filter(|event| matches!(event.what, What::Finished(_)))
            .map(|event| event.name.as_str())
            .collect();
        assert_eq!(finished, ["tests.test_cls.C.test_c"]);
        let fixtures: Vec<(&str, bool, &str, Option<usize>)> = events
            .iter()
            .filter_map(|event| match &event.what {
                What::Fixture { failure, setup } => Some((
                    event.name.as_str(),
                    *setup,
                    failure.message.as_str(),
                    failure.place.as_ref().map(|place| place.line as usize),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            fixtures,
            [
                (
                    "tests.test_cls.B",
                    true,
                    "setUpClass failed\nRuntimeError: class boom",
                    Some(6)
                ),
                (
                    "tests.test_cls.C",
                    false,
                    "tearDownClass failed\nRuntimeError: tear boom",
                    Some(13)
                ),
                (
                    "tests.test_mod",
                    true,
                    "setUpModule failed\nRuntimeError: module boom",
                    Some(4)
                ),
            ]
        );
    }

    #[test]
    fn a_run_names_the_tests() {
        let case = case_of("a.b.C.test_x", Path::new("/p"), &mut Finder::new());
        let selection = Selection {
            cases: vec![&case],
            whole: false,
            everything: false,
        };

        let task = Unittest.command(Path::new("/p"), &selection);

        assert_eq!(task.args, ["-m", "unittest", "-v", "a.b.C.test_x"]);
        let all = Unittest.command(
            Path::new("/p"),
            &Selection {
                cases: vec![&case],
                whole: true,
                everything: true,
            },
        );
        assert_eq!(all.args, ["-m", "unittest", "-v"]);
    }

    #[test]
    fn a_project_is_one_with_unittest_files_and_no_pytest() {
        let dir = tempfile::tempdir().expect("a folder");
        assert!(!Unittest.detects(dir.path()));
        std::fs::create_dir(dir.path().join("tests")).expect("a folder");
        std::fs::write(
            dir.path().join("tests").join("test_a.py"),
            "import unittest\n",
        )
        .expect("written");
        assert!(Unittest.detects(dir.path()));
        std::fs::write(dir.path().join("pytest.ini"), "").expect("written");
        assert!(!Unittest.detects(dir.path()));
    }

    #[test]
    #[ignore = "runs Python, which may not be installed"]
    fn a_real_project_is_listed_with_where_its_tests_are() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::create_dir(dir.path().join("tests")).expect("a folder");
        std::fs::write(dir.path().join("tests").join("__init__.py"), "").expect("written");
        std::fs::write(
            dir.path().join("tests").join("test_a.py"),
            "import unittest\n\nclass TestA(unittest.TestCase):\n    def test_one(self):\n        pass\n",
        )
        .expect("written");

        let cases = Unittest
            .discover(dir.path(), &AtomicBool::new(false))
            .expect("listed");

        assert_eq!(cases.len(), 1);
        assert_eq!(cases[0].filter, "tests.test_a.TestA.test_one");
        assert_eq!(cases[0].location.as_ref().map(|place| place.line), Some(3));
    }
}
