//! Ruby: RSpec and Minitest.
//!
//! RSpec lists its examples without running them (`--dry-run --format
//! json`), each with its file and line, and writes the same report for a
//! run. Minitest cannot list tests, so they are read from the sources; a
//! verbose run prints a line as each test ends.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use regex::Regex;
use serde::Deserialize;

use super::exec::{Options, capture_with};
use super::js::folder_name;
use super::locate::Finder;
use super::model::{Event, Failure, Group, GroupKind, Location, Place, Status, TestCase, What};
use super::report::{self, FileReport};
use super::runner::{self, Error, OutputParser, Selection, TestRunner};
use super::{place, walk};
use crate::tasks::{Task, ansi};

const RSPEC: &str = "rspec";
const MINITEST: &str = "minitest";

/// The most characters of the names of a command.
const NAMES_BUDGET: usize = 16_000;

/// The program that runs `tool`: through Bundler when the project has a
/// Gemfile that names it.
fn program(dir: &Path, tool: &str) -> (String, Vec<String>) {
    let bundled =
        std::fs::read_to_string(dir.join("Gemfile")).is_ok_and(|text| text.contains(tool));
    if bundled && which::which("bundle").is_ok() {
        (
            "bundle".to_owned(),
            vec!["exec".to_owned(), tool.to_owned()],
        )
    } else {
        (tool.to_owned(), Vec::new())
    }
}

/// The examples of a project that uses RSpec.
pub(crate) struct Rspec;

impl TestRunner for Rspec {
    fn id(&self) -> &'static str {
        RSPEC
    }

    fn label(&self) -> &'static str {
        "RSpec"
    }

    fn icon(&self) -> &'static str {
        "Gemfile"
    }

    fn detects(&self, dir: &Path) -> bool {
        dir.join(".rspec").is_file()
            || (dir.join("spec").is_dir()
                && std::fs::read_to_string(dir.join("Gemfile"))
                    .is_ok_and(|text| text.contains("rspec")))
    }

    fn discover(&self, dir: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let (program, mut args) = program(dir, "rspec");
        args.extend(["--dry-run", "--format", "json"].map(str::to_owned));
        let listed = capture_with(&program, &args, dir, &Options::listing(), stop).map_err(
            |error| error.hinting("RSpec was not found.\nInstall it with `gem install rspec`, or add it to the Gemfile."),
        )?;
        let Some(report) = parse(&listed.stdout) else {
            return if listed.success {
                Ok(Vec::new())
            } else {
                Err(Error::Failed(format!(
                    "RSpec could not list the examples.\n{}",
                    listed.said()
                )))
            };
        };
        Ok(cases(&report, dir))
    }

    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task {
        let (program, mut args) = program(dir, "rspec");
        let report = report::fresh(dir, RSPEC, "report.json");
        args.extend([
            "--format".to_owned(),
            "progress".to_owned(),
            "--format".to_owned(),
            "json".to_owned(),
        ]);
        args.extend(["--out".to_owned(), report.to_string_lossy().into_owned()]);
        if !selection.everything {
            let mut picked: Vec<String> = if selection.whole {
                selection
                    .cases
                    .iter()
                    .map(|case| case.unit.clone())
                    .collect()
            } else {
                selection
                    .cases
                    .iter()
                    .map(|case| case.filter.clone())
                    .collect()
            };
            picked.sort_unstable();
            picked.dedup();
            if picked.iter().map(|name| name.len() + 1).sum::<usize>() <= NAMES_BUDGET {
                args.extend(picked);
            }
        }
        runner::task(self.label(), program, args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        FileReport::at_the_end(dir, report::path(dir, RSPEC, "report.json"), events)
    }
}

/// What RSpec's JSON formatter writes.
#[derive(Deserialize)]
struct Report {
    #[serde(default)]
    examples: Vec<Example>,
}

#[derive(Deserialize)]
struct Example {
    id: String,
    description: String,
    full_description: String,
    #[serde(default)]
    status: String,
    file_path: String,
    line_number: usize,
    #[serde(default)]
    run_time: Option<f64>,
    #[serde(default)]
    exception: Option<Exception>,
}

#[derive(Deserialize)]
struct Exception {
    #[serde(default)]
    message: String,
    #[serde(default)]
    backtrace: Vec<String>,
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

/// The cases of a dry run: the groups around an example are what its full
/// description says before its own.
fn cases(report: &Report, dir: &Path) -> Vec<TestCase> {
    let label = folder_name(dir);
    report
        .examples
        .iter()
        .map(|example| {
            let file = example
                .file_path
                .trim_start_matches("./")
                .replace('\\', "/");
            let before = example
                .full_description
                .strip_suffix(example.description.as_str())
                .unwrap_or_default()
                .trim();
            let mut groups = vec![
                Group::new(GroupKind::Package, &label),
                Group::new(GroupKind::File, &file),
            ];
            if !before.is_empty() {
                groups.push(Group::new(GroupKind::Module, before));
            }
            TestCase {
                runner: RSPEC,
                groups,
                name: example.description.clone(),
                project: String::new(),
                unit: file.clone(),
                scope: None,
                filter: example.id.clone(),
                location: Some(Location {
                    file: dir.join(&file),
                    line: example.line_number.saturating_sub(1),
                    key: None,
                }),
            }
        })
        .collect()
}

/// What the report of a run says about each example.
fn events(json: &str, dir: &Path) -> Vec<Event> {
    let Some(report) = parse(json) else {
        return Vec::new();
    };
    report
        .examples
        .into_iter()
        .flat_map(|example| {
            let status = match example.status.as_str() {
                "passed" => Status::Passed,
                "failed" => Status::Failed,
                _ => Status::Skipped,
            };
            let took = example
                .run_time
                .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
                .map(Duration::from_secs_f64);
            let failure = (status == Status::Failed).then(|| {
                let error = example.exception.unwrap_or(Exception {
                    message: String::new(),
                    backtrace: Vec::new(),
                });
                let message = place::summary(&error.message);
                Failure {
                    message: if message.is_empty() {
                        "The example failed.".to_owned()
                    } else {
                        message
                    },
                    place: error
                        .backtrace
                        .iter()
                        .find_map(|line| ruby_frame(line))
                        .map(|found| place::within(found, dir)),
                }
            });
            Event::ended(example.id, status, took, failure)
        })
        .collect()
}

static FRAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?P<path>[^:]+\.rb):(?P<line>\d+)").expect("a valid pattern"));

/// The place of a backtrace line such as `./spec/a_spec.rb:5:in 'block'`,
/// when it is the project's own code and not a gem's.
fn ruby_frame(line: &str) -> Option<Place> {
    if line.contains("/gems/") || line.contains("/lib/ruby/") {
        return None;
    }
    let found = FRAME.captures(line)?;
    Some(Place {
        path: found["path"].to_owned(),
        line: found["line"].parse().ok()?,
        column: 1,
    })
}

/// The tests of a project that uses Minitest.
pub(crate) struct Minitest;

impl TestRunner for Minitest {
    fn id(&self) -> &'static str {
        MINITEST
    }

    fn label(&self) -> &'static str {
        "Minitest"
    }

    fn icon(&self) -> &'static str {
        "Rakefile"
    }

    fn detects(&self, dir: &Path) -> bool {
        // RSpec projects have no Minitest tests.
        !Rspec.detects(dir)
            && dir.join("test").is_dir()
            && (dir.join("Gemfile").is_file() || dir.join("Rakefile").is_file())
            && !walk::files(&dir.join("test"), is_test_file).is_empty()
    }

    fn discover(&self, dir: &Path, _: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let label = folder_name(dir);
        let mut finder = Finder::new();
        let mut cases = Vec::new();
        for file in walk::files(&dir.join("test"), is_test_file) {
            let relative = walk::relative(dir, &file);
            for (path, place) in finder.declared("Ruby", &file) {
                let [class, method] = path.as_slice() else {
                    continue;
                };
                cases.push(TestCase {
                    runner: MINITEST,
                    groups: vec![
                        Group::new(GroupKind::Package, &label),
                        Group::new(GroupKind::File, &relative),
                        Group::new(GroupKind::Module, class),
                    ],
                    name: method.clone(),
                    project: String::new(),
                    unit: relative.clone(),
                    scope: None,
                    filter: format!("{class}#{method}"),
                    location: Some(place),
                });
            }
        }
        Ok(cases)
    }

    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task {
        let files: Vec<String> = if selection.everything {
            walk::files(&dir.join("test"), is_test_file)
                .iter()
                .map(|file| walk::relative(dir, file))
                .collect()
        } else {
            let mut files: Vec<String> = selection
                .cases
                .iter()
                .map(|case| case.unit.clone())
                .collect();
            files.sort_unstable();
            files.dedup();
            files
        };
        let mut args: Vec<String> = [
            "-Itest",
            "-Ilib",
            "-e",
            "ARGV.shift.split(',').each { |f| require File.expand_path(f) }",
        ]
        .map(str::to_owned)
        .to_vec();
        args.push(files.join(","));
        args.push("--verbose".to_owned());
        if !selection.whole {
            let names: Vec<String> = selection
                .cases
                .iter()
                .map(|case| place::escape_js(&case.filter).replace("\\/", "/"))
                .collect();
            args.extend(["--name".to_owned(), format!("/^(?:{})$/", names.join("|"))]);
        }
        let bundled = dir.join("Gemfile").is_file() && which::which("bundle").is_ok();
        let (command, mut all) = if bundled {
            ("bundle", vec!["exec".to_owned(), "ruby".to_owned()])
        } else {
            ("ruby", Vec::new())
        };
        all.extend(args);
        runner::task(self.label(), command, all)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        Box::new(MinitestReport {
            dir: dir.to_path_buf(),
            ..MinitestReport::default()
        })
    }
}

/// Whether `path` is a Minitest file: `test_*.rb` and `*_test.rb`.
fn is_test_file(path: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        let name = name.to_string_lossy();
        name.ends_with(".rb") && (name.starts_with("test_") || name.ends_with("_test.rb"))
    })
}

/// `MathTest#test_adds = 0.00 s = .`: a test's name, and after the `=` what
/// it printed, if anything, before its time and verdict.
static VERBOSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<name>[\w:]+#\S+) = (?P<rest>.*)$").expect("a valid pattern")
});
/// The time and the verdict, which follow what a test printed on the same
/// line or on a line of their own.
static VERDICT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?P<seconds>\d+\.\d+) s = (?P<mark>[.FES])$").expect("a valid pattern")
});
/// A frame of the backtrace of an error: `test/math_test.rb:26:in 'x'`.
static BACKTRACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?P<path>.+?\.rb):(?P<line>\d+):in ").expect("a valid pattern"));
static HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\d+\) (?:Failure|Error):$").expect("a valid pattern"));
static WHERE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<name>[\w:]+#\S+?)(?: \[(?P<path>.+?):(?P<line>\d+)\])?:$")
        .expect("a valid pattern")
});

/// A failure being read.
struct Section {
    name: String,
    place: Option<Place>,
    lines: Vec<String>,
}

/// Reads the output of a verbose Minitest run.
#[derive(Default)]
struct MinitestReport {
    dir: PathBuf,
    /// Set after a heading: the next line says where the failure was.
    heading: bool,
    section: Option<Section>,
    /// The test whose line printed something, so that its verdict is on a
    /// later line.
    printing: Option<String>,
}

impl OutputParser for MinitestReport {
    fn feed(&mut self, raw: &str) -> Vec<Event> {
        let line = ansi::strip(raw);
        let line = line.trim_end();
        let mut events = Vec::new();
        if HEADING.is_match(line) {
            self.close(&mut events);
            self.heading = true;
        } else if self.heading {
            self.heading = false;
            if let Some(found) = WHERE.captures(line) {
                self.section = Some(Section {
                    name: found["name"].to_owned(),
                    place: found.name("path").and_then(|path| {
                        Some(place::within(
                            Place {
                                path: path.as_str().to_owned(),
                                line: found["line"].parse().ok()?,
                                column: 1,
                            },
                            &self.dir,
                        ))
                    }),
                    lines: Vec::new(),
                });
            }
        } else if let Some(section) = &mut self.section {
            if line.trim().is_empty() || line.contains(" runs, ") {
                self.close(&mut events);
            } else {
                section.lines.push(line.trim().to_owned());
            }
        } else if let Some(found) = VERBOSE.captures(line) {
            match VERDICT.captures(&found["rest"]) {
                Some(verdict) => {
                    self.printing = None;
                    events.extend(ended(&found["name"], &verdict));
                }
                None => self.printing = Some(found["name"].to_owned()),
            }
        } else if let Some(verdict) = VERDICT.captures(line)
            && let Some(name) = self.printing.take()
        {
            events.extend(ended(&name, &verdict));
        }
        events
    }

    fn finish(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        self.close(&mut events);
        events
    }
}

/// The events of the test `name`, which ended as `verdict` says.
fn ended(name: &str, verdict: &regex::Captures<'_>) -> Vec<Event> {
    let status = match &verdict["mark"] {
        "." => Status::Passed,
        "S" => Status::Skipped,
        _ => Status::Failed,
    };
    let took = verdict["seconds"]
        .parse::<f64>()
        .ok()
        .map(Duration::from_secs_f64);
    Event::ended(name, status, took, None)
}

impl MinitestReport {
    /// Ends the failure being read. An error has no place in its heading but
    /// a backtrace below its message, whose first frame is where it was.
    fn close(&mut self, events: &mut Vec<Event>) {
        let Some(section) = self.section.take() else {
            return;
        };
        let frame = section
            .lines
            .iter()
            .position(|line| BACKTRACE.is_match(line));
        let (message, place) = match (section.place, frame) {
            (Some(place), _) => (&section.lines[..], Some(place)),
            (None, Some(at)) => {
                let found = BACKTRACE.captures(&section.lines[at]);
                let place = found.and_then(|found| {
                    Some(place::within(
                        Place {
                            path: found["path"].to_owned(),
                            line: found["line"].parse().ok()?,
                            column: 1,
                        },
                        &self.dir,
                    ))
                });
                (&section.lines[..at], place)
            }
            (None, None) => (&section.lines[..], None),
        };
        events.push(Event {
            scope: None,
            name: section.name,
            what: What::Failure(Failure {
                message: if message.is_empty() {
                    "The test failed.".to_owned()
                } else {
                    message.join("\n")
                },
                place,
            }),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `rspec --dry-run --format json` prints, after RSpec's
    /// documentation.
    const RSPEC_REPORT: &str = r#"{"version":"3.13.0","examples":[
{"id":"./spec/math_spec.rb[1:1]","description":"adds","full_description":"Calculator adds","status":"passed","file_path":"./spec/math_spec.rb","line_number":4,"run_time":0.0012},
{"id":"./spec/math_spec.rb[1:2:1]","description":"divides by zero","full_description":"Calculator division divides by zero","status":"failed","file_path":"./spec/math_spec.rb","line_number":9,"run_time":0.01,"exception":{"class":"RSpec::Expectations::ExpectationNotMetError","message":"expected: 3\n     got: 2","backtrace":["/usr/lib/ruby/gems/3.3.0/gems/rspec-support-3.13.0/lib/rspec/support.rb:10:in 'notify'","./spec/math_spec.rb:10:in 'block (3 levels) in <top (required)>'"]}},
{"id":"./spec/math_spec.rb[1:3]","description":"is pending","full_description":"Calculator is pending","status":"pending","file_path":"./spec/math_spec.rb","line_number":14}
],"summary":{"duration":0.02,"example_count":3,"failure_count":1,"pending_count":1}}
"#;

    /// What a verbose Minitest run prints, after Minitest's documentation.
    const MINITEST_RUN: &str = "Run options: --verbose --seed 1234\n\n# Running:\n\nMathTest#test_adds = 0.00 s = .\nMathTest#test_fails = 0.00 s = F\nMathTest#test_skipped = 0.00 s = S\n\nFinished in 0.001 seconds.\n\n  1) Failure:\nMathTest#test_fails [test/math_test.rb:8]:\nExpected: 3\n  Actual: 2\n\n3 runs, 2 assertions, 1 failures, 0 errors, 1 skips\n";

    /// What Minitest 6 printed for a test that prints, one that raises and
    /// one that is skipped.
    const MINITEST_PRINTS: &str = "MathTest#test_slow = 0.41 s = .
MathTest#test_raises = 0.00 s = E
MathTest#test_prints = hello from a passing test
0.00 s = .
MathTest#test_skipped = 0.00 s = S

  1) Error:
MathTest#test_raises:
ArgumentError: boom
    test/math_test.rb:26:in 'MathTest#test_raises'
    other.rb:3:in 'x'

  2) Skipped:
MathTest#test_skipped [test/math_test.rb:14]:
not on this machine

5 runs, 3 assertions, 0 failures, 1 errors, 1 skips
";

    #[test]
    fn a_test_that_prints_has_its_verdict_on_the_next_line_and_an_error_a_backtrace() {
        let mut report = MinitestReport {
            dir: "/p".into(),
            ..MinitestReport::default()
        };

        let mut events: Vec<Event> = MINITEST_PRINTS
            .lines()
            .flat_map(|line| report.feed(line))
            .collect();
        events.extend(report.finish());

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
                ("MathTest#test_slow", Status::Passed),
                ("MathTest#test_raises", Status::Failed),
                ("MathTest#test_prints", Status::Passed),
                ("MathTest#test_skipped", Status::Skipped),
            ]
        );
        let failure = events
            .iter()
            .find_map(|event| match &event.what {
                What::Failure(failure) => Some(failure),
                _ => None,
            })
            .expect("a failure");
        assert_eq!(failure.message, "ArgumentError: boom");
        let place = failure.place.as_ref().expect("a place");
        assert_eq!(place.line, 26);
        assert!(
            place
                .path
                .replace('\\', "/")
                .ends_with("p/test/math_test.rb")
        );
    }

    #[test]
    fn rspec_examples_are_listed_with_their_ids_and_places() {
        let report = parse(RSPEC_REPORT).expect("a report");

        let cases = cases(&report, Path::new("/p"));

        assert_eq!(cases.len(), 3);
        assert_eq!(cases[1].filter, "./spec/math_spec.rb[1:2:1]");
        assert_eq!(cases[1].name, "divides by zero");
        assert_eq!(cases[1].unit, "spec/math_spec.rb");
        let labels: Vec<&str> = cases[1].groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(labels, ["p", "spec/math_spec.rb", "Calculator division"]);
        assert_eq!(cases[1].location.as_ref().map(|place| place.line), Some(8));
    }

    #[test]
    fn the_rspec_report_tells_each_example_and_why_one_failed() {
        let events = events(RSPEC_REPORT, Path::new("/p"));

        let finished: Vec<Status> = events
            .iter()
            .filter_map(|event| match &event.what {
                What::Finished(status) => Some(*status),
                _ => None,
            })
            .collect();
        assert_eq!(finished, [Status::Passed, Status::Failed, Status::Skipped]);
        let failure = events.iter().find_map(|event| match &event.what {
            What::Failure(failure) => Some(failure),
            _ => None,
        });
        let failure = failure.expect("a failure");
        assert_eq!(failure.message, "expected: 3\n     got: 2");
        assert_eq!(failure.place.as_ref().map(|place| place.line), Some(10));
    }

    #[test]
    fn minitest_lines_tell_each_test_and_its_failure() {
        let mut report = MinitestReport {
            dir: "/p".into(),
            ..MinitestReport::default()
        };

        let mut events: Vec<Event> = MINITEST_RUN
            .lines()
            .flat_map(|line| report.feed(line))
            .collect();
        events.extend(report.finish());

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
                ("MathTest#test_adds", Status::Passed),
                ("MathTest#test_fails", Status::Failed),
                ("MathTest#test_skipped", Status::Skipped),
            ]
        );
        let failure = events.iter().find_map(|event| match &event.what {
            What::Failure(failure) => Some((event.name.as_str(), failure)),
            _ => None,
        });
        let (name, failure) = failure.expect("a failure");
        assert_eq!(name, "MathTest#test_fails");
        assert_eq!(failure.message, "Expected: 3\nActual: 2");
        assert_eq!(failure.place.as_ref().map(|place| place.line), Some(8));
    }

    #[test]
    fn minitest_sources_are_read_for_their_classes() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::create_dir(dir.path().join("test")).expect("a folder");
        std::fs::write(dir.path().join("Rakefile"), "").expect("written");
        std::fs::write(
            dir.path().join("test").join("math_test.rb"),
            "class MathTest < Minitest::Test\n  def test_adds\n  end\nend\n",
        )
        .expect("written");

        assert!(Minitest.detects(dir.path()));
        let cases = Minitest
            .discover(dir.path(), &AtomicBool::new(false))
            .expect("listed");

        assert_eq!(cases[0].filter, "MathTest#test_adds");
        assert_eq!(cases[0].unit, "test/math_test.rb");
        assert_eq!(cases[0].location.as_ref().map(|place| place.line), Some(1));
    }
}
