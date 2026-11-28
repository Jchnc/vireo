//! Mocha against a project written for the purpose.

use super::js_tools::{Titles, check_run, check_run_alone, project};
use super::{Explorer, Project};

const MOCHA: &str = r#"const assert = require('assert');
const { add } = require('../src/math');

describe('math', function () {
  it('adds', function () {
    assert.strictEqual(add(2, 2), 4);
  });

  it('fails on purpose', function () {
    assert.strictEqual(add(2, 2), 5, 'two and two are four');
  });

  describe('division', function () {
    it.skip('is skipped', function () {});
    it('is pending');
    it('prints something', function () {
      console.log('hello from a passing test');
    });
  });

  for (const word of ['alpha', 'with space', "q'uote"]) {
    it(`loops ${word}`, function () {
      assert.ok(word);
    });
  }

  it('is slow', function (done) {
    setTimeout(done, 400);
  });
});

it('top level', function () {});

it('throws', function () {
  throw new Error('boom');
});
"#;

pub(super) fn write_mocha(project: &Project) {
    project
        .write(
            "package.json",
            r#"{"name":"mocha-sample","devDependencies":{"mocha":"*"}}"#,
        )
        .write(".mocharc.json", r#"{"spec":["test/**/*.js"]}"#)
        .write(
            "src/math.js",
            "exports.add = (a, b) => a + b;
",
        )
        .write("test/math.test.js", MOCHA);
}

#[test]
#[ignore = "needs the tools of VIREO_REAL_JS"]
fn a_mocha_project_is_listed_run_and_read() {
    let Some(project) = project("mocha") else {
        return;
    };
    write_mocha(&project);
    let mut explorer = Explorer::list(project.path(), "mocha");

    check_run(
        &mut explorer,
        "test/math.test.js",
        MOCHA,
        11,
        &Titles::Spaces,
    );
}

#[test]
#[ignore = "needs the tools of VIREO_REAL_JS"]
fn some_mocha_tests_are_run_alone() {
    let Some(project) = project("mocha") else {
        return;
    };
    write_mocha(&project);
    let mut explorer = Explorer::list(project.path(), "mocha");

    check_run_alone(&mut explorer, "test/math.test.js", &Titles::Spaces);
}
