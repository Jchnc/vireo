//! `node --test`: the tests of Node's own test runner.
//!
//! The runner cannot list tests, so they are read from the files it looks
//! in. A run prints the spec reporter's output to the terminal and writes a
//! JUnit report to a file, which tells how each test went.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::js::{self, Package};
use super::model::{Event, TestCase};
use super::report::{self, FileReport};
use super::runner::{self, Debugger, Error, OutputParser, Selection, TestRunner};
use super::walk;
use crate::tasks::Task;

const ID: &str = "node";

/// The tests of a project that uses `node --test`.
pub(crate) struct NodeTest;

impl TestRunner for NodeTest {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "Node.js"
    }

    fn icon(&self) -> &'static str {
        ".nvmrc"
    }

    fn detects(&self, dir: &Path) -> bool {
        Package::read(dir)
            .is_some_and(|package| package.runs("node --test") || package.runs("node:test"))
    }

    fn discover(&self, dir: &Path, _: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let files = walk::files(dir, |path| is_test_file(&walk::relative(dir, path)));
        let label = Package::read(dir).map_or_else(|| js::folder_name(dir), |p| p.name);
        Ok(js::declared_cases(ID, &label, dir, &files))
    }

    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task {
        let report = report::fresh(dir, ID, "report.xml");
        let mut args: Vec<String> = [
            "--test",
            "--test-reporter=spec",
            "--test-reporter-destination=stdout",
            "--test-reporter=junit",
        ]
        .map(str::to_owned)
        .to_vec();
        args.push(format!("--test-reporter-destination={}", report.display()));
        let picked = js::pick(selection);
        if let Some(pattern) = picked.pattern {
            args.push(format!("--test-name-pattern={pattern}"));
        }
        args.extend(picked.files);
        runner::task(self.label(), "node", args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        FileReport::at_the_end(dir, report::path(dir, ID, "report.xml"), events)
    }

    fn debugger(&self) -> Option<Debugger> {
        Some(Debugger::NodeTest)
    }
}

/// What the JUnit report says, with the tests a loop made declared.
fn events(xml: &str, dir: &Path) -> Vec<Event> {
    js::junit_events(ID, xml, dir)
}

/// Whether `path`, relative to the project, is a file `node --test` runs
/// when it is given no files: by the names it looks for, or in a `test`
/// folder.
fn is_test_file(path: &str) -> bool {
    let Some(name) = path.rsplit('/').next() else {
        return false;
    };
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    if !matches!(ext, "js" | "mjs" | "cjs" | "ts" | "mts" | "cts") {
        return false;
    }
    stem.rsplit_once('.')
        .is_some_and(|(_, last)| last == "test")
        || stem.ends_with("-test")
        || stem.ends_with("_test")
        || stem.starts_with("test-")
        || stem == "test"
        || path.starts_with("test/")
        || path.contains("/test/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::{Status, What};

    const JUNIT: &str = include_str!("fixtures/node-junit.xml");

    #[test]
    fn the_files_are_those_the_runner_looks_in() {
        for yes in [
            "a.test.js",
            "src/a.test.mjs",
            "a-test.js",
            "a_test.ts",
            "test-a.js",
            "test.js",
            "test/a.js",
            "pkg/test/a/b.cjs",
        ] {
            assert!(is_test_file(yes), "{yes}");
        }
        for no in [
            "a.js",
            "src/a.json",
            "src/testing.js",
            "a.test.json",
            "latest/a.js",
        ] {
            assert!(!is_test_file(no), "{no}");
        }
    }

    #[test]
    fn the_junit_report_names_each_test_by_file_and_blocks() {
        let events = js::junit_events(ID, JUNIT, Path::new("/work/nt"));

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
                ("test/math.test.js > math > adds", Status::Passed),
                (
                    "test/math.test.js > math > fails on purpose",
                    Status::Failed
                ),
                (
                    "test/math.test.js > math > division > by zero is infinity",
                    Status::Passed
                ),
                (
                    "test/math.test.js > math > division > is skipped",
                    Status::Skipped
                ),
                ("test/math.test.js > top level", Status::Passed),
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
    }

    #[test]
    fn a_run_reports_to_the_terminal_and_to_a_file() {
        let case = js::case(ID, "nt", "test/a.test.js", &["x".into()], None);
        let selection = Selection {
            cases: vec![&case],
            whole: false,
            everything: false,
        };

        let task = NodeTest.command(Path::new("/work/nt"), &selection);

        assert_eq!(task.command, "node");
        assert_eq!(task.args[0], "--test");
        assert_eq!(task.args[3], "--test-reporter=junit");
        assert_eq!(
            task.args[5..],
            ["--test-name-pattern=^(?:x)$", "test/a.test.js"]
        );
    }

    #[test]
    fn a_project_runs_node_tests_when_a_script_says_so() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts":{"test":"node --test"}}"#,
        )
        .expect("written");
        assert!(NodeTest.detects(dir.path()));
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts":{"test":"jest"}}"#,
        )
        .expect("written");
        assert!(!NodeTest.detects(dir.path()));
    }
}
