//! `swift test`: the tests of a Swift package, with XCTest.
//!
//! The tests are listed with `swift test --list-tests`, which prints one
//! `Module.Class/method` a line. A run prints a line as each test ends and
//! an error line, with the file and line, for each failed assertion.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use regex::Regex;

use super::exec::{Options, capture_with};
use super::locate::Finder;
use super::model::{Event, Failure, Group, GroupKind, Place, Status, TestCase, What};
use super::runner::{self, Error, OutputParser, Selection, TestRunner};
use super::{js::folder_name, place, walk};
use crate::tasks::{Task, ansi};

const ID: &str = "swift";

/// The most characters of the `--filter` of a command.
const NAMES_BUDGET: usize = 16_000;

/// The tests of a Swift package.
pub(crate) struct Swift;

impl TestRunner for Swift {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "Swift"
    }

    fn icon(&self) -> &'static str {
        "Package.swift"
    }

    fn detects(&self, dir: &Path) -> bool {
        std::fs::read_to_string(dir.join("Package.swift"))
            .is_ok_and(|text| text.contains(".testTarget"))
    }

    fn discover(&self, dir: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let listed = capture_with(
            "swift",
            &["test", "--list-tests"],
            dir,
            &Options::listing(),
            stop,
        )
        .map_err(|error| {
            error.hinting(
                "Swift was not found on the PATH.\nInstall it from https://swift.org/install.",
            )
        })?;
        let names = listed_names(&listed.stdout);
        if names.is_empty() && !listed.success {
            return Err(Error::Failed(format!(
                "swift could not list the tests.\n{}",
                listed.said()
            )));
        }
        Ok(cases(&names, dir))
    }

    fn command(&self, _: &Path, selection: &Selection<'_>) -> Task {
        let mut args = vec!["test".to_owned()];
        if !selection.everything {
            let mut names: Vec<String> = selection
                .cases
                .iter()
                .map(|case| {
                    if selection.whole {
                        format!("{}/", regex::escape(&case.unit))
                    } else {
                        regex::escape(&listed_of(case))
                    }
                })
                .collect();
            names.sort_unstable();
            names.dedup();
            let pattern = if selection.whole {
                format!("^(?:{})", names.join("|"))
            } else {
                format!("^(?:{})$", names.join("|"))
            };
            if pattern.len() <= NAMES_BUDGET {
                args.extend(["--filter".to_owned(), pattern]);
            }
        }
        runner::task(self.label(), "swift", args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        Box::new(Output {
            dir: dir.to_path_buf(),
        })
    }
}

/// The name `swift test --list-tests` gave `case`: its module and class,
/// which are its unit, and its method.
fn listed_of(case: &TestCase) -> String {
    format!("{}/{}", case.unit, case.name)
}

/// The lines of `swift test --list-tests` that name a test.
fn listed_names(output: &str) -> Vec<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| line.contains('/') && !line.contains(' ') && !line.starts_with("warning"))
        .map(str::to_owned)
        .collect()
}

/// The cases of the listed names, placed in the package's test sources.
fn cases(names: &[String], dir: &Path) -> Vec<TestCase> {
    let label = folder_name(dir);
    let mut finder = Finder::new();
    let files = walk::files(&dir.join("Tests"), |path| walk::extension(path) == "swift");
    let declared: Vec<(PathBuf, Vec<String>, super::model::Location)> = files
        .iter()
        .flat_map(|file| {
            finder
                .declared("Swift", file)
                .into_iter()
                .map(|(path, place)| (file.clone(), path, place))
        })
        .collect();
    names
        .iter()
        .filter_map(|name| {
            let (unit, method) = name.split_once('/')?;
            let class = unit.rsplit('.').next().unwrap_or(unit);
            let found = declared.iter().find(|(_, path, _)| {
                path.len() == 2 && path[0] == class && path[1] == method.trim_end_matches("()")
            });
            let mut groups = vec![Group::new(GroupKind::Package, &label)];
            groups.extend(
                found.map(|(file, ..)| Group::new(GroupKind::File, walk::relative(dir, file))),
            );
            groups.push(Group::new(GroupKind::Module, class));
            Some(TestCase {
                runner: ID,
                groups,
                name: method.to_owned(),
                project: String::new(),
                unit: unit.to_owned(),
                scope: None,
                // The run prints the class and the method, not the module.
                filter: format!("{class}/{method}"),
                location: found.map(|(_, _, place)| place.clone()),
            })
        })
        .collect()
}

static CASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^Test Case '(?:-\[(?:[\w]+\.)?(?P<mac_class>\w+) (?P<mac_method>\w+)\]|(?:[\w]+\.)?(?P<class>\w+)\.(?P<method>\w+))' (?P<result>passed|failed|skipped) \((?P<seconds>[\d.]+) seconds\)\.?$")
        .expect("a valid pattern")
});
static ERROR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<path>.+\.swift):(?P<line>\d+)(?::\d+)?: error: (?:-\[(?:\w+\.)?(?P<mac_class>\w+) (?P<mac_method>\w+)\]|(?:\w+\.)?(?P<class>\w+)\.(?P<method>\w+)) : (?P<message>.*)$")
        .expect("a valid pattern")
});

/// Reads the output of `swift test`.
#[derive(Default)]
struct Output {
    dir: PathBuf,
}

/// The name of a test in a line: `Class/method`, whichever platform wrote
/// it.
fn name_of(found: &regex::Captures<'_>) -> Option<String> {
    let class = found.name("mac_class").or_else(|| found.name("class"))?;
    let method = found.name("mac_method").or_else(|| found.name("method"))?;
    Some(format!("{}/{}", class.as_str(), method.as_str()))
}

impl OutputParser for Output {
    fn feed(&mut self, raw: &str) -> Vec<Event> {
        let line = ansi::strip(raw);
        let line = line.trim_end();
        if let Some(found) = ERROR.captures(line) {
            let Some(name) = name_of(&found) else {
                return Vec::new();
            };
            return vec![Event {
                scope: None,
                name,
                what: What::Failure(Failure {
                    message: found["message"].to_owned(),
                    place: found["line"].parse().ok().map(|line| {
                        place::within(
                            Place {
                                path: found["path"].to_owned(),
                                line,
                                column: 1,
                            },
                            &self.dir,
                        )
                    }),
                }),
            }];
        }
        let Some(found) = CASE.captures(line) else {
            return Vec::new();
        };
        let Some(name) = name_of(&found) else {
            return Vec::new();
        };
        let status = match &found["result"] {
            "passed" => Status::Passed,
            "failed" => Status::Failed,
            _ => Status::Skipped,
        };
        let took = found["seconds"]
            .parse::<f64>()
            .ok()
            .map(Duration::from_secs_f64);
        Event::ended(name, status, took, None)
    }

    fn finish(&mut self) -> Vec<Event> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `swift test --list-tests` prints, after Swift's documentation.
    const LIST: &str = "Building for debugging...\nBuild complete! (0.10s)\nDemoTests.MathTests/testAdds\nDemoTests.MathTests/testFails\nDemoTests.TextTests/testTrims\n";

    /// What `swift test` prints on macOS, after XCTest's documentation.
    const RUN: &str = "Test Suite 'MathTests' started at 2026-11-24 10:00:00.000.\nTest Case '-[DemoTests.MathTests testAdds]' started.\nTest Case '-[DemoTests.MathTests testAdds]' passed (0.001 seconds).\nTest Case '-[DemoTests.MathTests testFails]' started.\n/p/Tests/DemoTests/MathTests.swift:12: error: -[DemoTests.MathTests testFails] : XCTAssertEqual failed: (\"2\") is not equal to (\"3\")\nTest Case '-[DemoTests.MathTests testFails]' failed (0.002 seconds).\nTest Case 'TextTests.testTrims' skipped (0.000 seconds).\n";

    #[test]
    fn the_listed_names_are_modules_classes_and_methods() {
        assert_eq!(
            listed_names(LIST),
            [
                "DemoTests.MathTests/testAdds",
                "DemoTests.MathTests/testFails",
                "DemoTests.TextTests/testTrims",
            ]
        );
    }

    #[test]
    fn a_name_is_placed_in_the_class_that_declares_it() {
        let dir = tempfile::tempdir().expect("a folder");
        let tests = dir.path().join("Tests").join("DemoTests");
        std::fs::create_dir_all(&tests).expect("a folder");
        std::fs::write(
            tests.join("MathTests.swift"),
            "final class MathTests: XCTestCase {\n    func testAdds() {}\n}\n",
        )
        .expect("written");

        let cases = cases(&["DemoTests.MathTests/testAdds".to_owned()], dir.path());

        assert_eq!(cases[0].filter, "MathTests/testAdds");
        assert_eq!(cases[0].unit, "DemoTests.MathTests");
        assert_eq!(cases[0].location.as_ref().map(|place| place.line), Some(1));
        assert_eq!(cases[0].groups[1].label, "Tests/DemoTests/MathTests.swift");
    }

    #[test]
    fn each_line_tells_a_test_as_it_ends_and_an_error_says_why() {
        let mut output = Output { dir: "/p".into() };

        let events: Vec<Event> = RUN.lines().flat_map(|line| output.feed(line)).collect();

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
                ("MathTests/testAdds", Status::Passed),
                ("MathTests/testFails", Status::Failed),
                ("TextTests/testTrims", Status::Skipped),
            ]
        );
        let failure = events.iter().find_map(|event| match &event.what {
            What::Failure(failure) => Some(failure),
            _ => None,
        });
        let failure = failure.expect("a failure");
        assert!(failure.message.starts_with("XCTAssertEqual failed"));
        assert_eq!(failure.place.as_ref().map(|place| place.line), Some(12));
    }

    #[test]
    fn a_run_filters_by_listed_name_or_by_class() {
        let case = cases(
            &["DemoTests.MathTests/testAdds".to_owned()],
            Path::new("/none"),
        )
        .remove(0);
        let selection = |whole| Selection {
            cases: vec![&case],
            whole,
            everything: false,
        };

        let some = Swift.command(Path::new("/p"), &selection(false));
        let class = Swift.command(Path::new("/p"), &selection(true));

        assert_eq!(
            some.args,
            ["test", "--filter", r"^(?:DemoTests\.MathTests/testAdds)$"]
        );
        assert_eq!(
            class.args,
            ["test", "--filter", r"^(?:DemoTests\.MathTests/)"]
        );
    }
}
