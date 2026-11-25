//! Jest: the tests of a JavaScript or TypeScript project.
//!
//! Jest lists the files that have tests (`jest --listTests --json`), and
//! the tests in them are read from the source. A run writes a JSON report
//! (`--json --outputFile`), which tells how each test went.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use super::exec::{Options, capture_with};
use super::js::{self, Package};
use super::model::{Event, TestCase};
use super::report::{self, FileReport};
use super::runner::{self, Error, OutputParser, Selection, TestRunner};
use crate::tasks::Task;

const ID: &str = "jest";

/// The tests of a project that uses Jest.
pub(crate) struct Jest;

impl TestRunner for Jest {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "Jest"
    }

    fn icon(&self) -> &'static str {
        "jest.config.js"
    }

    fn detects(&self, dir: &Path) -> bool {
        js::has_config(dir, "jest.config")
            || Package::read(dir).is_some_and(|package| package.has("jest"))
    }

    fn discover(&self, dir: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let program = js::tool(dir, "jest", "jest")?;
        let listed = capture_with(
            &program,
            &["--listTests", "--json"],
            dir,
            &Options::listing(),
            stop,
        )?;
        let Some(files) = files(&listed.stdout) else {
            return if listed.success {
                Ok(Vec::new())
            } else {
                Err(Error::Failed(format!(
                    "Jest could not list the tests.\n{}",
                    listed.said()
                )))
            };
        };
        let label = Package::read(dir).map_or_else(|| js::folder_name(dir), |p| p.name);
        let mut cases = js::declared_cases(ID, &label, dir, &files);
        // What a table of cases or a loop makes is not in the source.
        let dynamic: Vec<PathBuf> = files
            .iter()
            .filter(|file| js::declares_dynamically(file))
            .cloned()
            .collect();
        if !dynamic.is_empty() {
            let known: HashSet<String> = cases.iter().map(|case| case.filter.clone()).collect();
            let found = generated(&program, dir, &dynamic, stop)?;
            cases.extend(
                found
                    .into_iter()
                    .filter(|case| !known.contains(&case.filter)),
            );
        }
        Ok(cases)
    }

    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task {
        let report = report::fresh(dir, ID, "report.json");
        let picked = js::pick(selection);
        let mut args = vec![
            "--json".to_owned(),
            format!("--outputFile={}", report.display()),
            "--testLocationInResults".to_owned(),
        ];
        if !picked.files.is_empty() {
            args.push("--runTestsByPath".to_owned());
            args.extend(picked.files);
        }
        if let Some(pattern) = picked.pattern {
            args.extend(["-t".to_owned(), pattern]);
        }
        runner::task(self.label(), js::program(dir, "jest"), args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        FileReport::at_the_end(dir, report::path(dir, ID, "report.json"), events)
    }
}

/// A name no test has: Jest runs no test of a file whose tests do not match
/// it, and reports all of them as skipped.
const NO_TEST: &str = "vireo-lists-without-running";

/// The tests of `files`, found by loading them and running none: Jest
/// reports every test it collected, whatever made it. A tool that fails
/// leaves the tests the source shows; being stopped is an error.
fn generated(
    program: &str,
    dir: &Path,
    files: &[PathBuf],
    stop: &AtomicBool,
) -> Result<Vec<TestCase>, Error> {
    let report = report::fresh(dir, ID, "list.json");
    let mut args = vec![
        "--json".to_owned(),
        format!("--outputFile={}", report.display()),
        "--testNamePattern".to_owned(),
        NO_TEST.to_owned(),
        "--runTestsByPath".to_owned(),
    ];
    args.extend(files.iter().map(|file| file.to_string_lossy().into_owned()));
    match capture_with(program, &args, dir, &Options::listing(), stop) {
        Err(error) if stop.load(Ordering::Relaxed) => Err(error),
        Err(_) => Ok(Vec::new()),
        Ok(_) => Ok(report::read(&report)
            .map(|json| js::report_cases(ID, &json, dir))
            .unwrap_or_default()),
    }
}

/// What the report of a run says, which names the tests the source did not
/// show, such as those of `test.each`.
fn events(json: &str, dir: &Path) -> Vec<Event> {
    js::report_events_declaring(ID, json, dir)
}

/// The files `jest --listTests --json` printed.
fn files(output: &str) -> Option<Vec<PathBuf>> {
    let json = output.lines().find(|line| line.starts_with('['))?;
    let listed: Vec<String> = serde_json::from_str(json).ok()?;
    Some(listed.into_iter().map(PathBuf::from).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::{Status, What};

    const LIST: &str = include_str!("fixtures/jest-list.json");
    const REPORT: &str = include_str!("fixtures/jest-report.json");

    #[test]
    fn the_files_are_the_paths_jest_listed() {
        assert_eq!(
            files(LIST),
            Some(vec![PathBuf::from("/work/jt/src/math.test.js")])
        );
        assert_eq!(files("jest could not start"), None);
    }

    #[test]
    fn the_report_names_each_test_by_file_and_titles() {
        let events = events(REPORT, Path::new("/work/jt"));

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
                ("src/math.test.js > math > adds", Status::Passed),
                ("src/math.test.js > math > fails on purpose", Status::Failed),
                (
                    "src/math.test.js > math > division > by zero is infinity",
                    Status::Passed
                ),
                (
                    "src/math.test.js > math > division > is skipped",
                    Status::Skipped
                ),
                ("src/math.test.js > top level", Status::Passed),
            ]
        );
        let failure = events.iter().find_map(|event| match &event.what {
            What::Failure(failure) => Some(failure),
            _ => None,
        });
        let failure = failure.expect("a failure");
        assert!(
            failure.message.contains("expect(received).toBe(expected)"),
            "{failure:?}"
        );
        assert_eq!(failure.place.as_ref().map(|place| place.line), Some(3));
    }

    #[test]
    fn the_report_declares_each_test_it_names_so_that_generated_ones_are_known() {
        let events = events(REPORT, Path::new("/work/jt"));

        let declared: Vec<_> = events
            .iter()
            .filter_map(|event| match &event.what {
                What::Declared(case) => Some(case),
                _ => None,
            })
            .collect();

        assert_eq!(declared.len(), 5);
        let division = declared
            .iter()
            .find(|case| case.name == "by zero is infinity")
            .expect("a test of a nested block");
        assert_eq!(
            division.filter,
            "src/math.test.js > math > division > by zero is infinity"
        );
        assert_eq!(division.unit, "src/math.test.js");
        let blocks: Vec<&str> = division.groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(&blocks[1..], ["src/math.test.js", "math", "division"]);
        // Each is declared under the name its outcome is told with.
        for case in declared {
            assert!(
                events
                    .iter()
                    .any(|event| event.name == case.filter
                        && matches!(event.what, What::Finished(_))),
                "{}",
                case.filter
            );
        }
    }

    #[test]
    fn a_run_goes_by_path_and_name() {
        let case = js::case(
            ID,
            "jt",
            "src/math.test.js",
            &["math".into(), "adds".into()],
            None,
        );
        let selection = Selection {
            cases: vec![&case],
            whole: false,
            everything: false,
        };

        let task = Jest.command(Path::new("/work/jt"), &selection);

        assert_eq!(task.args[0], "--json");
        assert_eq!(
            task.args[3..],
            [
                "--runTestsByPath",
                "src/math.test.js",
                "-t",
                "^(?:math adds)$"
            ]
        );
    }

    /// Lists the tests of the project in `VIREO_JEST_PROJECT`, a folder with
    /// Jest installed and a test file that uses `test.each` and a loop.
    #[test]
    #[ignore = "needs a project with Jest installed, named by VIREO_JEST_PROJECT"]
    fn the_tests_a_table_of_cases_makes_are_listed_by_the_real_jest() {
        let dir = PathBuf::from(std::env::var("VIREO_JEST_PROJECT").expect("a project"));

        let cases = Jest
            .discover(&dir, &AtomicBool::new(false))
            .expect("Jest lists the tests");

        let names: Vec<&str> = cases.iter().map(|case| case.name.as_str()).collect();
        assert!(names.contains(&"adds 1 and 2"), "{names:?}");
        assert!(names.contains(&"loop beta"), "{names:?}");
        assert!(names.contains(&"has a name"), "{names:?}");
        // What the source shows is listed once.
        let adds = cases
            .iter()
            .filter(|case| case.name == "adds" && case.unit == "math.test.js")
            .count();
        assert_eq!(adds, 1);
    }
}
