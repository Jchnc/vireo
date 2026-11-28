//! `node --test` against a project written for the purpose.

use super::{Explorer, Project, available, line_of};
use crate::testing::model::Status;

const PACKAGE: &str = r#"{
  "name": "node-sample",
  "version": "1.0.0",
  "scripts": { "test": "node --test" }
}
"#;

const MATH: &str = r"exports.add = (a, b) => a + b;
";

const TESTS: &str = r#"const { describe, it, test } = require('node:test');
const assert = require('node:assert');
const { add } = require('../math.js');

describe('math', () => {
  it('adds', () => {
    assert.strictEqual(add(2, 2), 4);
  });

  it('fails on purpose', () => {
    assert.strictEqual(add(2, 2), 5, 'two and two are four');
  });

  describe('division', () => {
    it('is skipped', { skip: 'not on this machine' }, () => {});
    it('is todo', { todo: true }, () => {});
    it('prints something', () => {
      console.log('hello from a passing test');
    });
  });

  for (const word of ['alpha', 'with space', "q'uote"]) {
    it(`loops ${word}`, () => {
      assert.ok(word);
    });
  }

  it('is slow', async () => {
    await new Promise((resolve) => setTimeout(resolve, 400));
  });
});

test('top level', () => {});

test('throws', () => {
  throw new Error('boom');
});
"#;

pub(super) fn project() -> Project {
    let project = Project::new("node");
    project
        .write("package.json", PACKAGE)
        .write("math.js", MATH)
        .write("test/math.test.js", TESTS);
    project
}

#[test]
#[ignore = "runs Node.js, which may not be installed"]
fn a_node_project_is_listed_run_and_read() {
    if !available(&["node"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "node");
    assert_eq!(explorer.tree().len(), 8, "{:#?}", explorer.tree());

    let ran = explorer.run_all();

    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].code, Some(1), "{}", ran[0].said());
    let status = |name: &str| explorer.status(&format!("test/math.test.js > {name}"));
    assert_eq!(status("math > adds"), Status::Passed);
    assert_eq!(status("math > fails on purpose"), Status::Failed);
    assert_eq!(status("math > division > is skipped"), Status::Skipped);
    assert_eq!(status("math > division > prints something"), Status::Passed);
    assert_eq!(status("top level"), Status::Passed);
    assert_eq!(status("throws"), Status::Failed);
    // The tests a loop made are known from the run.
    assert_eq!(status("math > loops alpha"), Status::Passed);
    assert_eq!(status("math > loops with space"), Status::Passed);
    assert_eq!(status("math > loops q'uote"), Status::Passed);
    let failure = explorer
        .outcome("test/math.test.js > math > fails on purpose")
        .failure
        .clone()
        .expect("a failure");
    assert!(
        failure.message.contains("two and two are four"),
        "{failure:?}"
    );
    let place = failure.place.expect("a place");
    assert!(place.path.ends_with("math.test.js"), "{place:?}");
    assert_eq!(place.line, line_of(TESTS, "two and two are four"));
    assert!(
        explorer
            .outcome("test/math.test.js > math > is slow")
            .took
            .is_some_and(|took| took.as_millis() >= 350),
        "{}",
        explorer.summary()
    );
}

#[test]
#[ignore = "runs Node.js, which may not be installed"]
fn some_node_tests_are_run_alone_by_name() {
    if !available(&["node"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "node");
    explorer.run_all();

    let ran = explorer.run_filters(&[
        "test/math.test.js > math > adds",
        "test/math.test.js > math > loops q'uote",
        "test/math.test.js > math > loops with space",
    ]);

    assert_eq!(ran[0].code, Some(0), "{}", ran[0].said());
    assert_eq!(
        explorer.status("test/math.test.js > math > loops q'uote"),
        Status::Passed
    );
    // What was not asked for keeps what it had.
    assert_eq!(
        explorer.status("test/math.test.js > throws"),
        Status::Failed
    );
}
