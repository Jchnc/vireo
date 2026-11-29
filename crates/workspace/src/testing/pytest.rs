//! `pytest`: the Python tests of a project.
//!
//! Tests are listed with `pytest --collect-only -q`, which prints one node
//! id a line, and run with `-v`, which prints each test's outcome on a line
//! of its own. `--tb=line` makes the failures one line each, with the file
//! and line the assertion stood on, and `-rfE` repeats the failures with
//! their messages at the end, where they are paired with those places.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use regex::Regex;

use super::exec::capture;
use super::locate::Finder;
use super::model::{Event, Failure, Group, GroupKind, Place, Status, TestCase, What};
use super::runner::{Debugger, Error, OutputParser, Selection, TestRunner};
use crate::tasks::{MatcherKind, Source, Task, ansi};

const ID: &str = "pytest";

/// The most node ids a command carries, as for the other runners.
const NAMES_BUDGET: usize = 16_000;

/// What a person is told when pytest is not there.
const INSTALL: &str = "pytest is not installed.\nInstall it with `pip install pytest`.";

/// The tests of a project that uses pytest.
pub(crate) struct Pytest;

impl TestRunner for Pytest {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "pytest"
    }

    fn icon(&self) -> &'static str {
        "pytest.ini"
    }

    fn detects(&self, root: &Path) -> bool {
        let mentions = |file: &str, section: &str| {
            std::fs::read_to_string(root.join(file)).is_ok_and(|text| text.contains(section))
        };
        root.join("pytest.ini").is_file()
            || root.join("conftest.py").is_file()
            || mentions("pyproject.toml", "[tool.pytest")
            || mentions("setup.cfg", "[tool:pytest]")
            || mentions("tox.ini", "[pytest]")
    }

    fn discover(&self, root: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let listed = capture(
            "pytest",
            &[
                "--collect-only",
                "-q",
                "--color=no",
                "-p",
                "no:cacheprovider",
            ],
            root,
            stop,
        )
        .map_err(|error| error.hinting(INSTALL))?;
        let ids = collected(&listed.stdout);
        if ids.is_empty() && !listed.success && !listed.stdout.contains("no tests collected") {
            let reason = [listed.stdout.trim(), listed.stderr.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            return Err(format!("pytest could not collect the tests.\n{reason}").into());
        }
        let mut finder = Finder::new();
        Ok(ids
            .iter()
            .filter_map(|id| case_of(id, root, &mut finder))
            .collect())
    }

    fn command(&self, _: &Path, selection: &Selection<'_>) -> Task {
        let mut args: Vec<String> = ["-v", "--color=no", "--tb=line", "-rfE", "--durations=0"]
            .map(str::to_owned)
            .to_vec();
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
        Task {
            source: Source::Test,
            name: self.label().to_owned(),
            command: "pytest".to_owned(),
            args,
            cwd: None,
            env: Vec::new(),
            group: None,
            default: false,
            matcher: MatcherKind::Python,
            scope: None,
        }
    }

    fn parser(&self, _: &Path) -> Box<dyn OutputParser> {
        Box::new(Report::default())
    }

    fn debugger(&self) -> Option<Debugger> {
        Some(Debugger::PythonModule("pytest"))
    }
}

/// The node ids `--collect-only -q` printed: the lines that name a test.
fn collected(output: &str) -> Vec<String> {
    output
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.starts_with(char::is_whitespace) && line.contains("::"))
        .map(str::to_owned)
        .collect()
}

/// The case for the node id `tests/test_a.py::TestA::test_b[1-2]`.
fn case_of(id: &str, root: &Path, finder: &mut Finder) -> Option<TestCase> {
    // Parameters may hold `::`; they start at the first bracket.
    let (head, parameters) = id.find('[').map_or((id, ""), |at| id.split_at(at));
    let mut parts = head.split("::");
    let file = parts.next()?;
    let mut inside: Vec<&str> = parts.collect();
    let function = inside.pop()?;
    let mut groups = vec![
        Group::new(GroupKind::Package, "pytest"),
        Group::new(GroupKind::File, file),
    ];
    groups.extend(
        inside
            .iter()
            .map(|class| Group::new(GroupKind::Module, *class)),
    );
    let path: Vec<String> = inside
        .iter()
        .chain(std::iter::once(&function))
        .map(|part| (*part).to_owned())
        .collect();
    Some(TestCase {
        runner: ID,
        groups,
        name: format!("{function}{parameters}"),
        project: String::new(),
        unit: ID.to_owned(),
        scope: None,
        filter: id.to_owned(),
        location: finder.find("Python", &root.join(file), &path),
    })
}

/// Where the output is.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Part {
    #[default]
    Results,
    /// The one-line failures, which `--tb=line` prints.
    Failures,
    Summary,
    Durations,
}

/// Reads the output of `pytest -v --tb=line -rfE --durations=0`.
#[derive(Default)]
pub(crate) struct Report {
    part: Part,
    /// Where the failures were and what they said, in the order they were
    /// printed.
    places: Vec<(Place, String)>,
    /// How many failures the summary has given places to.
    reported: usize,
    /// The time each test took, over its phases.
    took: HashMap<String, Duration>,
}

static RESULT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<id>\S.*?::.*?) (?P<status>PASSED|FAILED|SKIPPED|ERROR|XFAIL|XPASS)(?: |$)")
        .expect("a valid pattern")
});
static RULE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^=+ (?P<title>.*?) =+$").expect("a valid pattern"));
static PLACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<path>.+?\.py):(?P<line>\d+): (?P<message>.*)$").expect("a valid pattern")
});
static SUMMARY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:FAILED|ERROR) (?P<id>\S.*?)(?: - (?P<message>.*))?$").expect("a valid pattern")
});
static DURATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<seconds>\d+(?:\.\d+)?)s (?:call|setup|teardown)\s+(?P<id>\S.*)$")
        .expect("a valid pattern")
});

impl OutputParser for Report {
    fn feed(&mut self, raw: &str) -> Vec<Event> {
        let line = ansi::strip(raw);
        let line = line.trim_end();
        if let Some(rule) = RULE.captures(line) {
            self.part = match rule["title"].to_lowercase().as_str() {
                "failures" | "errors" => Part::Failures,
                "short test summary info" => Part::Summary,
                title if title.contains("slowest") && title.contains("durations") => {
                    Part::Durations
                }
                _ => Part::Results,
            };
            return Vec::new();
        }
        match self.part {
            Part::Results => result(line).into_iter().collect(),
            Part::Failures => {
                if let Some(found) = place(line) {
                    self.places.push(found);
                }
                Vec::new()
            }
            Part::Summary => self.summary(line).into_iter().collect(),
            Part::Durations => {
                self.duration(line);
                Vec::new()
            }
        }
    }

    fn finish(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.took)
            .into_iter()
            .map(|(name, took)| Event {
                scope: None,
                name,
                what: What::Took(took),
            })
            .collect()
    }
}

impl Report {
    /// A line of the short summary: a failure, with the place and the
    /// message the next one-line failure gave. The summary's own message is
    /// cut to the width of the terminal, so it only stands in for a failure
    /// that printed no line.
    fn summary(&mut self, line: &str) -> Option<Event> {
        let found = SUMMARY.captures(line)?;
        let printed = self.places.get(self.reported).cloned();
        self.reported += 1;
        let (place, message) = match printed {
            Some((place, message)) => (Some(place), Some(message)),
            None => (None, found.name("message").map(|m| m.as_str().to_owned())),
        };
        Some(Event {
            scope: None,
            name: found["id"].to_owned(),
            what: What::Failure(Failure {
                message: message.unwrap_or_else(|| "The test failed.".to_owned()),
                place,
            }),
        })
    }

    /// A line of the durations: adds to what the test took.
    fn duration(&mut self, line: &str) {
        let Some(found) = DURATION.captures(line) else {
            return;
        };
        let Ok(seconds) = found["seconds"].parse::<f64>() else {
            return;
        };
        *self.took.entry(found["id"].to_owned()).or_default() += Duration::from_secs_f64(seconds);
    }
}

/// The outcome a `-v` line reports.
fn result(line: &str) -> Option<Event> {
    let found = RESULT.captures(line)?;
    let status = match &found["status"] {
        "PASSED" | "XPASS" => Status::Passed,
        "FAILED" | "ERROR" => Status::Failed,
        _ => Status::Skipped,
    };
    Some(Event {
        scope: None,
        name: found["id"].to_owned(),
        what: What::Finished(status),
    })
}

/// The place a `--tb=line` failure line names, and what it says.
fn place(line: &str) -> Option<(Place, String)> {
    let found = PLACE.captures(line)?;
    let place = Place {
        path: found["path"].to_owned(),
        line: found["line"].parse().ok()?,
        column: 1,
    };
    Some((place, found["message"].to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLLECTED: &str = "tests/test_math.py::test_adds
tests/test_math.py::TestOps::test_mul
tests/test_math.py::TestOps::test_div[1-0]
tests/test_text.py::test_split[a::b]

4 tests collected in 0.02s
";

    #[test]
    fn collected_lines_are_the_node_ids() {
        assert_eq!(
            collected(COLLECTED),
            [
                "tests/test_math.py::test_adds",
                "tests/test_math.py::TestOps::test_mul",
                "tests/test_math.py::TestOps::test_div[1-0]",
                "tests/test_text.py::test_split[a::b]",
            ]
        );
        assert_eq!(
            collected("no tests collected in 0.01s\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_node_id_is_a_file_classes_and_a_function_with_parameters() {
        let case = case_of(
            "tests/test_math.py::TestOps::test_div[1-0]",
            Path::new("/p"),
            &mut Finder::new(),
        )
        .expect("a case");

        assert_eq!(case.name, "test_div[1-0]");
        assert_eq!(case.filter, "tests/test_math.py::TestOps::test_div[1-0]");
        let labels: Vec<&str> = case.groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(labels, ["pytest", "tests/test_math.py", "TestOps"]);
        let plain = case_of(
            "tests/test_text.py::test_split[a::b]",
            Path::new("/p"),
            &mut Finder::new(),
        )
        .expect("a case");
        assert_eq!(plain.name, "test_split[a::b]");
        assert_eq!(plain.groups.len(), 2);
    }

    /// What pytest 9 printed for `pytest -v --color=no --tb=line -rfE
    /// --durations=0`, with the folder shortened.
    const RUN: &str =
        "============================= test session starts =============================
platform win32 -- Python 3.15.2, pytest-9.2.0, pluggy-1.7.0
rootdir: C:\\proj
collecting ... collected 6 items

tests/test_math.py::test_adds PASSED                                     [ 16%]
tests/test_math.py::test_adds_wrongly FAILED                             [ 33%]
tests/test_math.py::test_skipped SKIPPED (not on this machine)           [ 50%]
tests/test_math.py::test_table[1-1-2] PASSED                             [ 66%]
tests/test_math.py::test_table[3-3-7] FAILED                             [ 83%]
tests/test_math.py::TestOps::test_negative PASSED                        [100%]

================================== FAILURES ===================================
E   AssertionError: two and two are four
    assert 4 == 5
     +  where 4 = add(2, 2)
C:\\proj\\tests\\test_math.py:16: AssertionError: two and two are four
E   assert 6 == 7
     +  where 6 = add(3, 3)
C:\\proj\\tests\\test_math.py:26: assert 6 == 7
============================== slowest durations ==============================
0.06s call     tests/test_math.py::test_adds_wrongly
0.01s setup    tests/test_math.py::test_adds_wrongly

(22 durations < 0.005s hidden.  Use -vv to show these durations.)
=========================== short test summary info ===========================
FAILED tests/test_math.py::test_adds_wrongly - AssertionError: two and two ar...
FAILED tests/test_math.py::test_table[3-3-7] - assert 6 == 7
=================== 2 failed, 3 passed, 1 skipped in 0.42s ====================
";

    fn run(output: &str) -> Vec<Event> {
        let mut parser = Report::default();
        let mut events: Vec<Event> = output.lines().flat_map(|line| parser.feed(line)).collect();
        events.extend(parser.finish());
        events
    }

    fn event(name: &str, what: What) -> Event {
        Event {
            scope: None,
            name: name.to_owned(),
            what,
        }
    }

    #[test]
    fn results_failures_and_times_are_read_from_a_run() {
        let events = run(RUN);
        let (adds, wrongly, table) = (
            "tests/test_math.py::test_adds",
            "tests/test_math.py::test_adds_wrongly",
            "tests/test_math.py::test_table[3-3-7]",
        );

        assert_eq!(
            events[..6],
            [
                event(adds, What::Finished(Status::Passed)),
                event(wrongly, What::Finished(Status::Failed)),
                event(
                    "tests/test_math.py::test_skipped",
                    What::Finished(Status::Skipped)
                ),
                event(
                    "tests/test_math.py::test_table[1-1-2]",
                    What::Finished(Status::Passed)
                ),
                event(table, What::Finished(Status::Failed)),
                event(
                    "tests/test_math.py::TestOps::test_negative",
                    What::Finished(Status::Passed)
                ),
            ]
        );
        // The message is the whole one of the failure's own line, not the
        // summary's, which the terminal's width cut short.
        assert_eq!(
            events[6],
            event(
                wrongly,
                What::Failure(Failure {
                    message: "AssertionError: two and two are four".to_owned(),
                    place: Some(Place {
                        path: "C:\\proj\\tests\\test_math.py".to_owned(),
                        line: 16,
                        column: 1,
                    }),
                })
            )
        );
        let What::Failure(second) = &events[7].what else {
            panic!("a failure");
        };
        assert_eq!(second.message, "assert 6 == 7");
        assert_eq!(second.place.as_ref().map(|place| place.line), Some(26));
        assert_eq!(
            events[8],
            event(wrongly, What::Took(Duration::from_secs_f64(0.07)))
        );
        assert_eq!(events.len(), 9);
    }

    #[test]
    fn the_command_runs_the_node_ids_or_everything() {
        let case = TestCase {
            runner: ID,
            groups: Vec::new(),
            name: "test_adds".to_owned(),
            project: String::new(),
            unit: ID.to_owned(),
            scope: None,
            filter: "tests/test_math.py::test_adds".to_owned(),
            location: None,
        };
        let some = Selection {
            cases: vec![&case],
            whole: false,
            everything: false,
        };
        let all = Selection {
            cases: vec![&case],
            whole: true,
            everything: true,
        };

        let task = Pytest.command(Path::new("."), &some);

        assert_eq!(
            task.args.last().map(String::as_str),
            Some("tests/test_math.py::test_adds")
        );
        assert!(
            !Pytest
                .command(Path::new("."), &all)
                .args
                .iter()
                .any(|a| a.contains("::"))
        );
    }
}
