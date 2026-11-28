//! Vitest against a project written for the purpose.

use super::js_tools::{Titles, check_run, check_run_alone, project};
use super::{Explorer, Project};
use crate::testing::model::Status;

const SPEC: &str = r#"import { describe, it, test, expect } from 'vitest';
import { add } from './math.js';

describe('math', () => {
  it('adds', () => {
    expect(add(2, 2)).toBe(4);
  });

  it('fails on purpose', () => {
    expect(add(2, 2)).toBe(5);
  });

  describe('division', () => {
    it.skip('is skipped', () => {});
    it.todo('is todo');
    it('prints something', () => {
      console.log('hello from a passing test');
    });
  });

  it.each([
    [1, 1, 2],
    [3, 3, 7],
  ])('adds %i and %i', (a, b, want) => {
    expect(add(a, b)).toBe(want);
  });

  for (const word of ['alpha', 'with space', "q'uote"]) {
    it(`loops ${word}`, () => {
      expect(word).toBeTruthy();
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

#[test]
#[ignore = "needs the tools of VIREO_REAL_JS"]
fn a_vitest_project_is_listed_run_and_read() {
    let Some(project) = project("vitest") else {
        return;
    };
    write_vitest(&project);
    let mut explorer = Explorer::list(project.path(), "vitest");

    check_run(&mut explorer, "src/math.test.js", SPEC, 13, &Titles::Arrows);
    assert_eq!(
        explorer.status("src/math.test.js > math > adds 3 and 3"),
        Status::Failed
    );
}

#[test]
#[ignore = "needs the tools of VIREO_REAL_JS"]
fn some_vitest_tests_are_run_alone() {
    let Some(project) = project("vitest") else {
        return;
    };
    write_vitest(&project);
    let mut explorer = Explorer::list(project.path(), "vitest");

    check_run_alone(&mut explorer, "src/math.test.js", &Titles::Arrows);
}

pub(super) fn write_vitest(project: &Project) {
    project
        .write(
            "package.json",
            r#"{"name":"vitest-sample","type":"module","devDependencies":{"vitest":"*"}}"#,
        )
        .write(
            "src/math.js",
            "export const add = (a, b) => a + b;
",
        )
        .write("src/math.test.js", SPEC);
}
