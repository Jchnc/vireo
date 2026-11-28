//! `dart test` and `flutter test`: the tests of a Dart or Flutter package.
//!
//! The tests are read from the `_test.dart` files, since the tools cannot
//! list them. A run prints one JSON event a line (`--reporter json`) as the
//! tests start and end.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::Deserialize;

use super::js::folder_name;
use super::locate::Finder;
use super::model::{Event, Failure, Group, GroupKind, Location, Place, Status, TestCase};
use super::runner::{self, Error, OutputParser, Selection, TestRunner};
use super::{place, walk};
use crate::tasks::Task;

const ID: &str = "dart";

/// The most characters of the `--name` pattern of a command.
const NAMES_BUDGET: usize = 16_000;

/// The tests of a Dart or Flutter package.
pub(crate) struct Dart;

impl TestRunner for Dart {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "Dart"
    }

    fn icon(&self) -> &'static str {
        "pubspec.yaml"
    }

    fn detects(&self, dir: &Path) -> bool {
        std::fs::read_to_string(dir.join("pubspec.yaml"))
            .is_ok_and(|text| text.contains("test:") || text.contains("flutter_test:"))
    }

    fn discover(&self, dir: &Path, _: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let label = folder_name(dir);
        let mut finder = Finder::new();
        let mut cases = Vec::new();
        for file in walk::files(&dir.join("test"), |path| {
            path.to_string_lossy().ends_with("_test.dart")
        }) {
            let relative = walk::relative(dir, &file);
            for (path, place) in finder.declared("Dart", &file) {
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
                    // The same name may be in several files.
                    scope: Some(relative.clone()),
                    filter: path.join(" "),
                    location: Some(place),
                });
            }
        }
        Ok(cases)
    }

    fn command(&self, dir: &Path, selection: &Selection<'_>) -> Task {
        let flutter = std::fs::read_to_string(dir.join("pubspec.yaml"))
            .is_ok_and(|text| text.contains("flutter_test:"));
        let mut args = vec![
            "test".to_owned(),
            "--reporter".to_owned(),
            "json".to_owned(),
        ];
        if !selection.everything {
            let mut files: Vec<&str> = selection
                .cases
                .iter()
                .map(|case| case.unit.as_str())
                .collect();
            files.sort_unstable();
            files.dedup();
            args.extend(files.into_iter().map(str::to_owned));
            if !selection.whole {
                let names: Vec<String> = selection
                    .cases
                    .iter()
                    .map(|case| place::escape_js(&case.filter))
                    .collect();
                let pattern = format!("^(?:{})$", names.join("|"));
                if pattern.len() <= NAMES_BUDGET {
                    args.extend(["--name".to_owned(), pattern]);
                }
            }
        }
        runner::task(self.label(), if flutter { "flutter" } else { "dart" }, args)
    }

    fn parser(&self, dir: &Path) -> Box<dyn OutputParser> {
        Box::new(Json {
            dir: dir.to_path_buf(),
            ..Json::default()
        })
    }
}

/// An event of the JSON reporter.
#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    test: Option<Started>,
    #[serde(rename = "testID", default)]
    test_id: Option<u64>,
    #[serde(default)]
    result: Option<String>,
    #[serde(default)]
    skipped: bool,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    time: Option<u64>,
    #[serde(default)]
    error: Option<String>,
    #[serde(rename = "stackTrace", default)]
    stack: Option<String>,
    #[serde(default)]
    group: Option<Described>,
}

/// A group of a file, named in full: `math division`.
#[derive(Deserialize)]
struct Described {
    id: u64,
    name: String,
}

#[derive(Deserialize)]
struct Started {
    id: u64,
    name: String,
    #[serde(rename = "groupIDs", default)]
    groups: Vec<u64>,
    #[serde(default)]
    line: Option<usize>,
    #[serde(default)]
    url: Option<String>,
}

/// A test that started.
struct Running {
    name: String,
    file: Option<String>,
    started: Option<u64>,
    /// The groups it is in, outermost first, each with its full name.
    groups: Vec<String>,
    /// Where it is declared, counted from 0.
    line: usize,
}

/// Reads the output of `dart test --reporter json`. Lines that the
/// terminal broke in two are put together again.
#[derive(Default)]
struct Json {
    dir: PathBuf,
    partial: String,
    running: HashMap<u64, Running>,
    /// The first error of each test, to say why it failed, and the stack it
    /// printed.
    errors: HashMap<u64, (String, Option<String>)>,
    /// The full names of the groups of the file, by id.
    groups: HashMap<u64, String>,
}

impl OutputParser for Json {
    fn feed(&mut self, line: &str) -> Vec<Event> {
        let line = line.trim_end();
        if line.starts_with('{') {
            self.partial.clear();
        }
        if !self.partial.is_empty() || line.starts_with('{') {
            self.partial.push_str(line);
        }
        let Ok(event) = serde_json::from_str::<Line>(&self.partial) else {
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

impl Json {
    fn event(&mut self, event: Line) -> Vec<Event> {
        match event.kind.as_str() {
            "group" => {
                if let Some(group) = event.group {
                    self.groups.insert(group.id, group.name);
                }
                Vec::new()
            }
            "testStart" => {
                if let Some(test) = event.test {
                    // Loading a file is a test too, which the tree has not.
                    if !test.name.starts_with("loading ") {
                        let file = test.url.as_deref().and_then(|url| relative(url, &self.dir));
                        let groups = test
                            .groups
                            .iter()
                            .filter_map(|id| self.groups.get(id))
                            .filter(|name| !name.is_empty())
                            .cloned()
                            .collect();
                        self.running.insert(
                            test.id,
                            Running {
                                name: test.name,
                                file,
                                started: event.time,
                                groups,
                                line: test.line.map_or(0, |line| line.saturating_sub(1)),
                            },
                        );
                    }
                }
                Vec::new()
            }
            "error" => {
                if let (Some(id), Some(error)) = (event.test_id, event.error) {
                    self.errors.entry(id).or_insert((error, event.stack));
                }
                Vec::new()
            }
            "testDone" if !event.hidden => {
                let Some(id) = event.test_id else {
                    return Vec::new();
                };
                let Some(test) = self.running.remove(&id) else {
                    return Vec::new();
                };
                let status = match (event.skipped, event.result.as_deref()) {
                    (true, _) => Status::Skipped,
                    (false, Some("success")) => Status::Passed,
                    _ => Status::Failed,
                };
                let took = test
                    .started
                    .zip(event.time)
                    .map(|(from, to)| Duration::from_millis(to.saturating_sub(from)));
                let failure = (status == Status::Failed).then(|| {
                    let (message, stack) = self
                        .errors
                        .remove(&id)
                        .unwrap_or_else(|| ("The test failed.".to_owned(), None));
                    Failure {
                        message,
                        place: stack.and_then(|stack| place_in(&stack, &self.dir)),
                    }
                });
                // The reading of the source cannot tell the tests a loop makes.
                let mut events: Vec<Event> = self.declared(&test).into_iter().collect();
                events.extend(Event::ended(test.name, status, took, failure));
                for event in &mut events {
                    event.scope.clone_from(&test.file);
                }
                events
            }
            _ => Vec::new(),
        }
    }
}

impl Json {
    /// The case a test that ran is, for the tree to learn of the tests that
    /// the source does not show.
    fn declared(&self, test: &Running) -> Option<Event> {
        let file = test.file.as_ref()?;
        let mut groups = vec![
            Group::new(GroupKind::Package, folder_name(&self.dir)),
            Group::new(GroupKind::File, file),
        ];
        // Each group's name holds its parents' before its own title.
        let mut before = "";
        for name in &test.groups {
            let title = name
                .strip_prefix(before)
                .map_or(name.as_str(), str::trim_start);
            groups.push(Group::new(GroupKind::Module, title));
            before = name;
        }
        let own = test
            .name
            .strip_prefix(before)
            .map_or(test.name.as_str(), str::trim_start);
        Some(Event::found(TestCase {
            runner: ID,
            groups,
            name: own.to_owned(),
            project: String::new(),
            unit: file.clone(),
            scope: Some(file.clone()),
            filter: test.name.clone(),
            location: Some(Location {
                file: self.dir.join(file),
                line: test.line,
                key: None,
            }),
        }))
    }
}

/// Where a stack says a test failed: the first frame that is not of the test
/// libraries, the SDK or a package. A frame is `test\a_test.dart 13:7  main`,
/// the path relative to the package.
fn place_in(stack: &str, dir: &Path) -> Option<Place> {
    stack.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        let (path, position) = (words.next()?, words.next()?);
        let (number, column) = position.split_once(':')?;
        let own = !path.contains(':') && Path::new(path).extension().is_some_and(|e| e == "dart");
        own.then(|| {
            Some(place::within(
                Place {
                    path: path.to_owned(),
                    line: number.parse().ok()?,
                    column: column.parse().ok()?,
                },
                dir,
            ))
        })
        .flatten()
    })
}

/// The path of the `file:` URL of a test file, relative to the package.
fn relative(url: &str, dir: &Path) -> Option<String> {
    url.starts_with("file://")
        .then(|| walk::relative(dir, Path::new(&place::from_url(url))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::model::What;

    /// What `dart test --reporter json` prints for a file with one group,
    /// after the reporter's documentation.
    const RUN: &str = r#"{"protocolVersion":"0.1.1","runnerVersion":"1.25.0","pid":1,"type":"start","time":0}
{"suite":{"id":0,"platform":"vm","path":"test/math_test.dart"},"type":"suite","time":0}
{"test":{"id":1,"name":"loading test/math_test.dart","suiteID":0,"groupIDs":[],"metadata":{"skip":false,"skipReason":null},"line":null,"column":null,"url":null},"type":"testStart","time":5}
{"testID":1,"result":"success","skipped":false,"hidden":true,"type":"testDone","time":600}
{"test":{"id":2,"name":"math adds","suiteID":0,"groupIDs":[2],"metadata":{"skip":false,"skipReason":null},"line":5,"column":5,"url":"file:///p/test/math_test.dart"},"type":"testStart","time":610}
{"testID":2,"result":"success","skipped":false,"hidden":false,"type":"testDone","time":615}
{"test":{"id":3,"name":"math fails","suiteID":0,"groupIDs":[2],"metadata":{"skip":false,"skipReason":null},"line":8,"column":5,"url":"file:///p/test/math_test.dart"},"type":"testStart","time":620}
{"testID":3,"error":"Expected: <3>\n  Actual: <2>\n","stackTrace":"package:test_api/src/expect.dart 148:31  fail\ntest/math_test.dart 9:7  main.<fn>.<fn>\n","isFailure":true,"type":"error","time":630}
{"testID":3,"result":"failure","skipped":false,"hidden":false,"type":"testDone","time":631}
{"test":{"id":4,"name":"math skipped","suiteID":0,"groupIDs":[2],"metadata":{"skip":true,"skipReason":"later"},"line":12,"column":5,"url":"file:///p/test/math_test.dart"},"type":"testStart","time":640}
{"testID":4,"result":"success","skipped":true,"hidden":false,"type":"testDone","time":641}
{"success":false,"type":"done","time":700}
"#;

    #[test]
    fn a_test_a_loop_made_is_found_with_its_groups_and_place() {
        let mut json = Json {
            dir: "/p".into(),
            ..Json::default()
        };
        let lines = [
            r#"{"group":{"id":2,"suiteID":0,"parentID":null,"name":"","metadata":{"skip":false,"skipReason":null},"testCount":2,"line":null,"column":null,"url":null},"type":"group","time":1}"#,
            r#"{"group":{"id":3,"suiteID":0,"parentID":2,"name":"math","metadata":{"skip":false,"skipReason":null},"testCount":2,"line":7,"column":3,"url":"file:///p/test/math%20test.dart"},"type":"group","time":2}"#,
            r#"{"group":{"id":4,"suiteID":0,"parentID":3,"name":"math division","metadata":{"skip":false,"skipReason":null},"testCount":1,"line":9,"column":5,"url":"file:///p/test/math%20test.dart"},"type":"group","time":3}"#,
            r#"{"test":{"id":9,"name":"math division loops a b","suiteID":0,"groupIDs":[2,3,4],"metadata":{"skip":false,"skipReason":null},"line":24,"column":7,"url":"file:///p/test/math%20test.dart"},"type":"testStart","time":4}"#,
            r#"{"testID":9,"result":"success","skipped":false,"hidden":false,"type":"testDone","time":5}"#,
        ];

        let events: Vec<Event> = lines.iter().flat_map(|line| json.feed(line)).collect();

        let found = events
            .iter()
            .find_map(|event| match &event.what {
                What::Found(case) => Some(case),
                _ => None,
            })
            .expect("a found test");
        assert_eq!(found.filter, "math division loops a b");
        assert_eq!(found.name, "loops a b");
        assert_eq!(found.unit, "test/math test.dart");
        let blocks: Vec<&str> = found.groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(&blocks[1..], ["test/math test.dart", "math", "division"]);
        assert_eq!(found.location.as_ref().map(|at| at.line), Some(23));
    }

    #[test]
    fn a_failure_is_placed_at_the_first_frame_of_the_package() {
        let stack = "package:matcher           expect\ntest\\math_test.dart 13:7  main.<fn>.<fn>\n";

        let place = place_in(stack, Path::new("/p")).expect("a place");

        assert_eq!(place.line, 13);
        assert_eq!(place.column, 7);
        assert!(place.path.ends_with("math_test.dart"), "{place:?}");
        assert_eq!(place_in("dart:core  a\n", Path::new("/p")), None);
    }

    #[test]
    fn the_json_events_tell_each_test_and_why_one_failed() {
        let mut json = Json {
            dir: "/p".into(),
            ..Json::default()
        };

        let events: Vec<Event> = RUN.lines().flat_map(|line| json.feed(line)).collect();

        let finished: Vec<(&str, Status, Option<&str>)> = events
            .iter()
            .filter_map(|event| match &event.what {
                What::Finished(status) => {
                    Some((event.name.as_str(), *status, event.scope.as_deref()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            finished,
            [
                ("math adds", Status::Passed, Some("test/math_test.dart")),
                ("math fails", Status::Failed, Some("test/math_test.dart")),
                ("math skipped", Status::Skipped, Some("test/math_test.dart")),
            ]
        );
        let failure = events.iter().find_map(|event| match &event.what {
            What::Failure(failure) => Some(failure),
            _ => None,
        });
        assert_eq!(
            failure.map(|failure| failure.message.as_str()),
            Some("Expected: <3>\n  Actual: <2>\n")
        );
        assert!(
            events
                .iter()
                .any(|event| event.what == What::Took(Duration::from_millis(5)))
        );
    }

    #[test]
    fn the_sources_give_each_test_its_group_and_file() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::create_dir(dir.path().join("test")).expect("a folder");
        std::fs::write(
            dir.path().join("pubspec.yaml"),
            "dev_dependencies:\n  test: ^1.25.0\n",
        )
        .expect("written");
        std::fs::write(
            dir.path().join("test").join("math_test.dart"),
            "void main() {\n  group('math', () {\n    test('adds', () {});\n  });\n}\n",
        )
        .expect("written");

        assert!(Dart.detects(dir.path()));
        let cases = Dart
            .discover(dir.path(), &AtomicBool::new(false))
            .expect("listed");

        assert_eq!(cases[0].filter, "math adds");
        assert_eq!(cases[0].scope.as_deref(), Some("test/math_test.dart"));
        assert_eq!(cases[0].location.as_ref().map(|place| place.line), Some(2));
    }

    #[test]
    fn flutter_packages_run_with_flutter() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::write(
            dir.path().join("pubspec.yaml"),
            "dev_dependencies:\n  flutter_test:\n    sdk: flutter\n",
        )
        .expect("written");
        let selection = Selection {
            cases: Vec::new(),
            whole: true,
            everything: true,
        };

        let task = Dart.command(dir.path(), &selection);

        assert_eq!(task.command, "flutter");
        assert_eq!(task.args, ["test", "--reporter", "json"]);
    }
}
