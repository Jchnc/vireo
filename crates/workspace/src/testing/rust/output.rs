//! Reading libtest's human output: `test name ... ok` lines, and the
//! `---- name stdout ----` sections after them that say why tests failed.
//!
//! A test's own time is not read: libtest prints it only with `--report-time`, which
//! needs a nightly toolchain, and the lines of tests that run side by side say nothing of how
//! long each took. A Rust test therefore has no time, which the tree leaves out of its row.

use super::super::model::{Event, Failure, Place, Status, What};
use super::super::runner::OutputParser;
use crate::tasks::ansi;

/// A failure section being read.
struct Section {
    name: String,
    lines: Vec<String>,
}

/// Reads the output of `cargo test`.
#[derive(Default)]
pub(crate) struct Libtest {
    /// The test binary that is running, as `Running` names it.
    scope: Option<String>,
    section: Option<Section>,
}

impl OutputParser for Libtest {
    fn feed(&mut self, raw: &str) -> Vec<Event> {
        let line = ansi::strip(raw);
        let line = line.trim_end_matches(['\r', '\n']);
        let text = line.trim();
        let mut events = Vec::new();
        if let Some(binary) = running(text) {
            self.close(&mut events);
            self.scope = Some(binary);
        } else if text.starts_with("Doc-tests ") {
            self.close(&mut events);
            self.scope = None;
        } else if let Some(name) = section_name(text) {
            self.close(&mut events);
            self.section = Some(Section {
                name,
                lines: Vec::new(),
            });
        } else if text == "failures:" || text.starts_with("test result:") {
            self.close(&mut events);
        } else if let Some(section) = &mut self.section {
            section.lines.push(line.to_owned());
        } else if let Some((name, status)) = result(text) {
            events.push(Event {
                scope: self.scope.clone(),
                name,
                what: What::Finished(status),
            });
        }
        events
    }

    fn finish(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        self.close(&mut events);
        events
    }
}

impl Libtest {
    /// Ends the failure section being read, if any.
    fn close(&mut self, events: &mut Vec<Event>) {
        if let Some(section) = self.section.take() {
            events.push(Event {
                scope: self.scope.clone(),
                name: section.name,
                what: What::Failure(failure(&section.lines)),
            });
        }
    }
}

/// The binary a `Running unittests src\lib.rs (target\debug\deps\x-1a2b.exe)`
/// line names: its file name without the extension. A line that is not one
/// gives `None`.
fn running(text: &str) -> Option<String> {
    let rest = text.strip_prefix("Running ")?;
    let path = rest.strip_suffix(')')?.rsplit_once('(')?.1;
    let name = path.rsplit(['/', '\\']).next()?;
    let stem = name.strip_suffix(".exe").unwrap_or(name);
    Some(stem.to_owned())
}

/// The test a `---- name stdout ----` line starts the section of.
fn section_name(text: &str) -> Option<String> {
    let name = text.strip_prefix("---- ")?.strip_suffix(" stdout ----")?;
    Some(name.to_owned())
}

/// The test and outcome of a `test name ... ok` line. Ignored tests count,
/// benchmarks and other lines do not.
fn result(text: &str) -> Option<(String, Status)> {
    let report = text.strip_prefix("test ")?;
    let (name, outcome) = report.rsplit_once(" ... ")?;
    let status = match outcome.trim() {
        "ok" => Status::Passed,
        "FAILED" => Status::Failed,
        outcome if outcome.starts_with("ignored") => Status::Skipped,
        _ => return None,
    };
    let name = name.strip_suffix(" - should panic").unwrap_or(name);
    Some((name.to_owned(), status))
}

/// What a failure section says: the panic's message and where it stood.
fn failure(lines: &[String]) -> Failure {
    let panic = lines
        .iter()
        .position(|line| line.starts_with("thread '") && line.contains(" panicked at "));
    let Some(at) = panic else {
        return Failure {
            message: lines.join("\n").trim().to_owned(),
            place: None,
        };
    };
    let rest = lines[at]
        .split_once(" panicked at ")
        .map_or("", |(_, rest)| rest)
        .trim();
    let message_lines = lines[at + 1..]
        .iter()
        .take_while(|line| {
            !line.starts_with("note: run with `RUST_BACKTRACE")
                && !line.starts_with("stack backtrace:")
        })
        .map(String::as_str);
    if let Some(place) = rest.strip_suffix(':') {
        // `path:line:column:` and the message on the lines below.
        return Failure {
            message: message_lines
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_owned(),
            place: place_of(place),
        };
    }
    // Older toolchains: `'message', path:line:column`.
    match rest
        .strip_prefix('\'')
        .and_then(|rest| rest.rsplit_once("', "))
    {
        Some((message, place)) => Failure {
            message: message.to_owned(),
            place: place_of(place),
        },
        None => Failure {
            message: message_lines
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_owned(),
            place: place_of(rest),
        },
    }
}

/// The place `path:line:column` names.
fn place_of(text: &str) -> Option<Place> {
    let mut parts = text.rsplitn(3, ':');
    let column = parts.next()?.trim().parse().ok()?;
    let line = parts.next()?.trim().parse().ok()?;
    let path = parts.next()?.trim();
    (!path.is_empty()).then(|| Place {
        path: path.to_owned(),
        line,
        column,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::Event;

    fn run(output: &str) -> Vec<Event> {
        let mut parser = Libtest::default();
        let mut events: Vec<Event> = output.lines().flat_map(|line| parser.feed(line)).collect();
        events.extend(parser.finish());
        events
    }

    fn finished(scope: &str, name: &str, status: Status) -> Event {
        Event {
            scope: Some(scope.to_owned()),
            name: name.to_owned(),
            what: What::Finished(status),
        }
    }

    const FAILING: &str = "   Compiling fx v0.1.0 (C:\\proj\\fx)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.38s
     Running unittests src\\main.rs (target\\debug\\deps\\fx-10f22b0abe99c04f.exe)

running 3 tests
test tests::describes ... ok
test tests::doubles ... FAILED
test tests::slow ... ignored, takes long

failures:

---- tests::doubles stdout ----
about to compare

thread 'tests::doubles' (33008) panicked at src\\main.rs:23:9:
assertion `left == right` failed
  left: 4
 right: 5
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    tests::doubles

test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s

error: test failed, to rerun pass `--bin fx`
";

    #[test]
    fn results_and_failures_are_read_in_the_order_they_are_printed() {
        let scope = "fx-10f22b0abe99c04f";

        let events = run(FAILING);

        assert_eq!(
            events,
            [
                finished(scope, "tests::describes", Status::Passed),
                finished(scope, "tests::doubles", Status::Failed),
                finished(scope, "tests::slow", Status::Skipped),
                Event {
                    scope: Some(scope.to_owned()),
                    name: "tests::doubles".to_owned(),
                    what: What::Failure(Failure {
                        message: "assertion `left == right` failed\n  left: 4\n right: 5"
                            .to_owned(),
                        place: Some(Place {
                            path: "src\\main.rs".to_owned(),
                            line: 23,
                            column: 9,
                        }),
                    }),
                },
            ]
        );
    }

    #[test]
    fn colors_and_line_endings_do_not_matter() {
        let output = "\u{1b}[1m\u{1b}[92m     Running\u{1b}[0m unittests src/lib.rs (target/debug/deps/a-1.exe)\r\n\u{1b}[32mtest t::x ... ok\u{1b}[0m\r\n";

        assert_eq!(run(output), [finished("a-1", "t::x", Status::Passed)]);
    }

    #[test]
    fn each_binary_has_its_own_scope_and_doc_tests_have_none() {
        let output = "Running unittests src/lib.rs (target/debug/deps/a-1)
test t::x ... ok
Running tests/api.rs (target/debug/deps/api-2)
test t::x ... FAILED
   Doc-tests a
test src/lib.rs - f (line 3) ... ok
";

        let events = run(output);

        assert_eq!(events[0], finished("a-1", "t::x", Status::Passed));
        assert_eq!(events[1], finished("api-2", "t::x", Status::Failed));
        assert_eq!(events[2].scope, None);
    }

    #[test]
    fn a_test_that_should_panic_is_named_without_the_note() {
        let events = run("test t::boom - should panic ... ok\n");

        assert_eq!(events[0].name, "t::boom");
    }

    #[test]
    fn a_failure_in_the_old_format_has_its_message_in_quotes() {
        let lines = [
            "thread 'tests::index' panicked at 'index out of bounds: the len is 3', src/lib.rs:7:13",
            "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace",
        ]
        .map(str::to_owned);

        let failure = failure(&lines);

        assert_eq!(failure.message, "index out of bounds: the len is 3");
        assert_eq!(
            failure.place,
            Some(Place {
                path: "src/lib.rs".to_owned(),
                line: 7,
                column: 13
            })
        );
    }

    #[test]
    fn a_failure_without_a_panic_keeps_what_the_test_printed() {
        let lines = ["Error: \"disk full\"".to_owned()];

        let failure = failure(&lines);

        assert_eq!(failure.message, "Error: \"disk full\"");
        assert_eq!(failure.place, None);
    }

    #[test]
    fn a_section_cut_short_is_still_reported() {
        let output = "---- t::x stdout ----\nthread 't::x' panicked at src/lib.rs:1:1:\nboom\n";

        let events = run(output);

        let What::Failure(failure) = &events[0].what else {
            panic!("a failure");
        };
        assert_eq!(failure.message, "boom");
    }

    #[test]
    fn places_are_read_from_the_right() {
        assert_eq!(
            place_of(r"C:\proj\src\main.rs:23:9"),
            Some(Place {
                path: r"C:\proj\src\main.rs".to_owned(),
                line: 23,
                column: 9
            })
        );
        assert_eq!(place_of("main.rs:x:9"), None);
        assert_eq!(place_of("9:9"), None);
    }
}
