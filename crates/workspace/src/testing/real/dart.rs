//! `dart test` against a package written for the purpose.

use std::process::Command;

use super::{Explorer, Project, available, line_of};
use crate::testing::model::Status;

const PUBSPEC: &str = "name: sample
environment:
  sdk: ^3.0.0
dev_dependencies:
  test: ^1.25.0
";

const LIB: &str = "int add(int a, int b) => a + b;\n";

const TESTS: &str = r#"import 'dart:async';

import 'package:sample/sample.dart';
import 'package:test/test.dart';

void main() {
  group('math', () {
    test('adds', () {
      expect(add(2, 2), 4);
    });

    test('fails on purpose', () {
      expect(add(2, 2), 5);
    });

    group('division', () {
      test('is skipped', () {}, skip: 'not on this machine');
      test('prints something', () {
        print('hello from a passing test');
      });
    });

    for (final word in ['alpha', 'with space', "q'uote"]) {
      test('loops $word', () {
        expect(word, isNotEmpty);
      });
    }

    test('is slow', () async {
      await Future.delayed(Duration(milliseconds: 400));
    });
  });

  test('top level', () {});

  test('throws', () {
    throw StateError('boom');
  });
}
"#;

/// A package with its dependencies fetched, or `None` when that failed, as
/// it does without a network.
pub(super) fn project() -> Option<Project> {
    let project = Project::new("dart");
    project
        .write("pubspec.yaml", PUBSPEC)
        .write("lib/sample.dart", LIB)
        .write("test/math_test.dart", TESTS);
    let fetched = Command::new("dart")
        .args(["pub", "get"])
        .current_dir(project.path())
        .output()
        .is_ok_and(|out| out.status.success());
    if !fetched {
        eprintln!("skipped: dart pub get failed");
    }
    fetched.then_some(project)
}

#[test]
#[ignore = "runs Dart, which may not be installed, and fetches packages"]
fn a_dart_package_is_listed_run_and_read() {
    if !available(&["dart"]) {
        return;
    }
    let Some(project) = project() else {
        return;
    };
    let mut explorer = Explorer::list(project.path(), "dart");
    assert_eq!(explorer.tree().len(), 7, "{:#?}", explorer.tree());

    let ran = explorer.run_all();

    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].code, Some(1), "{}", ran[0].said());
    let status = |name: &str| explorer.status(name);
    assert_eq!(
        status("math adds"),
        Status::Passed,
        "{}",
        explorer.summary()
    );
    assert_eq!(status("math fails on purpose"), Status::Failed);
    assert_eq!(status("math division is skipped"), Status::Skipped);
    assert_eq!(status("math division prints something"), Status::Passed);
    assert_eq!(status("top level"), Status::Passed);
    assert_eq!(status("throws"), Status::Failed);
    // The tests a loop made are known from the run.
    assert_eq!(status("math loops alpha"), Status::Passed);
    assert_eq!(status("math loops with space"), Status::Passed);
    assert_eq!(status("math loops q'uote"), Status::Passed);
    let failure = explorer
        .outcome("math fails on purpose")
        .failure
        .clone()
        .expect("a failure");
    assert!(failure.message.contains("Expected: <5>"), "{failure:?}");
    let place = failure.place.expect("a place");
    assert!(place.path.ends_with("math_test.dart"), "{place:?}");
    assert!(place.path.contains("dart project"), "{place:?}");
    assert_eq!(place.line, line_of(TESTS, "expect(add(2, 2), 5)"));
    let thrown = explorer
        .outcome("throws")
        .failure
        .clone()
        .expect("a failure");
    assert!(thrown.message.contains("boom"), "{thrown:?}");
    assert_eq!(
        thrown.place.map(|place| place.line),
        Some(line_of(TESTS, "throw StateError"))
    );
    assert!(
        explorer
            .outcome("math is slow")
            .took
            .is_some_and(|took| took.as_millis() >= 350),
        "{}",
        explorer.summary()
    );
}

#[test]
#[ignore = "runs Dart, which may not be installed, and fetches packages"]
fn some_dart_tests_are_run_alone_by_name() {
    if !available(&["dart"]) {
        return;
    }
    let Some(project) = project() else {
        return;
    };
    let mut explorer = Explorer::list(project.path(), "dart");
    explorer.run_all();

    let ran = explorer.run_filters(&["math adds", "math loops q'uote", "math loops with space"]);

    assert_eq!(ran[0].code, Some(0), "{}", ran[0].said());
    assert_eq!(explorer.status("math loops q'uote"), Status::Passed);
    assert_eq!(explorer.status("throws"), Status::Failed);
}
