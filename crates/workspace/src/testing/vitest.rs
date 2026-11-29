//! Vitest: the tests of a Vite or Node project.
//!
//! Tests are listed with `vitest list --json`, which gives each test's
//! name, file and place. A run prints each test as it ends (the verbose
//! reporter) and writes Jest's report format to a file for the failures and
//! the times.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use regex::Regex;
use serde::Deserialize;

use super::exec::{Options, capture_with};
use super::js::{self, Package};
use super::model::{Event, Location, Status, TestCase};
use super::report::{self, FileReport};
use super::runner::{self, Debugger, Error, OutputParser, Selection, TestRunner};
use super::walk;
use crate::tasks::{Task, ansi};

const ID: &str = "vitest";

/// How the titles of a test are joined in the name its pattern is matched
/// with: ` > ` since Vitest 5, a space before.
const VITEST_JOIN: &str = "(?: > | )";

/// The tests of a project that uses Vitest.
pub(crate) struct Vitest;

impl TestRunner for Vitest {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "Vitest"
    }

    fn icon(&self) -> &'static str {
        "vitest.config.ts"
    }

    fn detects(&self, dir: &Path) -> bool {
        Package::read(dir).is_some_and(|package| package.has("vitest"))
            || js::has_config(dir, "vitest.config")
            || js::has_config(dir, "vitest.workspace")
    }

    fn discover(&self, dir: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let program = js::tool(dir, "vitest", "vitest")?;
        let listed = capture_with(
            &program,
            &["list", "--json"],
            dir,
            &Options::listing(),
            stop,
        )?;
        let label = Package::read(dir).map_or_else(|| js::folder_name(dir), |p| p.name);
        match cases(&listed.stdout, dir, &label) {
            Some(cases) => {
                // What a table of cases or a loop makes is not in the list,
                // nor are the tests that are skipped or to do.
                let dynamic = js::dynamic_files(&cases);
                if dynamic.is_empty() {
                    return Ok(cases);
                }
                let found = collected(&program, dir, &dynamic, stop)?;
                Ok(js::with_collected(cases, found, &dynamic))
            }
            None if listed.success => Ok(Vec::new()),
            None => Err(Error::Failed(format!(
                "Vitest could not list the tests.\n{}",
                listed.said()
            ))),
        }
    }

    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task {
        let report = report::fresh(dir, ID, "report.json");
        let picked = js::pick_joined(selection, VITEST_JOIN);
        let mut args = vec![
            "run".to_owned(),
            "--reporter=verbose".to_owned(),
            "--reporter=json".to_owned(),
            format!("--outputFile.json={}", report.display()),
        ];
        args.extend(picked.files);
        if let Some(pattern) = picked.pattern {
            args.extend(["-t".to_owned(), pattern]);
        }
        runner::task(self.label(), js::program(dir, "vitest"), args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        FileReport::reading(
            dir,
            report::path(dir, ID, "report.json"),
            |line, _| ended(line).into_iter().flatten().collect(),
            events,
        )
    }

    fn debugger(&self) -> Option<Debugger> {
        Some(Debugger::NodePackage {
            package: "vitest",
            bin: "vitest",
            // Vitest hands the files to workers, one for each; one at a time, in the process
            // that the debugger started, is what a breakpoint can be told to wait in.
            in_process: &["--no-file-parallelism"],
        })
    }
}

/// What the report of a run says, which names the tests the list did not
/// have, such as those of `it.each`.
fn events(json: &str, dir: &Path) -> Vec<Event> {
    js::report_events(ID, json, dir)
}

/// The tests of `files`, found by loading them and running none.
fn collected(
    program: &str,
    dir: &Path,
    files: &[PathBuf],
    stop: &AtomicBool,
) -> Result<Vec<TestCase>, Error> {
    let report = report::fresh(dir, ID, "list.json");
    let mut args = vec![
        "run".to_owned(),
        "--reporter=json".to_owned(),
        format!("--outputFile.json={}", report.display()),
        "-t".to_owned(),
        js::NO_TEST.to_owned(),
    ];
    args.extend(files.iter().map(|file| file.to_string_lossy().into_owned()));
    js::collected(ID, program, dir, &args, &report, stop)
}

#[derive(Deserialize)]
struct Listed {
    name: String,
    file: String,
    #[serde(default)]
    location: Option<Where>,
}

#[derive(Deserialize)]
struct Where {
    line: usize,
}

/// The cases `vitest list --json` printed, or `None` when it printed no
/// list. The list may follow lines of other output.
fn cases(output: &str, dir: &Path, label: &str) -> Option<Vec<TestCase>> {
    let json = output
        .strip_prefix('[')
        .map(|_| output)
        .or_else(|| output.find("\n[").map(|at| &output[at + 1..]))?;
    let listed: Vec<Listed> = serde_json::from_str(json).ok()?;
    Some(
        listed
            .into_iter()
            .map(|test| {
                let titles: Vec<String> = test.name.split(" > ").map(str::to_owned).collect();
                let file = Path::new(&test.file);
                let place = Location {
                    file: file.to_path_buf(),
                    line: test.location.map_or(0, |at| at.line.saturating_sub(1)),
                    key: Some(format!("test:{}", titles.join("::"))),
                };
                js::case(ID, label, &walk::relative(dir, file), &titles, Some(place))
            })
            .collect(),
    )
}

static VERBOSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?P<mark>[✓×↓])\s+(?P<name>\S.*?)(?:\s+(?P<ms>\d+(?:\.\d+)?)ms)?\s*$")
        .expect("a valid pattern")
});

/// What a line of the verbose reporter says: a test that ended.
fn ended(line: &str) -> Option<Vec<Event>> {
    let line = ansi::strip(line);
    let found = VERBOSE.captures(&line)?;
    let name = found["name"].to_owned();
    if !name.contains(" > ") {
        return None;
    }
    let status = match &found["mark"] {
        "✓" => Status::Passed,
        "×" => Status::Failed,
        _ => Status::Skipped,
    };
    let took = found
        .name("ms")
        .and_then(|ms| ms.as_str().parse::<f64>().ok())
        .map(|ms| Duration::from_secs_f64(ms / 1000.0));
    Some(Event::ended(name, status, took, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::What;

    const LIST: &str = include_str!("fixtures/vitest-list.json");
    const VERBOSE_RUN: &str = include_str!("fixtures/vitest-verbose.txt");
    const REPORT: &str = include_str!("fixtures/vitest-report.json");

    #[test]
    fn the_listed_tests_have_their_file_blocks_and_place() {
        let cases = cases(LIST, Path::new("/work/vt"), "vt").expect("a list");

        assert_eq!(cases.len(), 5);
        let adds = &cases[0];
        assert_eq!(adds.filter, "src/math.test.ts > math > adds");
        assert_eq!(adds.name, "adds");
        let labels: Vec<&str> = adds.groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(labels, ["vt", "src/math.test.ts", "math"]);
        let place = adds.location.as_ref().expect("a place");
        assert_eq!(place.line, 3);
        assert_eq!(place.key.as_deref(), Some("test:math::adds"));
        assert_eq!(cases[4].filter, "src/text.test.ts > trims");
    }

    #[test]
    fn a_list_may_follow_other_output() {
        let noisy = format!("warning: something\n{LIST}");

        assert_eq!(
            cases(&noisy, Path::new("/work/vt"), "vt").map(|c| c.len()),
            Some(5)
        );
        assert!(cases("no list here", Path::new("/work/vt"), "vt").is_none());
    }

    #[test]
    fn the_verbose_lines_tell_each_test_as_it_ends() {
        let mut parser = FileReport::reading(
            Path::new("/work/vt"),
            PathBuf::from("/missing"),
            |line, _| ended(line).into_iter().flatten().collect(),
            events,
        );

        let events: Vec<Event> = VERBOSE_RUN
            .lines()
            .flat_map(|line| parser.feed(line))
            .collect();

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
                ("src/text.test.ts > trims", Status::Passed),
                ("src/math.test.ts > math > adds", Status::Passed),
                ("src/math.test.ts > math > fails on purpose", Status::Failed),
                (
                    "src/math.test.ts > math > division > by zero is infinity",
                    Status::Passed
                ),
                (
                    "src/math.test.ts > math > division > is skipped",
                    Status::Skipped
                ),
                ("src/math.test.ts > top level", Status::Passed),
            ]
        );
        assert!(
            events
                .iter()
                .any(|event| event.what == What::Took(Duration::from_millis(5)))
        );
    }

    #[test]
    fn the_report_tells_why_a_test_failed() {
        let events = js::report_events(ID, REPORT, Path::new("/work/vt"));

        let failure = events.iter().find_map(|event| match &event.what {
            What::Failure(failure) => Some((event.name.as_str(), failure)),
            _ => None,
        });
        let (name, failure) = failure.expect("a failure");
        assert_eq!(name, "src/math.test.ts > math > fails on purpose");
        assert!(failure.message.contains("expected 2 to be 3"));
    }

    #[test]
    fn a_run_names_the_files_and_tests_to_run() {
        let a = js::case(
            ID,
            "vt",
            "src/math.test.ts",
            &["math".into(), "adds".into()],
            None,
        );
        let selection = Selection {
            cases: vec![&a],
            whole: false,
            everything: false,
        };

        let task = Vitest.command(Path::new("/work/vt"), &selection);

        assert_eq!(
            &task.args[..3],
            ["run", "--reporter=verbose", "--reporter=json"]
        );
        assert!(task.args[3].starts_with("--outputFile.json="));
        assert_eq!(
            task.args[4..],
            ["src/math.test.ts", "-t", "^(?:math(?: > | )adds)$"]
        );
    }

    #[test]
    fn a_project_is_one_that_depends_on_vitest_or_configures_it() {
        let dir = tempfile::tempdir().expect("a folder");
        assert!(!Vitest.detects(dir.path()));
        std::fs::write(dir.path().join("vitest.config.ts"), "").expect("written");
        assert!(Vitest.detects(dir.path()));
        std::fs::remove_file(dir.path().join("vitest.config.ts")).expect("removed");
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"devDependencies":{"vitest":"^3"}}"#,
        )
        .expect("written");
        assert!(Vitest.detects(dir.path()));
    }

    #[test]
    fn a_project_without_vitest_is_told_how_to_get_it() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::write(dir.path().join("vitest.config.ts"), "").expect("written");

        let error = Vitest
            .discover(dir.path(), &AtomicBool::new(false))
            .expect_err("not installed");

        assert!(
            matches!(&error, Error::Missing(text) if text.contains("npm install --save-dev vitest"))
        );
    }
}
