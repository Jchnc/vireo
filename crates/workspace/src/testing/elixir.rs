//! `mix test`: the tests of an Elixir project, written with `ExUnit`.
//!
//! The tests are read from the `_test.exs` files, since `mix` cannot list
//! them. A test is named by its file and line, which is also how `mix test`
//! selects it, and a trace run (`--trace`) prints a line as each ends.

use std::path::Path;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use regex::Regex;

use super::js::folder_name;
use super::locate::Finder;
use super::model::{Event, Failure, Group, GroupKind, Place, Status, TestCase, What};
use super::runner::{self, Error, OutputParser, Selection, TestRunner};
use super::{place, walk};
use crate::tasks::Task;
use crate::tasks::ansi;

const ID: &str = "mix";

/// The tests of a project that uses `mix test`.
pub(crate) struct Mix;

impl TestRunner for Mix {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "mix test"
    }

    fn icon(&self) -> &'static str {
        "mix.exs"
    }

    fn detects(&self, dir: &Path) -> bool {
        dir.join("mix.exs").is_file() && dir.join("test").is_dir()
    }

    fn discover(&self, dir: &Path, _: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let label = folder_name(dir);
        let mut finder = Finder::new();
        let mut cases = Vec::new();
        for file in walk::files(&dir.join("test"), |path| {
            path.to_string_lossy().ends_with("_test.exs")
        }) {
            let relative = walk::relative(dir, &file);
            for (path, place) in finder.declared("Elixir", &file) {
                let Some((name, blocks)) = path.split_last() else {
                    continue;
                };
                let mut groups = vec![
                    Group::new(GroupKind::Package, &label),
                    Group::new(GroupKind::File, &relative),
                ];
                groups.extend(
                    blocks
                        .iter()
                        .map(|block| Group::new(GroupKind::Module, block)),
                );
                cases.push(TestCase {
                    runner: ID,
                    groups,
                    name: name.clone(),
                    project: String::new(),
                    unit: relative.clone(),
                    scope: None,
                    filter: format!("{relative}:{}", place.line + 1),
                    location: Some(place),
                });
            }
        }
        Ok(cases)
    }

    fn command(&self, _: &Path, selection: &Selection<'_>) -> Task {
        let mut args = vec!["test".to_owned(), "--trace".to_owned()];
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
            args.extend(picked);
        }
        runner::task(self.label(), program(), args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        Box::new(Trace {
            dir: dir.to_path_buf(),
            ..Trace::default()
        })
    }
}

/// The program that runs `mix`. Elixir's installation has a PowerShell
/// script of that name beside its batch file, which a PowerShell terminal
/// runs instead and which does not pass the exit code of the tests on, so
/// that a run that failed would end as one that succeeded.
fn program() -> &'static str {
    if cfg!(windows) && which::which("mix.bat").is_ok() {
        "mix.bat"
    } else {
        "mix"
    }
}

static MODULE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<module>[\w.]+) \[(?P<file>[^\]]+)\]$").expect("a valid pattern")
});
static RESULT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*\* (?:test|doctest) .+? \((?:(?P<took>[\d.]+)(?P<unit>ms|s)|(?P<skipped>skipped|excluded)[^)]*)\)(?: \[L#(?P<line>\d+)\])?\s*$")
        .expect("a valid pattern")
});
static FAILED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s+\d+\) (?:test|doctest) .+ \([\w.]+\)$").expect("a valid pattern")
});
/// `test/math_test.exs:9: (test)`: the frame of the test's own code in the
/// stacktrace of a failure, which is where the assertion stood.
static TEST_FRAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<file>[\w./\\-]+\.exs?):(?P<line>\d+): \(test\)$").expect("a valid pattern")
});
static LOCATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s+(?P<file>[\w./\\-]+\.exs?):(?P<line>\d+)$").expect("a valid pattern")
});

/// Reads the output of `mix test --trace`: a line for each test as it
/// ends, then a section for each failure.
#[derive(Default)]
struct Trace {
    dir: std::path::PathBuf,
    /// The test file the tests being printed are in.
    file: Option<String>,
    /// A failure section's heading was read: the next line says where the
    /// test stood.
    heading: bool,
    /// The failure being read: the test's name, then what it says.
    failure: Option<(String, Vec<String>)>,
}

impl OutputParser for Trace {
    fn feed(&mut self, raw: &str) -> Vec<Event> {
        let line = ansi::strip(raw);
        let line = line.trim_end();
        let mut events = Vec::new();
        if let Some(found) = MODULE.captures(line) {
            self.file = Some(found["file"].replace('\\', "/"));
        } else if FAILED.is_match(line) {
            self.close(&mut events);
            self.heading = true;
        } else if let Some(found) = LOCATION.captures(line).filter(|_| self.heading) {
            let name = format!("{}:{}", found["file"].replace('\\', "/"), &found["line"]);
            self.heading = false;
            self.failure = Some((name, Vec::new()));
        } else if let Some((_, lines)) = &mut self.failure {
            if line.trim().is_empty() && !lines.is_empty() {
                self.close(&mut events);
            } else if !line.trim().is_empty() {
                lines.push(line.trim().to_owned());
            }
        } else if let (Some(found), Some(file)) = (RESULT.captures(line), &self.file)
            && let Some(at) = found.name("line")
        {
            let name = format!("{file}:{}", at.as_str());
            let (status, took) = if found.name("skipped").is_some() {
                (Status::Skipped, None)
            } else {
                // A failure is told by its own section, later.
                (Status::Passed, duration(&found))
            };
            events.extend(Event::ended(name, status, took, None));
        }
        events
    }

    fn finish(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        self.close(&mut events);
        events
    }
}

impl Trace {
    fn close(&mut self, events: &mut Vec<Event>) {
        if let Some((name, mut lines)) = self.failure.take() {
            // The stacktrace is below the message, and the test's own frame in
            // it is where the failure stood, better than where the test starts.
            let frame = lines.iter().find_map(|line| {
                let found = TEST_FRAME.captures(line)?;
                Some((found["file"].to_owned(), found["line"].to_owned()))
            });
            if let Some(at) = lines.iter().position(|line| line == "stacktrace:") {
                lines.truncate(at);
            }
            let (file, line) = frame.unwrap_or_else(|| {
                let (file, line) = name.rsplit_once(':').unwrap_or((&name, "1"));
                (file.to_owned(), line.to_owned())
            });
            let at = line.parse().ok().map(|line| {
                place::within(
                    Place {
                        path: file.replace('\\', "/"),
                        line,
                        column: 1,
                    },
                    &self.dir,
                )
            });
            events.push(Event {
                scope: None,
                name,
                what: What::Failure(Failure {
                    message: if lines.is_empty() {
                        "The test failed.".to_owned()
                    } else {
                        lines.join("\n")
                    },
                    place: at,
                }),
            });
        }
    }
}

/// The time of a test line, in the unit it was printed in.
fn duration(found: &regex::Captures<'_>) -> Option<Duration> {
    let value: f64 = found.name("took")?.as_str().parse().ok()?;
    let seconds = if found.name("unit")?.as_str() == "s" {
        value
    } else {
        value / 1000.0
    };
    Some(Duration::from_secs_f64(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `mix test --trace` prints, after `ExUnit`'s documentation.
    const RUN: &str = "\nMathTest [test/math_test.exs]\n  * test adds (0.1ms) [L#4]\n  * test fails (1.2ms) [L#8]\n  * test adding adds two (0.05ms) [L#13]\n  * test skipped (skipped) [L#17]\n\n\n  1) test fails (MathTest)\n     test/math_test.exs:8\n     Assertion with == failed\n     code:  assert 1 + 1 == 3\n     left:  2\n     right: 3\n     stacktrace:\n       test/math_test.exs:9: (test)\n\n\nFinished in 0.03 seconds (0.00s async, 0.03s sync)\n4 tests, 1 failure, 1 skipped\n";

    #[test]
    fn a_trace_tells_each_test_and_each_failure() {
        let mut trace = Trace {
            dir: "/p".into(),
            ..Trace::default()
        };

        let mut events: Vec<Event> = RUN.lines().flat_map(|line| trace.feed(line)).collect();
        events.extend(trace.finish());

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
                ("test/math_test.exs:4", Status::Passed),
                ("test/math_test.exs:8", Status::Passed),
                ("test/math_test.exs:13", Status::Passed),
                ("test/math_test.exs:17", Status::Skipped),
            ]
        );
        let failure = events.iter().find_map(|event| match &event.what {
            What::Failure(failure) => Some((event.name.as_str(), failure)),
            _ => None,
        });
        let (name, failure) = failure.expect("a failure");
        assert_eq!(name, "test/math_test.exs:8");
        assert!(failure.message.starts_with("Assertion with == failed"));
        // The message stops where the stacktrace starts, and the place is the
        // test's own frame in it, not the line the test starts on.
        assert!(!failure.message.contains("stacktrace"), "{failure:?}");
        assert_eq!(failure.place.as_ref().map(|place| place.line), Some(9));
        assert!(
            events
                .iter()
                .any(|e| e.what == What::Took(Duration::from_micros(1200)))
        );
    }

    #[test]
    fn the_sources_give_each_test_its_file_and_line() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::create_dir(dir.path().join("test")).expect("a folder");
        std::fs::write(dir.path().join("mix.exs"), "").expect("written");
        std::fs::write(
            dir.path().join("test").join("math_test.exs"),
            "defmodule MathTest do\n  use ExUnit.Case\n\n  test \"adds\" do\n  end\n\n  describe \"adding\" do\n    test \"two\" do\n    end\n  end\nend\n",
        )
        .expect("written");

        assert!(Mix.detects(dir.path()));
        let cases = Mix
            .discover(dir.path(), &AtomicBool::new(false))
            .expect("listed");

        let found: Vec<(&str, &str)> = cases
            .iter()
            .map(|case| (case.filter.as_str(), case.name.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("test/math_test.exs:4", "adds"),
                ("test/math_test.exs:8", "two")
            ]
        );
        assert_eq!(
            cases[1].groups.last().map(|g| g.label.as_str()),
            Some("adding")
        );
    }

    #[test]
    fn a_run_names_files_and_lines() {
        let case = TestCase {
            runner: ID,
            groups: Vec::new(),
            name: "adds".to_owned(),
            project: String::new(),
            unit: "test/math_test.exs".to_owned(),
            scope: None,
            filter: "test/math_test.exs:4".to_owned(),
            location: None,
        };
        let selection = |whole| Selection {
            cases: vec![&case],
            whole,
            everything: false,
        };

        assert_eq!(
            Mix.command(Path::new("/p"), &selection(false)).args,
            ["test", "--trace", "test/math_test.exs:4"]
        );
        assert_eq!(
            Mix.command(Path::new("/p"), &selection(true)).args,
            ["test", "--trace", "test/math_test.exs"]
        );
    }
}
