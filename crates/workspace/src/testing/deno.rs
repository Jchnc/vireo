//! Deno's test runner (`deno test`).
//!
//! Deno cannot list tests, so they are read from the files it looks in. A
//! run writes a JUnit report to a file, which tells how each test went.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::js;
use super::model::{Event, TestCase};
use super::report::{self, FileReport};
use super::runner::{self, Debugger, Error, OutputParser, Selection, TestRunner};
use super::walk;
use crate::tasks::Task;

const ID: &str = "deno";

/// The tests of a Deno project.
pub(crate) struct Deno;

impl TestRunner for Deno {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "Deno"
    }

    fn icon(&self) -> &'static str {
        "deno.json"
    }

    fn detects(&self, dir: &Path) -> bool {
        dir.join("deno.json").is_file() || dir.join("deno.jsonc").is_file()
    }

    fn discover(&self, dir: &Path, _: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let files = walk::files(dir, |path| is_test_file(&walk::relative(dir, path)));
        let label = js::folder_name(dir);
        Ok(js::declared_cases(ID, &label, dir, &files))
    }

    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task {
        let report = report::fresh(dir, ID, "report.xml");
        let mut args = vec![
            "test".to_owned(),
            format!("--junit-path={}", report.display()),
        ];
        let picked = js::pick(selection);
        if let Some(pattern) = picked.pattern {
            args.extend(["--filter".to_owned(), format!("/{pattern}/")]);
        }
        args.extend(picked.files);
        runner::task(self.label(), "deno", args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        FileReport::at_the_end(dir, report::path(dir, ID, "report.xml"), events)
    }

    fn debugger(&self) -> Option<Debugger> {
        Some(Debugger::Deno)
    }
}

/// What the JUnit report says, with the tests a loop made declared.
fn events(xml: &str, dir: &Path) -> Vec<Event> {
    js::junit_events(ID, xml, dir)
}

/// Whether `path` is a file `deno test` runs: `test.ts` and the names that
/// end in `.test` or `_test`, with a JavaScript or TypeScript extension.
fn is_test_file(path: &str) -> bool {
    let Some((stem, ext)) = path
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
    else {
        return false;
    };
    matches!(ext, "js" | "jsx" | "mjs" | "ts" | "tsx" | "mts")
        && (stem == "test"
            || stem
                .rsplit_once('.')
                .is_some_and(|(_, last)| last == "test")
            || stem.ends_with("_test"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::{Status, What};

    /// What `deno test --junit-path` writes: a suite for each file, named
    /// by its URL. Written after Deno's documentation, not captured, since
    /// Deno is not installed on the machine that made it.
    const JUNIT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="deno test" tests="2" failures="1" errors="0" time="0.01">
<testsuite name="file:///work/dn/math_test.ts" tests="2" disabled="0" errors="0" failures="1">
<testcase name="adds" classname="file:///work/dn/math_test.ts" time="0.001" />
<testcase name="fails" classname="file:///work/dn/math_test.ts" time="0.002">
<failure message="AssertionError: Values are not equal.">AssertionError: Values are not equal.
    at assertEquals (https://jsr.io/@std/assert/1.0.0/equals.ts:12:9)
    at file:///work/dn/math_test.ts:7:3</failure>
</testcase>
</testsuite>
</testsuites>
"#;

    #[test]
    fn the_junit_report_names_each_test_by_its_file_url() {
        let events = js::junit_events(ID, JUNIT, Path::new("/work/dn"));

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
                ("math_test.ts > adds", Status::Passed),
                ("math_test.ts > fails", Status::Failed),
            ]
        );
    }

    #[test]
    fn the_files_are_those_deno_looks_for() {
        assert!(is_test_file("math_test.ts"));
        assert!(is_test_file("src/math.test.tsx"));
        assert!(is_test_file("test.ts"));
        assert!(!is_test_file("math.ts"));
    }

    #[test]
    fn a_run_filters_by_name_and_writes_a_junit_report() {
        let case = js::case(ID, "dn", "math_test.ts", &["adds".into()], None);
        let selection = Selection {
            cases: vec![&case],
            whole: false,
            everything: false,
        };

        let task = Deno.command(Path::new("/work/dn"), &selection);

        assert_eq!(task.command, "deno");
        assert_eq!(task.args[0], "test");
        assert_eq!(task.args[2..], ["--filter", "/^(?:adds)$/", "math_test.ts"]);
    }
}
