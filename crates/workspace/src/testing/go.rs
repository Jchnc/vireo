//! `go test`: the tests of a Go module.
//!
//! Tests are listed with `go test -list`, which prints the test names of
//! each package followed by the package's own line. A run prints the
//! events of `go test -json`, one JSON object a line, as the tests happen.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::Deserialize;

use super::exec::{Options, capture_with};
use super::locate::Finder;
use super::model::{Event, Failure, Group, GroupKind, Place, Status, TestCase};
use super::runner::{self, Error, OutputParser, Selection, TestRunner};
use super::walk;
use crate::tasks::Task;

const ID: &str = "go";

/// The most characters of the `-run` pattern of a command.
const NAMES_BUDGET: usize = 16_000;

/// The Go tests of a module.
pub(crate) struct GoTest;

impl TestRunner for GoTest {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "go test"
    }

    fn icon(&self) -> &'static str {
        "go.mod"
    }

    fn detects(&self, dir: &Path) -> bool {
        dir.join("go.mod").is_file() || dir.join("go.work").is_file()
    }

    fn discover(&self, dir: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let listed = capture_with(
            "go",
            &["test", "-list", ".", "./..."],
            dir,
            &Options::listing(),
            stop,
        )
        .map_err(|error| {
            error.hinting("Go was not found on the PATH.\nInstall it from https://go.dev/dl.")
        })?;
        let packages = packages(&listed.stdout);
        if packages.is_empty() && !listed.success {
            return Err(Error::Failed(format!(
                "go could not list the tests.\n{}",
                listed.said()
            )));
        }
        let module = module_path(dir);
        let mut finder = Finder::new();
        Ok(packages
            .iter()
            .flat_map(|package| cases_of(package, module.as_deref(), dir, &mut finder))
            .collect())
    }

    fn command(&self, _: &Path, selection: &Selection<'_>) -> Task {
        let mut args: Vec<String> = ["test", "-json"].map(str::to_owned).to_vec();
        let mut packages: Vec<&str> = selection
            .cases
            .iter()
            .map(|case| case.unit.as_str())
            .collect();
        packages.sort_unstable();
        packages.dedup();
        if !selection.whole {
            let mut names: Vec<&str> = selection
                .cases
                .iter()
                .filter_map(|case| case.filter.rsplit_once("::").map(|(_, name)| name))
                .collect();
            names.sort_unstable();
            names.dedup();
            let pattern = format!("^(?:{})$", names.join("|"));
            if pattern.len() <= NAMES_BUDGET {
                args.extend(["-run".to_owned(), pattern]);
            }
        }
        if selection.everything {
            args.push("./...".to_owned());
        } else {
            args.extend(packages.into_iter().map(str::to_owned));
        }
        runner::task(self.label(), "go", args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        Box::new(Events {
            dir: dir.to_path_buf(),
            module: module_path(dir),
            ..Events::default()
        })
    }
}

/// A package `go test -list` printed, with its tests.
#[derive(Debug, PartialEq, Eq)]
struct Package {
    path: String,
    tests: Vec<String>,
}

/// The packages in the output of `go test -list . ./...`: the names of a
/// package's tests are printed before its `ok` line.
fn packages(output: &str) -> Vec<Package> {
    let mut found = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for line in output.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        match fields.as_slice() {
            ["ok", path, ..] => {
                found.push(Package {
                    path: (*path).to_owned(),
                    tests: std::mem::take(&mut names),
                });
            }
            ["?" | "FAIL", ..] => names.clear(),
            [name] if name.starts_with("Test") => names.push((*name).to_owned()),
            _ => {}
        }
    }
    found.retain(|package| !package.tests.is_empty());
    found
}

/// The module `go.mod` declares.
fn module_path(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("go.mod")).ok()?;
    text.lines()
        .find_map(|line| line.trim().strip_prefix("module "))
        .map(|name| name.trim().trim_matches('"').to_owned())
}

/// The folder of the package `package` of the module `module` in `root`:
/// the part of its path after the module's.
fn package_dir(root: &Path, module: Option<&str>, package: &str) -> PathBuf {
    let relative = module
        .and_then(|module| package.strip_prefix(module))
        .map_or("", |rest| rest.trim_start_matches('/'));
    root.join(relative)
}

/// The cases of a package: its tests are in the `_test.go` files of its
/// folder.
fn cases_of(
    package: &Package,
    module: Option<&str>,
    root: &Path,
    finder: &mut Finder,
) -> Vec<TestCase> {
    let folder = package_dir(root, module, &package.path);
    let relative = walk::relative(root, &folder);
    let files: Vec<PathBuf> = walk::files(&folder, |path| {
        path.parent() == Some(folder.as_path()) && path.to_string_lossy().ends_with("_test.go")
    });
    let label = if relative.is_empty() {
        module.unwrap_or(&package.path).to_owned()
    } else {
        relative.clone()
    };
    package
        .tests
        .iter()
        .map(|name| {
            let found = files.iter().find_map(|file| {
                finder
                    .declared("Go", file)
                    .into_iter()
                    .find(|(path, _)| path == std::slice::from_ref(name))
                    .map(|(_, place)| place)
            });
            let mut groups = vec![Group::new(GroupKind::Package, label.as_str())];
            if let Some(place) = &found {
                groups.push(Group::new(
                    GroupKind::File,
                    walk::relative(root, &place.file),
                ));
            }
            TestCase {
                runner: ID,
                groups,
                name: name.clone(),
                project: String::new(),
                unit: package.path.clone(),
                scope: None,
                filter: format!("{}::{name}", package.path),
                location: found,
            }
        })
        .collect()
}

/// An event of `go test -json`.
#[derive(Deserialize)]
struct Line {
    #[serde(rename = "Action", default)]
    action: String,
    #[serde(rename = "Package", default)]
    package: String,
    #[serde(rename = "Test", default)]
    test: Option<String>,
    #[serde(rename = "Elapsed", default)]
    elapsed: Option<f64>,
    #[serde(rename = "Output", default)]
    output: Option<String>,
}

/// Reads the output of `go test -json`. Lines that the terminal broke in
/// two are put together again.
#[derive(Default)]
struct Events {
    dir: PathBuf,
    module: Option<String>,
    /// The start of a line that did not parse yet.
    partial: String,
    /// What each running test printed, by its name.
    output: std::collections::HashMap<(String, String), Vec<String>>,
}

impl OutputParser for Events {
    fn feed(&mut self, line: &str) -> Vec<Event> {
        let line = line.trim_end();
        if line.starts_with('{') {
            self.partial.clear();
        }
        if !self.partial.is_empty() || line.starts_with('{') {
            self.partial.push_str(line);
        }
        let Ok(event) = serde_json::from_str::<Line>(&self.partial) else {
            // Anything that is not the start of an object is not an event.
            if self.partial.len() > 64_000 {
                self.partial.clear();
            }
            return Vec::new();
        };
        self.partial.clear();
        self.event(event)
    }

    fn finish(&mut self) -> Vec<Event> {
        Vec::new()
    }
}

impl Events {
    fn event(&mut self, event: Line) -> Vec<Event> {
        let Some(test) = event.test else {
            return Vec::new();
        };
        let key = (event.package.clone(), test.clone());
        match event.action.as_str() {
            "output" => {
                if let Some(text) = event.output {
                    self.output.entry(key).or_default().push(text);
                }
                Vec::new()
            }
            "pass" | "fail" | "skip" => {
                // Subtests are not in the tree: their parents report them.
                if test.contains('/') {
                    self.output.remove(&key);
                    return Vec::new();
                }
                let status = match event.action.as_str() {
                    "pass" => Status::Passed,
                    "fail" => Status::Failed,
                    _ => Status::Skipped,
                };
                let took = event
                    .elapsed
                    .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
                    .map(Duration::from_secs_f64);
                let printed = self.output.remove(&key).unwrap_or_default();
                let failure =
                    (status == Status::Failed).then(|| self.failure(&event.package, &printed));
                let name = format!("{}::{test}", event.package);
                Event::ended(name, status, took, failure)
            }
            _ => Vec::new(),
        }
    }

    /// Why a test failed: the lines it printed that are not the framework's
    /// own, and the first `file.go:12:` among them.
    fn failure(&self, package: &str, printed: &[String]) -> Failure {
        let lines: Vec<&str> = printed
            .iter()
            .flat_map(|text| text.lines())
            .map(str::trim)
            .filter(|line| {
                !line.is_empty()
                    && !line.starts_with("=== ")
                    && !line.starts_with("--- ")
                    && !line.starts_with("FAIL")
                    && !line.starts_with("PASS")
            })
            .collect();
        let folder = package_dir(&self.dir, self.module.as_deref(), package);
        let place = lines.iter().find_map(|line| {
            let (path, rest) = line.split_once(".go:")?;
            let (number, _) = rest.split_once(':')?;
            // `go test` prints the name of the file, which is in the package.
            Some(Place {
                path: folder
                    .join(format!("{path}.go"))
                    .to_string_lossy()
                    .into_owned(),
                line: number.parse().ok()?,
                column: 1,
            })
        });
        Failure {
            message: if lines.is_empty() {
                "The test failed.".to_owned()
            } else {
                lines.join("\n")
            },
            place,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::What;

    /// What `go test -list . ./...` prints for a module with two packages
    /// and one without tests, written after Go's documentation.
    const LIST: &str = "TestAdd\nTestSubtract\nok  \texample.com/demo\t0.003s\n?   \texample.com/demo/cmd\t[no test files]\nTestParse\nok  \texample.com/demo/text\t0.002s\n";

    /// What `go test -json` prints for a run of `example.com/demo`, written
    /// after Go's documentation.
    const RUN: &str = r#"{"Time":"2026-11-24T10:00:00Z","Action":"start","Package":"example.com/demo"}
{"Time":"2026-11-24T10:00:00Z","Action":"run","Package":"example.com/demo","Test":"TestAdd"}
{"Time":"2026-11-24T10:00:00Z","Action":"output","Package":"example.com/demo","Test":"TestAdd","Output":"=== RUN   TestAdd\n"}
{"Time":"2026-11-24T10:00:00Z","Action":"output","Package":"example.com/demo","Test":"TestAdd","Output":"--- PASS: TestAdd (0.00s)\n"}
{"Time":"2026-11-24T10:00:00Z","Action":"pass","Package":"example.com/demo","Test":"TestAdd","Elapsed":0}
{"Time":"2026-11-24T10:00:00Z","Action":"run","Package":"example.com/demo","Test":"TestSubtract"}
{"Time":"2026-11-24T10:00:00Z","Action":"output","Package":"example.com/demo","Test":"TestSubtract","Output":"=== RUN   TestSubtract\n"}
{"Time":"2026-11-24T10:00:00Z","Action":"output","Package":"example.com/demo","Test":"TestSubtract","Output":"    math_test.go:14: got 3, want 2\n"}
{"Time":"2026-11-24T10:00:00Z","Action":"output","Package":"example.com/demo","Test":"TestSubtract","Output":"--- FAIL: TestSubtract (0.01s)\n"}
{"Time":"2026-11-24T10:00:00Z","Action":"fail","Package":"example.com/demo","Test":"TestSubtract","Elapsed":0.01}
{"Time":"2026-11-24T10:00:00Z","Action":"run","Package":"example.com/demo","Test":"TestSub/case"}
{"Time":"2026-11-24T10:00:00Z","Action":"skip","Package":"example.com/demo","Test":"TestSub/case","Elapsed":0}
{"Time":"2026-11-24T10:00:00Z","Action":"output","Package":"example.com/demo","Output":"FAIL\n"}
{"Time":"2026-11-24T10:00:00Z","Action":"fail","Package":"example.com/demo","Elapsed":0.02}
"#;

    #[test]
    fn the_names_before_a_package_line_are_its_tests() {
        assert_eq!(
            packages(LIST),
            [
                Package {
                    path: "example.com/demo".to_owned(),
                    tests: vec!["TestAdd".to_owned(), "TestSubtract".to_owned()],
                },
                Package {
                    path: "example.com/demo/text".to_owned(),
                    tests: vec!["TestParse".to_owned()],
                },
            ]
        );
        assert_eq!(
            packages("# example.com/demo\nFAIL\texample.com/demo [build failed]\n"),
            []
        );
    }

    #[test]
    fn a_package_is_a_folder_of_the_module_with_its_tests_in_files() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::create_dir(dir.path().join("text")).expect("a folder");
        std::fs::write(
            dir.path().join("text").join("parse_test.go"),
            "package text\n\nimport \"testing\"\n\nfunc TestParse(t *testing.T) {}\n",
        )
        .expect("written");
        let package = Package {
            path: "example.com/demo/text".to_owned(),
            tests: vec!["TestParse".to_owned()],
        };

        let cases = cases_of(
            &package,
            Some("example.com/demo"),
            dir.path(),
            &mut Finder::new(),
        );

        assert_eq!(cases[0].filter, "example.com/demo/text::TestParse");
        assert_eq!(cases[0].location.as_ref().map(|place| place.line), Some(4));
        let labels: Vec<&str> = cases[0].groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(labels, ["text", "text/parse_test.go"]);
    }

    #[test]
    fn the_events_tell_each_test_and_why_one_failed() {
        let mut events = Events::default();

        let all: Vec<Event> = RUN.lines().flat_map(|line| events.feed(line)).collect();

        let finished: Vec<(&str, Status)> = all
            .iter()
            .filter_map(|event| match &event.what {
                What::Finished(status) => Some((event.name.as_str(), *status)),
                _ => None,
            })
            .collect();
        assert_eq!(
            finished,
            [
                ("example.com/demo::TestAdd", Status::Passed),
                ("example.com/demo::TestSubtract", Status::Failed),
            ]
        );
        let failure = all.iter().find_map(|event| match &event.what {
            What::Failure(failure) => Some(failure),
            _ => None,
        });
        let failure = failure.expect("a failure");
        assert_eq!(failure.message, "math_test.go:14: got 3, want 2");
        assert_eq!(failure.place.as_ref().map(|place| place.line), Some(14));
        assert!(
            all.iter()
                .any(|event| event.what == What::Took(Duration::from_millis(10)))
        );
    }

    #[test]
    fn an_event_the_terminal_broke_in_two_is_put_together() {
        let mut events = Events::default();
        let line = r#"{"Action":"pass","Package":"p","Test":"TestX","Elapsed":0.5}"#;
        let (first, second) = line.split_at(30);

        assert_eq!(events.feed(first), []);
        let rest = events.feed(second);

        assert_eq!(rest[0].name, "p::TestX");
        assert_eq!(events.feed("not json"), []);
    }

    #[test]
    fn a_run_names_the_tests_and_the_packages() {
        let case = cases_of(
            &Package {
                path: "example.com/demo".to_owned(),
                tests: vec!["TestAdd".to_owned()],
            },
            Some("example.com/demo"),
            Path::new("/none"),
            &mut Finder::new(),
        )
        .remove(0);
        let selection = |whole, everything| Selection {
            cases: vec![&case],
            whole,
            everything,
        };

        let some = GoTest.command(Path::new("/p"), &selection(false, false));
        let all = GoTest.command(Path::new("/p"), &selection(true, true));

        assert_eq!(
            some.args,
            ["test", "-json", "-run", "^(?:TestAdd)$", "example.com/demo"]
        );
        assert_eq!(all.args, ["test", "-json", "./..."]);
    }
}
