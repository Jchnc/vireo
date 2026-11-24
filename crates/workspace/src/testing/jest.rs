//! Jest: the tests of a JavaScript or TypeScript project.
//!
//! Jest lists the files that have tests (`jest --listTests --json`), and
//! the tests in them are read from the source. A run writes a JSON report
//! (`--json --outputFile`), which tells how each test went.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::exec::{Options, capture_with};
use super::js::{self, Package};
use super::model::TestCase;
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
        Ok(js::declared_cases(ID, &label, dir, &files))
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
        FileReport::at_the_end(dir, report::path(dir, ID, "report.json"), js::report_events)
    }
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
        let events = js::report_events(REPORT, Path::new("/work/jt"));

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
}
