//! Mocha: the tests of a Node project.
//!
//! Mocha lists its tests without running them (`--dry-run`) with the JSON
//! reporter, which also writes the report of a run to a file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::Deserialize;

use super::exec::{Options, capture_with};
use super::js::{self, Package};
use super::locate::Finder;
use super::model::{Event, Failure, Location, Status, TestCase};
use super::place;
use super::report::{self, FileReport};
use super::runner::{self, Debugger, Error, OutputParser, Selection, TestRunner};
use super::walk;
use crate::tasks::{Task, ansi};

const ID: &str = "mocha";

/// The tests of a project that uses Mocha.
pub(crate) struct Mocha;

impl TestRunner for Mocha {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "Mocha"
    }

    fn icon(&self) -> &'static str {
        ".mocharc.json"
    }

    fn detects(&self, dir: &Path) -> bool {
        [
            ".mocharc.json",
            ".mocharc.js",
            ".mocharc.cjs",
            ".mocharc.yml",
            ".mocharc.yaml",
        ]
        .iter()
        .any(|name| dir.join(name).is_file())
            || Package::read(dir).is_some_and(|package| package.has("mocha"))
    }

    fn discover(&self, dir: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let program = js::tool(dir, "mocha", "mocha")?;
        let listed = capture_with(
            &program,
            &["--dry-run", "--reporter", "json"],
            dir,
            &Options::listing(),
            stop,
        )?;
        let Some(report) = parse(&listed.stdout) else {
            return if listed.success {
                Ok(Vec::new())
            } else {
                Err(Error::Failed(format!(
                    "Mocha could not list the tests.\n{}",
                    listed.said()
                )))
            };
        };
        let label = Package::read(dir).map_or_else(|| js::folder_name(dir), |p| p.name);
        Ok(cases(&report.tests, dir, &label))
    }

    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task {
        let report = report::fresh(dir, ID, "report.json");
        let picked = js::pick(selection);
        let mut args = vec![
            "--reporter".to_owned(),
            "json".to_owned(),
            "--reporter-option".to_owned(),
            format!("output={}", report.display()),
        ];
        args.extend(picked.files);
        if let Some(pattern) = picked.pattern {
            args.extend(["--grep".to_owned(), pattern]);
        }
        runner::task(self.label(), js::program(dir, "mocha"), args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        FileReport::at_the_end(dir, report::path(dir, ID, "report.json"), events)
    }

    fn debugger(&self) -> Option<Debugger> {
        // Mocha runs its tests in its own process; a timeout of zero is none.
        Some(Debugger::NodePackage {
            package: "mocha",
            bin: "mocha",
            in_process: &["--timeout=0"],
        })
    }
}

/// What Mocha's JSON reporter writes.
#[derive(Deserialize)]
struct Report {
    #[serde(default)]
    tests: Vec<Test>,
    #[serde(default)]
    passes: Vec<Test>,
    #[serde(default)]
    failures: Vec<Test>,
    #[serde(default)]
    pending: Vec<Test>,
}

#[derive(Deserialize)]
struct Test {
    title: String,
    #[serde(rename = "fullTitle")]
    full_title: String,
    #[serde(default)]
    file: String,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    err: Option<Error_>,
}

#[derive(Deserialize, Default)]
struct Error_ {
    #[serde(default)]
    message: String,
    #[serde(default)]
    stack: String,
}

/// The report in `output`, which may follow lines of other output.
fn parse(output: &str) -> Option<Report> {
    let start = if output.starts_with('{') {
        0
    } else {
        output.find("\n{")? + 1
    };
    serde_json::Deserializer::from_str(&output[start..])
        .into_iter::<Report>()
        .next()?
        .ok()
}

/// The cases of the tests of a dry run: each is placed by finding the block
/// of its file whose titles, joined by spaces, are its full title.
fn cases(tests: &[Test], dir: &Path, label: &str) -> Vec<TestCase> {
    let mut finder = Finder::new();
    let mut declared: HashMap<PathBuf, HashMap<String, (Vec<String>, Location)>> = HashMap::new();
    tests
        .iter()
        .map(|test| {
            let file = PathBuf::from(&test.file);
            let known = declared.entry(file.clone()).or_insert_with(|| {
                js::language_of(&file)
                    .map(|language| finder.declared(language, &file))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(titles, place)| (titles.join(" "), (titles, place)))
                    .collect()
            });
            let (titles, place) = known.get(&test.full_title).cloned().unzip();
            let titles = titles.unwrap_or_else(|| blocks_of(test));
            let relative = walk::relative(dir, &file);
            let mut case = js::case(ID, label, &relative, &titles, place);
            case.filter = js::name_of(&relative, std::slice::from_ref(&test.full_title));
            case
        })
        .collect()
}

/// The titles of a test that the file does not show, such as one a loop
/// made: its own, below the blocks around it, which are all that is left of
/// its full title once its own is taken off. They cannot be told apart, so
/// they are one block.
fn blocks_of(test: &Test) -> Vec<String> {
    let blocks = test
        .full_title
        .strip_suffix(test.title.as_str())
        .map(str::trim)
        .filter(|blocks| !blocks.is_empty());
    blocks
        .map(str::to_owned)
        .into_iter()
        .chain(std::iter::once(test.title.clone()))
        .collect()
}

/// What the report of a run says about each test.
fn events(json: &str, dir: &Path) -> Vec<Event> {
    let Some(report) = parse(json) else {
        return Vec::new();
    };
    let name = |test: &Test| {
        let file = walk::relative(dir, Path::new(&test.file));
        js::name_of(&file, std::slice::from_ref(&test.full_title))
    };
    let took = |test: &Test| {
        test.duration
            .filter(|ms| ms.is_finite() && *ms >= 0.0)
            .map(|ms| Duration::from_secs_f64(ms / 1000.0))
    };
    let mut events = Vec::new();
    for test in &report.passes {
        events.extend(Event::ended(name(test), Status::Passed, took(test), None));
    }
    for test in &report.pending {
        events.extend(Event::ended(name(test), Status::Skipped, None, None));
    }
    for test in &report.failures {
        let error = test.err.as_ref();
        let stack = error.map(|err| ansi::strip(&err.stack)).unwrap_or_default();
        let message = error.map_or("", |err| err.message.trim());
        let failure = Failure {
            message: if message.is_empty() {
                "The test failed.".to_owned()
            } else {
                message.to_owned()
            },
            place: place::find(&stack).map(|found| place::within(found, dir)),
        };
        events.extend(Event::ended(
            name(test),
            Status::Failed,
            took(test),
            Some(failure),
        ));
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::What;

    const LIST: &str = include_str!("fixtures/mocha-list.json");
    const REPORT: &str = include_str!("fixtures/mocha-report.json");

    #[test]
    fn a_dry_run_lists_each_test_with_its_blocks_when_the_file_is_there() {
        let report = parse(LIST).expect("a report");

        let cases = cases(&report.tests, Path::new("/work/mc"), "mc");

        assert_eq!(cases.len(), 4);
        assert_eq!(
            cases[2].filter,
            "test/math.test.js > math division by zero is infinity"
        );
        // The file is not on this machine, so the titles are not split.
        assert_eq!(cases[2].name, "by zero is infinity");
        assert_eq!(cases[2].unit, "test/math.test.js");
        assert_eq!(
            js::titles_of(&cases[2]).join(" "),
            "math division by zero is infinity"
        );
    }

    #[test]
    fn a_test_a_loop_made_is_below_the_blocks_of_its_title() {
        let tests = [
            ("adds 3 and 4", "math adds 3 and 4"),
            ("top level", "top level"),
        ]
        .map(|(title, full_title)| Test {
            title: title.to_owned(),
            full_title: full_title.to_owned(),
            file: "/work/mc/test/gen.test.js".to_owned(),
            duration: None,
            err: None,
        });

        let cases = cases(&tests, Path::new("/work/mc"), "mc");

        let groups: Vec<&str> = cases[0].groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(groups, ["mc", "test/gen.test.js", "math"]);
        assert_eq!(cases[0].name, "adds 3 and 4");
        assert_eq!(cases[0].filter, "test/gen.test.js > math adds 3 and 4");
        assert_eq!(cases[1].groups.len(), 2);
    }

    #[test]
    fn a_test_found_in_its_file_has_its_blocks_and_place() {
        let dir = tempfile::tempdir().expect("a folder");
        let file = dir.path().join("a.test.js");
        std::fs::write(
            &file,
            "describe('math', () => {\n  it('adds', () => {});\n  describe('division', () => {\n    it('by zero', () => {});\n  });\n});\n",
        )
        .expect("written");
        let test = Test {
            title: "by zero".to_owned(),
            full_title: "math division by zero".to_owned(),
            file: file.to_string_lossy().into_owned(),
            duration: None,
            err: None,
        };

        let cases = cases(&[test], dir.path(), "x");

        let groups: Vec<&str> = cases[0].groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(groups, ["x", "a.test.js", "math", "division"]);
        assert_eq!(cases[0].location.as_ref().map(|place| place.line), Some(3));
    }

    #[test]
    fn the_report_tells_passes_skips_and_failures() {
        let events = events(REPORT, Path::new("/work/mc"));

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
                ("test/math.test.js > math adds", Status::Passed),
                (
                    "test/math.test.js > math division by zero is infinity",
                    Status::Passed
                ),
                (
                    "test/math.test.js > math division is skipped",
                    Status::Skipped
                ),
                ("test/math.test.js > math fails on purpose", Status::Failed),
            ]
        );
        let failure = events.iter().find_map(|event| match &event.what {
            What::Failure(failure) => Some(failure),
            _ => None,
        });
        let failure = failure.expect("a failure");
        assert!(
            failure
                .message
                .starts_with("Expected values to be strictly equal")
        );
        assert_eq!(failure.place.as_ref().map(|place| place.line), Some(4));
    }

    #[test]
    fn a_run_picks_files_and_a_grep() {
        let case = js::case(ID, "mc", "test/a.test.js", &["x".into(), "y".into()], None);
        let selection = Selection {
            cases: vec![&case],
            whole: false,
            everything: false,
        };

        let task = Mocha.command(Path::new("/work/mc"), &selection);

        assert_eq!(&task.args[..3], ["--reporter", "json", "--reporter-option"]);
        assert_eq!(task.args[4..], ["test/a.test.js", "--grep", "^(?:x y)$"]);
    }

    /// Lists the tests of the project in `VIREO_MOCHA_PROJECT`, a folder with
    /// Mocha installed and a test file that makes tests in a loop.
    #[test]
    #[ignore = "needs a project with Mocha installed, named by VIREO_MOCHA_PROJECT"]
    fn the_tests_a_loop_makes_are_listed_by_the_real_mocha() {
        let dir = PathBuf::from(std::env::var("VIREO_MOCHA_PROJECT").expect("a project"));

        let cases = Mocha
            .discover(&dir, &AtomicBool::new(false))
            .expect("Mocha lists the tests");

        let doubles = cases
            .iter()
            .find(|case| case.name == "doubles 2")
            .expect("a test the loop made");
        let blocks: Vec<&str> = doubles.groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(&blocks[1..], ["test/gen.test.js", "math"]);
    }
}
