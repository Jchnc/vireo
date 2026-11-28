//! Playwright against a project written for the purpose. The tests use no
//! browser, so the tool runs without any installed.

use super::js_tools::project;
use super::{Explorer, Project, line_of};
use crate::testing::model::Status;

const SPEC: &str = r#"const { test, expect } = require('@playwright/test');

const add = (a, b) => a + b;

test.describe('math', () => {
  test('adds', async () => {
    expect(add(2, 2)).toBe(4);
  });

  test('fails on purpose', async () => {
    expect(add(2, 2)).toBe(5);
  });

  test.describe('division', () => {
    test.skip('is skipped', async () => {});
    test('prints something', async () => {
      console.log('hello from a passing test');
    });
  });

  for (const word of ['alpha', 'with space', "q'uote"]) {
    test(`loops ${word}`, async () => {
      expect(word).toBeTruthy();
    });
  }

  test('is slow', async () => {
    await new Promise((resolve) => setTimeout(resolve, 400));
  });
});

test('top level', async () => {});

test('throws', async () => {
  throw new Error('boom');
});
"#;

pub(super) fn write(project: &Project) {
    project
        .write(
            "package.json",
            r#"{"name":"playwright-sample","devDependencies":{"@playwright/test":"*"}}"#,
        )
        .write(
            "playwright.config.js",
            "module.exports = { testDir: './tests', workers: 1 };\n",
        )
        .write("tests/math.spec.js", SPEC);
}

#[test]
#[ignore = "needs the tools of VIREO_REAL_JS"]
fn a_playwright_project_is_listed_run_and_read() {
    let Some(project) = project("playwright") else {
        return;
    };
    write(&project);
    let mut explorer = Explorer::list(project.path(), "playwright");
    assert_eq!(explorer.tree().len(), 10, "{:#?}", explorer.tree());

    let ran = explorer.run_all();

    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].code, Some(1), "{}", ran[0].said());
    let status = |line: &str, titles: &str| {
        explorer.status(&format!("tests/math.spec.js:{line} › {titles}"))
    };
    let at = |text: &str| line_of(SPEC, text);
    assert_eq!(
        status(&at("test('adds'").to_string(), "math › adds"),
        Status::Passed,
        "{}",
        explorer.summary()
    );
    assert_eq!(
        status(
            &at("test('fails on purpose'").to_string(),
            "math › fails on purpose"
        ),
        Status::Failed
    );
    let loops = at("test(`loops").to_string();
    for word in ["alpha", "with space", "q'uote"] {
        assert_eq!(
            status(&loops, &format!("math › loops {word}")),
            Status::Passed,
            "{}",
            explorer.summary()
        );
    }
    assert_eq!(
        status(
            &at("test.skip('is skipped'").to_string(),
            "math › division › is skipped"
        ),
        Status::Skipped
    );
    assert_eq!(
        status(&at("test('throws'").to_string(), "throws"),
        Status::Failed
    );
    let failure = explorer
        .outcome(&format!(
            "tests/math.spec.js:{} › math › fails on purpose",
            at("test('fails on purpose'")
        ))
        .failure
        .clone()
        .expect("a failure");
    assert!(failure.message.contains("Expected: 5"), "{failure:?}");
    let place = failure.place.expect("a place");
    assert!(place.path.ends_with("math.spec.js"), "{place:?}");
    assert!(place.path.contains("playwright project"), "{place:?}");
    assert_eq!(place.line, at("toBe(5)"));
}

#[test]
#[ignore = "needs the tools of VIREO_REAL_JS"]
fn some_playwright_tests_are_run_alone() {
    let Some(project) = project("playwright") else {
        return;
    };
    write(&project);
    let mut explorer = Explorer::list(project.path(), "playwright");
    explorer.run_all();
    let line = line_of(SPEC, "test('adds'");
    let loops = line_of(SPEC, "test(`loops");

    let ran = explorer.run_filters(&[
        &format!("tests/math.spec.js:{line} › math › adds"),
        &format!("tests/math.spec.js:{loops} › math › loops q'uote"),
    ]);

    assert_eq!(ran[0].code, Some(0), "{}", ran[0].said());
    assert_eq!(
        explorer.status(&format!("tests/math.spec.js:{loops} › math › loops q'uote")),
        Status::Passed
    );
}
