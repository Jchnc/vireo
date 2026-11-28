//! Bun against a project written for the purpose.

use super::{Explorer, Project, available, line_of};
use crate::testing::model::Status;

const PACKAGE: &str = r#"{"name":"bun-sample","scripts":{"test":"bun test"}}"#;

const TESTS: &str = r#"import { describe, expect, test } from "bun:test";

const add = (a: number, b: number): number => a + b;

describe("math", () => {
  test("adds", () => {
    expect(add(2, 2)).toBe(4);
  });

  test("fails on purpose", () => {
    expect(add(2, 2)).toBe(5);
  });

  describe("division", () => {
    test.skip("is skipped", () => {});
    test.todo("is todo");
    test("prints something", () => {
      console.log("hello from a passing test");
    });
  });

  test.each([
    [1, 1, 2],
    [3, 3, 7],
  ])("adds %i and %i", (a, b, want) => {
    expect(add(a, b)).toBe(want);
  });

  for (const word of ["alpha", "with space", "q'uote"]) {
    test(`loops ${word}`, () => {
      expect(word).toBeTruthy();
    });
  }

  test("is slow", async () => {
    await new Promise((resolve) => setTimeout(resolve, 400));
  });
});

test("top level", () => {});

test("throws", () => {
  throw new Error("boom");
});
"#;

pub(super) fn project() -> Project {
    let project = Project::new("bun");
    project
        .write("package.json", PACKAGE)
        .write("math.test.ts", TESTS);
    project
}

#[test]
#[ignore = "runs Bun, which may not be installed"]
fn a_bun_project_is_listed_run_and_read() {
    if !available(&["bun"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "bun");
    assert_eq!(explorer.tree().len(), 7, "{:#?}", explorer.tree());

    let ran = explorer.run_all();

    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].code, Some(1), "{}", ran[0].said());
    let status = |name: &str| explorer.status(&format!("math.test.ts > {name}"));
    assert_eq!(
        status("math > adds"),
        Status::Passed,
        "{}",
        explorer.summary()
    );
    assert_eq!(status("math > fails on purpose"), Status::Failed);
    assert_eq!(status("math > division > is skipped"), Status::Skipped);
    assert_eq!(status("math > division > prints something"), Status::Passed);
    assert_eq!(status("math > adds 1 and 1"), Status::Passed);
    assert_eq!(status("math > adds 3 and 3"), Status::Failed);
    assert_eq!(status("math > loops alpha"), Status::Passed);
    assert_eq!(status("math > loops with space"), Status::Passed);
    assert_eq!(status("math > loops q'uote"), Status::Passed);
    assert_eq!(status("top level"), Status::Passed);
    assert_eq!(status("throws"), Status::Failed);
    let failure = explorer
        .outcome("math.test.ts > math > fails on purpose")
        .failure
        .clone()
        .expect("a failure");
    assert!(
        failure.message.contains("expect(received).toBe(expected)"),
        "{failure:?}"
    );
    let place = failure.place.expect("a place");
    assert!(place.path.ends_with("math.test.ts"), "{place:?}");
    assert!(place.path.contains("bun project"), "{place:?}");
    assert_eq!(place.line, line_of(TESTS, "toBe(5)"));
    assert!(
        explorer
            .outcome("math.test.ts > math > is slow")
            .took
            .is_some_and(|took| took.as_millis() >= 350),
        "{}",
        explorer.summary()
    );
}

#[test]
#[ignore = "runs Bun, which may not be installed"]
fn some_bun_tests_are_run_alone() {
    if !available(&["bun"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "bun");
    explorer.run_all();

    let ran = explorer.run_filters(&[
        "math.test.ts > math > adds",
        "math.test.ts > math > loops q'uote",
        "math.test.ts > math > loops with space",
    ]);

    assert_eq!(ran[0].code, Some(0), "{}", ran[0].said());
    assert_eq!(
        explorer.status("math.test.ts > math > loops q'uote"),
        Status::Passed
    );
    assert_eq!(explorer.status("math.test.ts > throws"), Status::Failed);
}
