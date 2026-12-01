//! `go test`: the tests of a Go module.
//!
//! Tests are listed with `go test -list`, which prints the test names of
//! each package followed by the package's own line. A run is `go test -v`,
//! whose output is what people read in the terminal and what the Test
//! Explorer takes each test's outcome from: `go test -json` would fill the
//! terminal with one JSON object a line.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use regex::Regex;

use super::exec::{Options, capture_with};
use super::locate::Finder;
use super::model::{Event, Failure, Group, GroupKind, Place, Status, TestCase};
use super::runner::{self, Debugger, Error, OutputParser, Selection, TestRunner};
use super::walk;
use crate::tasks::{Task, ansi};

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
        let mut args: Vec<String> = ["test", "-v"].map(str::to_owned).to_vec();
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
        Box::new(Verbose {
            dir: dir.to_path_buf(),
            module: module_path(dir),
            ..Verbose::default()
        })
    }

    fn debugger(&self) -> Option<Debugger> {
        Some(Debugger::Delve)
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

/// The folder of the Go package `package`, which a test of the project at `root` is of.
pub(crate) fn package_folder(root: &Path, package: &str) -> PathBuf {
    package_dir(root, module_path(root).as_deref(), package)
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

/// `--- FAIL: TestSub/case (0.01s)`, indented as deep as the test is
/// nested.
static RESULT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<indent>\s*)--- (?P<verdict>PASS|FAIL|SKIP): (?P<name>\S+) \((?P<seconds>[0-9.]+)s\)",
    )
    .expect("valid pattern")
});
/// `=== RUN   TestAdd`: a test starts, or goes on after others ran.
static MARKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^=== (?:RUN|NAME|CONT|PAUSE)\s+(?P<name>\S+)").expect("valid pattern")
});
/// The line that ends a package's output: `ok  example.com/demo  0.003s`,
/// `FAIL  example.com/demo  0.01s`, `FAIL  example.com/demo [build failed]`
/// and `?   example.com/demo/cmd  [no test files]`. A terminal turns the
/// tabs Go prints into spaces.
static PACKAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<verdict>ok|FAIL|\?)\s+(?P<package>\S+)\s+(?:[0-9.]+s|\(cached\)|\[[^\]]*\])")
        .expect("valid pattern")
});

/// A top-level test of the package being read, which ended.
struct Done {
    name: String,
    status: Status,
    took: Option<Duration>,
    /// What it printed, in the order it did.
    printed: Vec<String>,
}

/// Reads the output of `go test -v`, which is what a person reads too.
///
/// Go prints the output of a package together and ends it with the
/// package's own line, so what the tests of a package did is told when that
/// line comes: only then is it known which package they belong to.
#[derive(Default)]
struct Verbose {
    dir: PathBuf,
    module: Option<String>,
    /// The tests of the package being read that ended.
    done: Vec<Done>,
    /// What the tests that still run printed, by name.
    printed: HashMap<String, Vec<String>>,
    /// The test whose output the lines go on to be: the one that started or
    /// went on last. A test's own line is followed by the lines of its
    /// subtests, and a panic comes after it.
    focus: Option<String>,
}

impl OutputParser for Verbose {
    fn feed(&mut self, line: &str) -> Vec<Event> {
        let line = ansi::strip(line);
        let line = line.trim_end();
        if let Some(found) = PACKAGE.captures(line) {
            return self.end_package(&found["package"], &found["verdict"], line);
        }
        if let Some(found) = RESULT.captures(line) {
            // A subtest is shown by its parent.
            if found["indent"].is_empty() {
                let name = found["name"].to_owned();
                let seconds: f64 = found["seconds"].parse().unwrap_or(-1.0);
                self.done.push(Done {
                    status: match &found["verdict"] {
                        "PASS" => Status::Passed,
                        "FAIL" => Status::Failed,
                        _ => Status::Skipped,
                    },
                    took: (seconds.is_finite() && seconds >= 0.0)
                        .then(|| Duration::from_secs_f64(seconds)),
                    printed: self.printed.remove(&name).unwrap_or_default(),
                    name: name.clone(),
                });
                self.focus = Some(name);
            }
            return Vec::new();
        }
        if let Some(found) = MARKER.captures(line) {
            let top = found["name"].split('/').next().unwrap_or_default();
            self.focus = Some(top.to_owned());
            return Vec::new();
        }
        let framework =
            matches!(line.trim(), "PASS" | "FAIL" | "") || line.starts_with("exit status ");
        if let (false, Some(name)) = (framework, self.focus.clone()) {
            self.printed_by(&name).push(line.to_owned());
        }
        Vec::new()
    }

    fn finish(&mut self) -> Vec<Event> {
        // The line of the package never came: the run was cut short, and
        // there is no telling which package the tests are of.
        self.done.clear();
        self.printed.clear();
        Vec::new()
    }
}

impl Verbose {
    /// What the test `name` printed, whether it ended or not.
    fn printed_by(&mut self, name: &str) -> &mut Vec<String> {
        match self.done.iter().rposition(|done| done.name == name) {
            Some(at) => &mut self.done[at].printed,
            None => self.printed.entry(name.to_owned()).or_default(),
        }
    }

    /// The package `package` ended, as `verdict` says: what its tests did.
    fn end_package(&mut self, package: &str, verdict: &str, line: &str) -> Vec<Event> {
        let tests = std::mem::take(&mut self.done);
        self.printed.clear();
        self.focus = None;
        // A package that did not build ran nothing.
        if verdict == "?" || line.contains("[build failed]") || line.contains("[setup failed]") {
            return Vec::new();
        }
        tests
            .into_iter()
            .flat_map(|done| {
                let failure =
                    (done.status == Status::Failed).then(|| self.failure(package, &done.printed));
                Event::ended(
                    format!("{package}::{}", done.name),
                    done.status,
                    done.took,
                    failure,
                )
            })
            .collect()
    }

    /// Why a test failed: the lines it printed that are not the framework's
    /// own, and the first `file.go:12:` among them. A panic prints the stack
    /// of the goroutine after its message: the message ends where the stack
    /// starts, and the place is the first frame of the code that is not Go's
    /// own.
    fn failure(&self, package: &str, printed: &[String]) -> Failure {
        let lines: Vec<&str> = printed
            .iter()
            .map(String::as_str)
            .filter(|line| {
                let line = line.trim();
                !line.is_empty() && !line.starts_with("=== ") && !line.starts_with("--- ")
            })
            .collect();
        let (message, stack) = lines.split_at(
            lines
                .iter()
                .position(|line| GOROUTINE.is_match(line))
                .unwrap_or(lines.len()),
        );
        let folder = package_dir(&self.dir, self.module.as_deref(), package);
        let place = message
            .iter()
            .find_map(|line| {
                let (path, rest) = line.trim().split_once(".go:")?;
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
            })
            .or_else(|| frame(stack));
        let message: Vec<&str> = message.iter().map(|line| line.trim()).collect();
        Failure {
            message: if message.is_empty() {
                "The test failed.".to_owned()
            } else {
                message.join(
                    "
",
                )
            },
            place,
        }
    }
}

/// `goroutine 18 [running]:`, which starts the stack a panic prints.
static GOROUTINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^goroutine \d+ \[").expect("valid pattern"));
/// The line of a stack frame that names the file, indented, with the line
/// after a colon: `/path/a_test.go:49 +0x28`.
static FRAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s+(?P<path>.+\.go):(?P<line>\d+)(?: \+0x[0-9a-f]+)?$").expect("valid pattern")
});

/// The place of the first frame of `stack` that is not the runtime's or the
/// testing package's: the function a frame's file line belongs to is the
/// line before it, at the left margin.
fn frame(stack: &[&str]) -> Option<Place> {
    let mut function = "";
    for line in stack {
        if let Some(found) = FRAME.captures(line) {
            let own = !["testing.", "runtime.", "panic(", "created by "]
                .iter()
                .any(|own| function.starts_with(own));
            if own {
                return Some(Place {
                    path: found["path"].to_owned(),
                    line: found["line"].parse().ok()?,
                    column: 1,
                });
            }
        } else if !line.starts_with(char::is_whitespace) {
            function = line;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::What;

    /// What `go test -list . ./...` prints for a module with two packages
    /// and one without tests, written after Go's documentation.
    const LIST: &str = "TestAdd\nTestSubtract\nok  \texample.com/demo\t0.003s\n?   \texample.com/demo/cmd\t[no test files]\nTestParse\nok  \texample.com/demo/text\t0.002s\n";

    /// What `go test -v ./...` prints for a module with two packages that
    /// have tests and one that has none, written after Go's documentation.
    const RUN: &str = include_str!("fixtures/go-verbose.txt");

    /// The events of the lines of `output`.
    fn read(output: &str) -> Vec<Event> {
        let mut parser = Verbose::default();
        let mut events: Vec<Event> = output.lines().flat_map(|line| parser.feed(line)).collect();
        events.extend(parser.finish());
        events
    }

    fn finished(events: &[Event]) -> Vec<(&str, Status)> {
        events
            .iter()
            .filter_map(|event| match &event.what {
                What::Finished(status) => Some((event.name.as_str(), *status)),
                _ => None,
            })
            .collect()
    }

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
    fn the_output_tells_each_test_by_package_and_why_one_failed() {
        let all = read(RUN);

        assert_eq!(
            finished(&all),
            [
                ("example.com/demo::TestAdd", Status::Passed),
                ("example.com/demo::TestSubtract", Status::Failed),
                ("example.com/demo::TestTable", Status::Passed),
                ("example.com/demo::TestSlow", Status::Skipped),
                ("example.com/demo/text::TestParse", Status::Passed),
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
    fn a_tests_outcome_is_told_when_its_package_ends() {
        let mut parser = Verbose::default();
        let lines: Vec<&str> = RUN.lines().collect();
        let at = lines
            .iter()
            .position(|line| line.starts_with("FAIL\t"))
            .expect("the line of the first package");

        let before: Vec<Event> = lines[..at]
            .iter()
            .flat_map(|line| parser.feed(line))
            .collect();
        let at_the_end = parser.feed(lines[at]);

        assert_eq!(before, []);
        assert_eq!(finished(&at_the_end).len(), 4, "{at_the_end:#?}");
    }

    #[test]
    fn the_terminal_shows_spaces_where_go_printed_tabs() {
        let output = RUN.replace('\t', "  ");

        assert_eq!(finished(&read(&output)), finished(&read(RUN)));
        assert_eq!(finished(&read(&output)).len(), 5);
    }

    #[test]
    fn tests_that_run_in_parallel_keep_their_own_output() {
        let output = "\
=== RUN   TestA
=== PAUSE TestA
=== RUN   TestB
=== PAUSE TestB
=== CONT  TestA
=== CONT  TestB
=== NAME  TestA
    a_test.go:3: a is wrong
=== NAME  TestB
    b_test.go:7: b is wrong
--- FAIL: TestA (0.00s)
--- FAIL: TestB (0.00s)
FAIL
FAIL\texample.com/demo\t0.01s
";

        let events = read(output);

        let messages: Vec<(&str, &str)> = events
            .iter()
            .filter_map(|event| match &event.what {
                What::Failure(failure) => Some((event.name.as_str(), failure.message.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            messages,
            [
                ("example.com/demo::TestA", "a_test.go:3: a is wrong"),
                ("example.com/demo::TestB", "b_test.go:7: b is wrong"),
            ]
        );
    }

    #[test]
    fn a_panic_after_a_failed_test_is_why_it_failed() {
        let output = "\
=== RUN   TestBoom
--- FAIL: TestBoom (0.00s)
panic: index out of range [3] with length 3 [recovered]
\tpanic: index out of range [3] with length 3
FAIL\texample.com/demo\t0.01s
";

        let events = read(output);

        let failure = events
            .iter()
            .find_map(|event| match &event.what {
                What::Failure(failure) => Some(failure),
                _ => None,
            })
            .expect("a failure");
        assert!(
            failure.message.starts_with("panic: index out of range"),
            "{failure:?}"
        );
    }

    /// What Go 1.27 printed for a test that wrote to a nil map, in a folder
    /// with spaces in its name, as a terminal shows it.
    const PANIC: &str = "=== RUN   TestPanics
--- FAIL: TestPanics (0.00s)
panic: assignment to entry in nil map [recovered, repanicked]

goroutine 18 [running]:
testing.tRunner.func1.2({0x7ff717015a30, 0x7ff71704e4e0})
        C:/Users/Ada Lovelace/Temp/go/src/testing/testing.go:2125 +0x239
testing.tRunner.func1()
        C:/Users/Ada Lovelace/Temp/go/src/testing/testing.go:2128 +0x329
panic({0x7ff717015a30?, 0x7ff71704e4e0?})
        C:/Users/Ada Lovelace/Temp/go/src/runtime/panic.go:859 +0x125
example.com/sample.TestPanics(0xec2ebd1c000?)
        C:/Users/Ada Lovelace/Temp/my project/math_test.go:49 +0x28
testing.tRunner(0xec2ebd1c000, 0x7ff717033848)
        C:/Users/Ada Lovelace/Temp/go/src/testing/testing.go:2195 +0xc3
created by testing.(*T).Run in goroutine 1
        C:/Users/Ada Lovelace/Temp/go/src/testing/testing.go:2260 +0x4b4
FAIL	example.com/sample	1.068s
";

    #[test]
    fn a_panic_is_its_message_and_the_first_frame_of_the_code_under_test() {
        let events = read(PANIC);

        let failure = events
            .iter()
            .find_map(|event| match &event.what {
                What::Failure(failure) => Some(failure),
                _ => None,
            })
            .expect("a failure");
        assert_eq!(
            failure.message,
            "panic: assignment to entry in nil map [recovered, repanicked]"
        );
        let place = failure.place.as_ref().expect("a place");
        assert_eq!(
            place.path,
            "C:/Users/Ada Lovelace/Temp/my project/math_test.go"
        );
        assert_eq!(place.line, 49);
    }

    #[test]
    fn a_package_that_did_not_build_or_was_cut_short_tells_nothing() {
        assert_eq!(
            read("# example.com/demo\nFAIL\texample.com/demo [build failed]\n"),
            []
        );
        assert_eq!(read("=== RUN   TestAdd\n--- PASS: TestAdd (0.00s)\n"), []);
    }

    #[test]
    fn a_cached_result_is_a_result() {
        let output = "=== RUN   TestAdd\n--- PASS: TestAdd (0.00s)\nPASS\nok  \texample.com/demo\t(cached)\n";

        assert_eq!(
            finished(&read(output)),
            [("example.com/demo::TestAdd", Status::Passed)]
        );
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
            ["test", "-v", "-run", "^(?:TestAdd)$", "example.com/demo"]
        );
        assert_eq!(all.args, ["test", "-v", "./..."]);
    }
}
