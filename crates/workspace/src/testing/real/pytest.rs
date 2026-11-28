//! pytest against a project written for the purpose.

use super::{Explorer, Project, available, line_of, row};
use crate::testing::model::Status;

const MATH: &str = r"def add(a, b):
    return a + b
";

const PYTEST_TESTS: &str = r#"import time

import pytest

from math_ops import add


def test_adds():
    assert add(2, 2) == 4


def test_adds_wrongly():
    assert add(2, 2) == 5, "two and two are four"


@pytest.mark.skip(reason="not on this machine")
def test_skipped():
    pass


@pytest.mark.xfail(reason="known bug")
def test_expected_to_fail():
    assert add(1, 1) == 3


@pytest.mark.parametrize("a,b,want", [(1, 1, 2), (3, 3, 7), (0, 0, 0)])
def test_table(a, b, want):
    assert add(a, b) == want


@pytest.mark.parametrize("word", ["with space", "ünï", "a::b", "q'uote"])
def test_words(word):
    assert word


def test_prints_something():
    print("hello from a passing test")


def test_slow():
    time.sleep(0.4)


def test_raises():
    raise ValueError("boom")


class TestOps:
    def test_negative(self):
        assert add(-1, -1) == -2

    def test_fails_in_a_class(self):
        assert add(1, 2) == 4


@pytest.fixture
def broken():
    raise RuntimeError("fixture failed")


def test_with_a_broken_fixture(broken):
    pass
"#;

pub(super) fn pytest_project() -> Project {
    let project = Project::new("pytest");
    project
        .write("pytest.ini", "[pytest]\npythonpath = .\n")
        .write("math_ops.py", MATH)
        .write("tests/test_math.py", PYTEST_TESTS);
    project
}

#[test]
#[ignore = "runs pytest, which may not be installed"]
fn a_pytest_project_is_listed_run_and_read() {
    if !available(&["pytest"]) {
        return;
    }
    let project = pytest_project();
    let mut explorer = Explorer::list(project.path(), "pytest");

    let tree = explorer.tree();
    assert_eq!(tree.len(), 17, "{tree:#?}");
    let at = |filter: &str| {
        explorer.cases()[explorer.index(filter)]
            .location
            .as_ref()
            .map(|place| place.line)
    };
    assert_eq!(
        at("tests/test_math.py::test_adds"),
        Some(row(PYTEST_TESTS, "def test_adds("))
    );
    assert_eq!(
        at("tests/test_math.py::TestOps::test_negative"),
        Some(row(PYTEST_TESTS, "def test_negative("))
    );

    let ran = explorer.run_all();

    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].code, Some(1), "{}", ran[0].said());
    let status = |filter: &str| explorer.status(&format!("tests/test_math.py::{filter}"));
    assert_eq!(
        status("test_adds"),
        Status::Passed,
        "{}",
        explorer.summary()
    );
    assert_eq!(status("test_adds_wrongly"), Status::Failed);
    assert_eq!(status("test_skipped"), Status::Skipped);
    assert_eq!(status("test_expected_to_fail"), Status::Skipped);
    assert_eq!(status("test_table[1-1-2]"), Status::Passed);
    assert_eq!(status("test_table[3-3-7]"), Status::Failed);
    assert_eq!(status("test_words[with space]"), Status::Passed);
    assert_eq!(status("test_words[\\xfcn\\xef]"), Status::Passed);
    assert_eq!(status("test_words[a::b]"), Status::Passed);
    assert_eq!(status("test_prints_something"), Status::Passed);
    assert_eq!(status("test_raises"), Status::Failed);
    assert_eq!(status("TestOps::test_negative"), Status::Passed);
    assert_eq!(status("TestOps::test_fails_in_a_class"), Status::Failed);
    assert_eq!(status("test_with_a_broken_fixture"), Status::Failed);
    let failure = explorer
        .outcome("tests/test_math.py::test_adds_wrongly")
        .failure
        .clone()
        .expect("a failure");
    assert!(
        failure.message.contains("two and two are four"),
        "{failure:?}"
    );
    let place = failure.place.expect("a place");
    assert!(place.path.ends_with("test_math.py"), "{place:?}");
    assert_eq!(place.line, line_of(PYTEST_TESTS, "two and two are four"));
    let raised = explorer
        .outcome("tests/test_math.py::test_raises")
        .failure
        .clone()
        .expect("a failure");
    assert!(raised.message.contains("boom"), "{raised:?}");
    assert_eq!(
        raised.place.map(|place| place.line),
        Some(line_of(PYTEST_TESTS, "raise ValueError"))
    );
    let slow = explorer.outcome("tests/test_math.py::test_slow");
    assert!(
        slow.took.is_some_and(|took| took.as_millis() >= 350),
        "{slow:?}"
    );
}

#[test]
#[ignore = "runs pytest, which may not be installed"]
fn some_pytest_tests_are_run_alone_by_their_ids() {
    if !available(&["pytest"]) {
        return;
    }
    let project = pytest_project();
    let mut explorer = Explorer::list(project.path(), "pytest");

    let ran = explorer.run_filters(&[
        "tests/test_math.py::test_adds",
        "tests/test_math.py::test_words[with space]",
        "tests/test_math.py::test_words[q'uote]",
        "tests/test_math.py::TestOps::test_negative",
    ]);

    assert_eq!(ran[0].code, Some(0), "{}", ran[0].said());
    for filter in [
        "tests/test_math.py::test_adds",
        "tests/test_math.py::test_words[with space]",
        "tests/test_math.py::test_words[q'uote]",
        "tests/test_math.py::TestOps::test_negative",
    ] {
        assert_eq!(explorer.status(filter), Status::Passed, "{filter}");
    }
    assert_eq!(
        explorer.status("tests/test_math.py::test_adds_wrongly"),
        Status::NotRun
    );
}

#[test]
#[ignore = "runs pytest, which may not be installed"]
fn a_stopped_pytest_run_leaves_the_rest_unreported() {
    if !available(&["pytest"]) {
        return;
    }
    let project = pytest_project();
    let mut explorer = Explorer::list(project.path(), "pytest");

    let ran = explorer.run_until(|_| true, |line| line.contains("test_adds_wrongly"));

    assert_eq!(ran[0].code, None);
    assert_eq!(
        explorer.status("tests/test_math.py::test_with_a_broken_fixture"),
        Status::NotRun
    );
}
