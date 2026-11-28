//! Bun's test runner (`bun test`).
//!
//! Bun cannot list tests, so they are read from the files it looks in. A
//! run writes a JUnit report to a file, which tells how each test went.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::js::{self, Package};
use super::model::{Event, TestCase};
use super::report::{self, FileReport};
use super::runner::{self, Error, OutputParser, Selection, TestRunner};
use super::walk;
use crate::tasks::Task;

const ID: &str = "bun";

/// The tests of a project that uses `bun test`.
pub(crate) struct Bun;

impl TestRunner for Bun {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "Bun"
    }

    fn icon(&self) -> &'static str {
        "bunfig.toml"
    }

    fn detects(&self, dir: &Path) -> bool {
        if dir.join("bunfig.toml").is_file() {
            return true;
        }
        Package::read(dir).is_some_and(|package| {
            package.runs("bun test")
                || ((package.has("@types/bun") || package.has("bun-types"))
                    && !["vitest", "jest", "mocha"]
                        .iter()
                        .any(|other| package.has(other)))
        })
    }

    fn discover(&self, dir: &Path, _: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let files = walk::files(dir, |path| is_test_file(&walk::relative(dir, path)));
        let label = Package::read(dir).map_or_else(|| js::folder_name(dir), |p| p.name);
        Ok(js::declared_cases(ID, &label, dir, &files))
    }

    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task {
        let report = report::fresh(dir, ID, "report.xml");
        let mut args = vec![
            "test".to_owned(),
            "--reporter=junit".to_owned(),
            format!("--reporter-outfile={}", report.display()),
        ];
        let picked = js::pick(selection);
        args.extend(picked.files);
        if let Some(pattern) = picked.pattern {
            args.extend(["-t".to_owned(), pattern]);
        }
        runner::task(self.label(), "bun", args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        FileReport::at_the_end(dir, report::path(dir, ID, "report.xml"), events)
    }
}

/// What the JUnit report says, with the tests a loop made declared.
fn events(xml: &str, dir: &Path) -> Vec<Event> {
    js::junit_events(ID, xml, dir)
}

/// Whether `path` is a file `bun test` runs: a name ending in `.test`,
/// `_test`, `.spec` or `_spec` before a JavaScript or TypeScript extension.
fn is_test_file(path: &str) -> bool {
    let Some((stem, ext)) = path
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
    else {
        return false;
    };
    matches!(
        ext,
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts"
    ) && [".test", "_test", ".spec", "_spec"]
        .iter()
        .any(|suffix| stem.ends_with(suffix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::{Status, What};

    /// What `bun test --reporter=junit` writes: a suite for the file, and
    /// one inside it for each block. Written after Bun's documentation, not
    /// captured, since Bun is not installed on the machine that made it.
    const JUNIT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="bun test" tests="3" assertions="3" failures="1" skipped="0" time="0.012">
  <testsuite name="src/math.test.ts" file="src/math.test.ts" tests="3" assertions="3" failures="1" skipped="0" time="0.005" hostname="host">
    <testsuite name="math" file="src/math.test.ts" line="1" tests="2" failures="1" time="0.003">
      <testcase name="adds" classname="math" time="0.001" file="src/math.test.ts" line="2" assertions="1" />
      <testcase name="fails" classname="math" time="0.002" file="src/math.test.ts" line="3" assertions="1">
        <failure type="AssertionError" />
      </testcase>
    </testsuite>
    <testcase name="top" classname="src/math.test.ts" time="0.001" file="src/math.test.ts" line="6" assertions="1" />
  </testsuite>
</testsuites>
"#;

    #[test]
    fn the_junit_report_names_each_test_by_file_and_blocks() {
        let events = js::junit_events(ID, JUNIT, Path::new("/work/bn"));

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
                ("src/math.test.ts > math > adds", Status::Passed),
                ("src/math.test.ts > math > fails", Status::Failed),
                ("src/math.test.ts > top", Status::Passed),
            ]
        );
    }

    #[test]
    fn the_files_are_those_bun_looks_for() {
        assert!(is_test_file("src/a.test.ts"));
        assert!(is_test_file("a_spec.js"));
        assert!(!is_test_file("src/a.ts"));
        assert!(!is_test_file("src/a.test.json"));
    }

    #[test]
    fn a_run_writes_a_junit_report() {
        let case = js::case(ID, "bn", "src/a.test.ts", &["x".into()], None);
        let selection = Selection {
            cases: vec![&case],
            whole: true,
            everything: false,
        };

        let task = Bun.command(Path::new("/work/bn"), &selection);

        assert_eq!(task.command, "bun");
        assert_eq!(&task.args[..2], ["test", "--reporter=junit"]);
        assert_eq!(task.args[3..], ["src/a.test.ts"]);
    }

    #[test]
    fn a_project_is_bun_by_its_config_or_scripts() {
        let dir = tempfile::tempdir().expect("a folder");
        assert!(!Bun.detects(dir.path()));
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts":{"test":"bun test"}}"#,
        )
        .expect("written");
        assert!(Bun.detects(dir.path()));
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"devDependencies":{"@types/bun":"1","vitest":"3"}}"#,
        )
        .expect("written");
        assert!(!Bun.detects(dir.path()));
    }
}
