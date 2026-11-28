//! Deno against a project written for the purpose.

use super::{Explorer, Project, available, line_of};
use crate::testing::model::Status;

const TESTS: &str = r#"import assert from "node:assert";

const add = (a: number, b: number): number => a + b;

Deno.test("adds", () => {
  assert.strictEqual(add(2, 2), 4);
});

Deno.test("fails on purpose", () => {
  assert.strictEqual(add(2, 2), 5, "two and two are four");
});

Deno.test({ name: "is skipped", ignore: true, fn() {} });

Deno.test("prints something", () => {
  console.log("hello from a passing test");
});

for (const word of ["alpha", "with space", "q'uote"]) {
  Deno.test(`loops ${word}`, () => {
    assert.ok(word);
  });
}

Deno.test("is slow", async () => {
  await new Promise((resolve) => setTimeout(resolve, 400));
});

Deno.test("throws", () => {
  throw new Error("boom");
});
"#;

pub(super) fn project() -> Project {
    let project = Project::new("deno");
    project
        .write("deno.json", "{}\n")
        .write("math_test.ts", TESTS);
    project
}

#[test]
#[ignore = "runs Deno, which may not be installed"]
fn a_deno_project_is_listed_run_and_read() {
    if !available(&["deno"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "deno");
    assert_eq!(explorer.tree().len(), 5, "{:#?}", explorer.tree());

    // The first run teaches the tree the tests a loop and an object make; the
    // second marks them running, so that a skipped one is told as skipped.
    explorer.run_all();
    let ran = explorer.run_all();

    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].code, Some(1), "{}", ran[0].said());
    let status = |name: &str| explorer.status(&format!("math_test.ts > {name}"));
    assert_eq!(status("adds"), Status::Passed, "{}", explorer.summary());
    assert_eq!(status("fails on purpose"), Status::Failed);
    assert_eq!(status("is skipped"), Status::Skipped);
    assert_eq!(status("prints something"), Status::Passed);
    assert_eq!(status("loops alpha"), Status::Passed);
    assert_eq!(status("loops with space"), Status::Passed);
    assert_eq!(status("loops q'uote"), Status::Passed);
    assert_eq!(status("throws"), Status::Failed);
    let failure = explorer
        .outcome("math_test.ts > fails on purpose")
        .failure
        .clone()
        .expect("a failure");
    assert!(
        failure.message.contains("two and two are four"),
        "{failure:?}"
    );
    let place = failure.place.expect("a place");
    assert!(place.path.ends_with("math_test.ts"), "{place:?}");
    assert!(place.path.contains("deno project"), "{place:?}");
    assert!(!place.path.contains("file:"), "{place:?}");
    assert_eq!(place.line, line_of(TESTS, "two and two are four"));
    assert!(
        explorer
            .outcome("math_test.ts > is slow")
            .took
            .is_some_and(|took| took.as_millis() >= 350),
        "{}",
        explorer.summary()
    );
}

#[test]
#[ignore = "runs Deno, which may not be installed"]
fn some_deno_tests_are_run_alone() {
    if !available(&["deno"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "deno");
    explorer.run_all();

    let ran = explorer.run_filters(&[
        "math_test.ts > adds",
        "math_test.ts > loops q'uote",
        "math_test.ts > loops with space",
    ]);

    assert_eq!(ran[0].code, Some(0), "{}", ran[0].said());
    assert_eq!(
        explorer.status("math_test.ts > loops q'uote"),
        Status::Passed
    );
    assert_eq!(explorer.status("math_test.ts > throws"), Status::Failed);
}
