//! Playwright Test: the end-to-end tests of a web project.
//!
//! Playwright lists its tests with their places (`test --list --reporter
//! json`). A run prints a line as each test ends (the `list` reporter) and
//! writes its JSON report to the file the environment names. A test is
//! named by its file and line, which is also how Playwright selects it.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use regex::Regex;
use serde::Deserialize;

use super::exec::{Options, capture_with};
use super::js::{self, Package};
use super::model::{Event, Failure, Group, GroupKind, Location, Place, Status, TestCase};
use super::report::{self, FileReport};
use super::runner::{self, Debugger, Error, OutputParser, Selection, TestRunner};
use super::walk;
use crate::tasks::{Task, ansi};

const ID: &str = "playwright";

/// The environment variable the JSON reporter writes its file to.
const OUTPUT: &str = "PLAYWRIGHT_JSON_OUTPUT_NAME";

/// The tests of a project that uses Playwright Test.
pub(crate) struct Playwright;

impl TestRunner for Playwright {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "Playwright"
    }

    fn icon(&self) -> &'static str {
        "playwright.config.ts"
    }

    fn detects(&self, dir: &Path) -> bool {
        js::has_config(dir, "playwright.config")
            || Package::read(dir).is_some_and(|package| package.has("@playwright/test"))
    }

    fn discover(&self, dir: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let program = js::tool(dir, "playwright", "@playwright/test")?;
        let listed = capture_with(
            &program,
            &["test", "--list", "--reporter=json"],
            dir,
            &Options::listing(),
            stop,
        )?;
        let label = Package::read(dir).map_or_else(|| js::folder_name(dir), |p| p.name);
        match serde_json::from_str::<Report>(&listed.stdout) {
            Ok(report) => Ok(cases(&report, dir, &label)),
            Err(_) if listed.success => Ok(Vec::new()),
            Err(_) => Err(Error::Failed(format!(
                "Playwright could not list the tests.\n{}",
                listed.said()
            ))),
        }
    }

    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task {
        let mut args = vec!["test".to_owned(), "--reporter=list,json".to_owned()];
        if !selection.everything {
            if selection.whole {
                let mut files: Vec<&str> =
                    selection.cases.iter().map(|c| c.unit.as_str()).collect();
                files.sort_unstable();
                files.dedup();
                args.extend(files.into_iter().map(str::to_owned));
            } else {
                // A line holds the tests a loop or a table makes, which it
                // runs together.
                let mut lines: Vec<&str> = selection
                    .cases
                    .iter()
                    .filter_map(|case| case.filter.split(SEPARATOR).next())
                    .collect();
                lines.sort_unstable();
                lines.dedup();
                args.extend(lines.into_iter().map(str::to_owned));
            }
        }
        let mut task = runner::task(self.label(), js::program(dir, "playwright"), args);
        let report = report::fresh(dir, ID, "report.json");
        task.env
            .push((OUTPUT.to_owned(), report.to_string_lossy().into_owned()));
        task
    }

    fn debugger(&self) -> Option<Debugger> {
        Some(Debugger::NodePackage {
            package: "@playwright/test",
            bin: "playwright",
            // One worker runs the tests, which the debugger follows into its process, and a
            // test is not timed out while it waits at a breakpoint. The explorer's JSON
            // report is not wanted: the list shows what the terminal of the debugger does.
            in_process: &["--workers=1", "--timeout=0", "--reporter=list"],
        })
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        FileReport::reading(
            dir,
            report::path(dir, ID, "report.json"),
            |line, _| ended(line).into_iter().flatten().collect(),
            events,
        )
    }
}

/// What Playwright's JSON reporter writes.
#[derive(Deserialize)]
struct Report {
    #[serde(default)]
    config: Config,
    #[serde(default)]
    suites: Vec<Suite>,
}

#[derive(Deserialize, Default)]
struct Config {
    /// The folder the files of the report are relative to.
    #[serde(rename = "rootDir", default)]
    root: String,
}

#[derive(Deserialize)]
struct Suite {
    title: String,
    #[serde(default)]
    specs: Vec<Spec>,
    #[serde(default)]
    suites: Vec<Suite>,
}

#[derive(Deserialize)]
struct Spec {
    title: String,
    file: String,
    line: usize,
    #[serde(default)]
    tests: Vec<PlaywrightTest>,
}

#[derive(Deserialize)]
struct PlaywrightTest {
    #[serde(default)]
    status: String,
    #[serde(default)]
    results: Vec<Attempt>,
}

#[derive(Deserialize)]
struct Attempt {
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    error: Option<Problem>,
}

#[derive(Deserialize)]
struct Problem {
    #[serde(default)]
    message: String,
    #[serde(default)]
    location: Option<Where>,
}

#[derive(Deserialize)]
struct Where {
    file: String,
    line: u32,
    #[serde(default)]
    column: u32,
}

/// What the parts of the name of a spec are joined with, as the reporters
/// print them.
const SEPARATOR: &str = " › ";

/// The name of a spec: its file, relative to the project, and its line, which
/// is what a command takes, and its titles, since the tests that a loop
/// makes are on the same line.
fn name_of(dir: &Path, root: &Path, file: &str, line: usize, titles: &[&str]) -> String {
    let mut name = format!("{}:{line}", walk::relative(dir, &root.join(file)));
    for title in titles {
        name.push_str(SEPARATOR);
        name.push_str(title);
    }
    name
}

/// Walks the suites of a report, giving each spec with the titles of the
/// suites around it. The first suite of a file stands for the file.
fn specs<'a>(
    suites: &'a [Suite],
    titles: &mut Vec<&'a str>,
    each: &mut impl FnMut(&'a Spec, &[&'a str]),
) {
    for suite in suites {
        titles.push(&suite.title);
        for spec in &suite.specs {
            each(spec, titles);
        }
        specs(&suite.suites, titles, each);
        titles.pop();
    }
}

fn cases(report: &Report, dir: &Path, label: &str) -> Vec<TestCase> {
    let root = PathBuf::from(&report.config.root);
    let mut cases = Vec::new();
    for file in &report.suites {
        // The file's own suite has the file as its title.
        let mut collect = |spec: &Spec, titles: &[&str]| {
            let path = root.join(&spec.file);
            let relative = walk::relative(dir, &path);
            let mut path_titles: Vec<String> = titles.iter().map(|t| (*t).to_owned()).collect();
            path_titles.push(spec.title.clone());
            let mut groups = vec![
                Group::new(GroupKind::Package, label),
                Group::new(GroupKind::File, &relative),
            ];
            groups.extend(
                path_titles[..path_titles.len() - 1]
                    .iter()
                    .map(|title| Group::new(GroupKind::Module, title)),
            );
            cases.push(TestCase {
                runner: ID,
                groups,
                name: spec.title.clone(),
                project: String::new(),
                unit: relative.clone(),
                scope: None,
                filter: name_of(
                    dir,
                    &root,
                    &spec.file,
                    spec.line,
                    &path_titles.iter().map(String::as_str).collect::<Vec<_>>(),
                ),
                location: Some(Location {
                    file: path,
                    line: spec.line.saturating_sub(1),
                    key: Some(format!("test:{}", path_titles.join("::"))),
                }),
            });
        };
        specs(
            std::slice::from_ref(file),
            &mut Vec::new(),
            &mut |spec, titles| {
                // `titles` starts with the file's suite, which is not a block.
                collect(spec, titles.get(1..).unwrap_or_default());
            },
        );
    }
    cases
}

/// What the report of a run says about each spec.
fn events(json: &str, dir: &Path) -> Vec<Event> {
    let Ok(report) = serde_json::from_str::<Report>(json) else {
        return Vec::new();
    };
    let root = PathBuf::from(&report.config.root);
    let mut events = Vec::new();
    let mut each = |spec: &Spec, titles: &[&str]| {
        // `titles` starts with the file's suite, which is not a block.
        let mut named: Vec<&str> = titles.get(1..).unwrap_or_default().to_vec();
        named.push(&spec.title);
        let name = name_of(dir, &root, &spec.file, spec.line, &named);
        let status = spec_status(&spec.tests);
        let attempts = spec.tests.iter().flat_map(|test| &test.results);
        let took = attempts
            .clone()
            .map(|attempt| attempt.duration)
            .reduce(f64::max)
            .filter(|ms| ms.is_finite() && *ms > 0.0)
            .map(|ms| Duration::from_secs_f64(ms / 1000.0));
        let failure = (status == Status::Failed).then(|| {
            let problem = attempts.clone().find_map(|attempt| attempt.error.as_ref());
            let text = problem.map(|p| ansi::strip(&p.message)).unwrap_or_default();
            Failure {
                message: text.trim().trim_start_matches("Error: ").to_owned(),
                place: problem.and_then(|p| p.location.as_ref()).map(|at| Place {
                    path: at.file.clone(),
                    line: at.line,
                    column: at.column.max(1),
                }),
            }
        });
        events.extend(Event::ended(name, status, took, failure));
    };
    specs(&report.suites, &mut Vec::new(), &mut each);
    events
}

/// How a spec went, over its tests, one for each project it runs in.
fn spec_status(tests: &[PlaywrightTest]) -> Status {
    let has = |wanted: &[&str]| {
        tests
            .iter()
            .any(|test| wanted.contains(&test.status.as_str()))
    };
    if has(&["unexpected"]) {
        Status::Failed
    } else if has(&["expected", "flaky"]) {
        Status::Passed
    } else {
        Status::Skipped
    }
}

static LIST_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(?P<mark>ok|x|-|!)\s+\d+\s+(?:\[[^\]]*\] › )?(?P<file>.+?):(?P<line>\d+):\d+ › (?P<titles>.*?)(?: \((?P<ms>[\d.]+)(?P<unit>ms|s)\))?\s*$",
    )
    .expect("a valid pattern")
});

/// What a line of the `list` reporter says: a test that ended.
fn ended(line: &str) -> Option<Vec<Event>> {
    let line = ansi::strip(line);
    let found = LIST_LINE.captures(&line)?;
    let status = match &found["mark"] {
        "ok" | "!" => Status::Passed,
        "x" => Status::Failed,
        _ => Status::Skipped,
    };
    let took = found.name("ms").and_then(|ms| {
        let value: f64 = ms.as_str().parse().ok()?;
        let seconds = if &found["unit"] == "s" {
            value
        } else {
            value / 1000.0
        };
        Some(Duration::from_secs_f64(seconds))
    });
    let name = format!(
        "{}:{}{SEPARATOR}{}",
        found["file"].replace('\\', "/"),
        &found["line"],
        &found["titles"]
    );
    Some(Event::ended(name, status, took, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::What;

    const LIST: &str = include_str!("fixtures/playwright-list.json");
    const REPORT: &str = include_str!("fixtures/playwright-report.json");
    const OUTPUT_TEXT: &str = include_str!("fixtures/playwright-output.txt");

    #[test]
    fn the_list_has_each_spec_with_its_blocks_and_place() {
        let report: Report = serde_json::from_str(LIST).expect("a report");

        let cases = cases(&report, Path::new("/work/pw"), "pw");

        let found: Vec<(&str, usize)> = cases
            .iter()
            .map(|case| {
                (
                    case.filter.as_str(),
                    case.location.as_ref().map_or(0, |l| l.line),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("tests/math.spec.js:3 › math › adds", 2),
                ("tests/math.spec.js:4 › math › fails on purpose", 3),
                (
                    "tests/math.spec.js:6 › math › division › by zero is infinity",
                    5
                ),
                ("tests/math.spec.js:7 › math › division › is skipped", 6),
            ]
        );
        let groups: Vec<&str> = cases[2].groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(groups, ["pw", "tests/math.spec.js", "math", "division"]);
        assert_eq!(cases[2].name, "by zero is infinity");
        assert_eq!(
            cases[2].location.as_ref().and_then(|l| l.key.as_deref()),
            Some("test:math::division::by zero is infinity")
        );
    }

    #[test]
    fn the_report_tells_each_spec_by_file_and_line() {
        let events = events(REPORT, Path::new("/work/pw"));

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
                ("tests/math.spec.js:3 › math › adds", Status::Passed),
                (
                    "tests/math.spec.js:4 › math › fails on purpose",
                    Status::Failed
                ),
                (
                    "tests/math.spec.js:6 › math › division › by zero is infinity",
                    Status::Passed
                ),
                (
                    "tests/math.spec.js:7 › math › division › is skipped",
                    Status::Skipped
                ),
            ]
        );
        let failure = events.iter().find_map(|event| match &event.what {
            What::Failure(failure) => Some(failure),
            _ => None,
        });
        let failure = failure.expect("a failure");
        assert!(failure.message.contains("Expected: 3"), "{failure:?}");
        assert_eq!(
            failure.place.as_ref().map(|p| (p.line, p.column)),
            Some((4, 56))
        );
    }

    #[test]
    fn the_list_reporter_tells_each_test_as_it_ends() {
        let events: Vec<Event> = OUTPUT_TEXT.lines().filter_map(ended).flatten().collect();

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
                ("tests/math.spec.js:3 › math › adds", Status::Passed),
                (
                    "tests/math.spec.js:4 › math › fails on purpose",
                    Status::Failed
                ),
                (
                    "tests/math.spec.js:6 › math › division › by zero is infinity",
                    Status::Passed
                ),
                (
                    "tests/math.spec.js:7 › math › division › is skipped",
                    Status::Skipped
                ),
            ]
        );
        assert!(
            events
                .iter()
                .any(|event| event.what == What::Took(Duration::from_millis(6)))
        );
    }

    #[test]
    fn a_line_of_a_project_names_the_same_spec() {
        let events = ended("  ok 1 [chromium] › tests/a.spec.ts:12:5 › suite › title (1.2s)")
            .expect("a result");

        assert_eq!(events[0].name, "tests/a.spec.ts:12 › suite › title");
        assert_eq!(events[1].what, What::Took(Duration::from_millis(1200)));
        assert!(ended("Running 4 tests using 1 worker").is_none());
    }

    #[test]
    fn a_run_names_the_environment_file_and_what_to_run() {
        let case = js::case(ID, "pw", "tests/a.spec.ts", &["x".into()], None);
        let mut case = case;
        case.filter = "tests/a.spec.ts:12 › x".to_owned();
        let selection = Selection {
            cases: vec![&case],
            whole: false,
            everything: false,
        };

        let task = Playwright.command(Path::new("/work/pw"), &selection);

        assert_eq!(
            task.args,
            ["test", "--reporter=list,json", "tests/a.spec.ts:12"]
        );
        assert_eq!(task.env[0].0, OUTPUT);
    }
}
