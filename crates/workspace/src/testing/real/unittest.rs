//! Python's `unittest` against a project written for the purpose.

use super::{Explorer, Project, available, line_of};
use crate::testing::model::Status;

const MATH: &str = r"def add(a, b):
    return a + b
";

const UNITTEST_TESTS: &str = r#"import time
import unittest

from math_ops import add


class TestMath(unittest.TestCase):
    def test_adds(self):
        self.assertEqual(add(2, 2), 4)

    def test_adds_wrongly(self):
        self.assertEqual(add(2, 2), 5, "two and two are four")

    @unittest.skip("not on this machine")
    def test_skipped(self):
        pass

    @unittest.expectedFailure
    def test_expected_to_fail(self):
        self.assertEqual(add(1, 1), 3)

    def test_documented(self):
        """Adds with a docstring, which unittest prints on a line of its own."""
        self.assertEqual(add(1, 1), 2)

    def test_prints_something(self):
        print("hello from a passing test")

    def test_slow(self):
        time.sleep(0.4)

    def test_raises(self):
        raise ValueError("boom")

    def test_sub_tests(self):
        for a, b, want in [(1, 1, 2), (3, 3, 7)]:
            with self.subTest(a=a, b=b):
                self.assertEqual(add(a, b), want)


class TestMore(unittest.TestCase):
    def test_negative(self):
        self.assertEqual(add(-1, -1), -2)


if __name__ == "__main__":
    unittest.main()
"#;

pub(super) fn unittest_project() -> Project {
    let project = Project::new("unittest");
    project
        .write("math_ops.py", MATH)
        .write("tests/__init__.py", "")
        .write("tests/test_math.py", UNITTEST_TESTS);
    project
}

#[test]
#[ignore = "runs Python, which may not be installed"]
fn a_unittest_project_is_listed_run_and_read() {
    if !available(&["python"]) {
        return;
    }
    let project = unittest_project();
    let mut explorer = Explorer::list(project.path(), "unittest");

    let tree = explorer.tree();
    assert_eq!(tree.len(), 10, "{tree:#?}");

    let ran = explorer.run_all();

    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].code, Some(1), "{}", ran[0].said());
    let status = |name: &str| explorer.status(&format!("tests.test_math.{name}"));
    assert_eq!(status("TestMath.test_adds"), Status::Passed);
    assert_eq!(status("TestMath.test_adds_wrongly"), Status::Failed);
    assert_eq!(status("TestMath.test_skipped"), Status::Skipped);
    assert_eq!(status("TestMath.test_expected_to_fail"), Status::Skipped);
    assert_eq!(status("TestMath.test_documented"), Status::Passed);
    assert_eq!(status("TestMath.test_prints_something"), Status::Passed);
    assert_eq!(status("TestMath.test_slow"), Status::Passed);
    assert_eq!(status("TestMath.test_raises"), Status::Failed);
    assert_eq!(status("TestMath.test_sub_tests"), Status::Failed);
    assert_eq!(status("TestMore.test_negative"), Status::Passed);
    let failure = explorer
        .outcome("tests.test_math.TestMath.test_adds_wrongly")
        .failure
        .clone()
        .expect("a failure");
    assert!(
        failure.message.contains("two and two are four"),
        "{failure:?}"
    );
    let place = failure.place.expect("a place");
    assert!(place.path.ends_with("test_math.py"), "{place:?}");
    assert_eq!(place.line, line_of(UNITTEST_TESTS, "two and two are four"));
}

#[test]
#[ignore = "runs Python, which may not be installed"]
fn some_unittest_tests_are_run_alone_by_their_ids() {
    if !available(&["python"]) {
        return;
    }
    let project = unittest_project();
    let mut explorer = Explorer::list(project.path(), "unittest");

    let ran = explorer.run_filters(&[
        "tests.test_math.TestMath.test_adds",
        "tests.test_math.TestMore.test_negative",
    ]);

    assert_eq!(ran[0].code, Some(0), "{}", ran[0].said());
    assert_eq!(
        explorer.status("tests.test_math.TestMath.test_adds"),
        Status::Passed
    );
    assert_eq!(
        explorer.status("tests.test_math.TestMath.test_raises"),
        Status::NotRun
    );
}

const FIXTURE_TESTS: &str = r#"import unittest


def setUpModule():
    pass


class Broken(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        raise RuntimeError("no database")

    def test_needs_it(self):
        pass

    def test_needs_it_too(self):
        pass


class Untidy(unittest.TestCase):
    @classmethod
    def tearDownClass(cls):
        raise RuntimeError("could not clean up")

    def test_works(self):
        pass


class Fine(unittest.TestCase):
    def test_fine(self):
        pass
"#;

#[test]
#[ignore = "runs Python, which may not be installed"]
fn a_failing_class_fixture_fails_the_tests_of_its_class() {
    if !available(&["python"]) {
        return;
    }
    let project = Project::new("unittest fixtures");
    project
        .write("tests/__init__.py", "")
        .write("tests/test_fixtures.py", FIXTURE_TESTS);
    let mut explorer = Explorer::list(project.path(), "unittest");

    let ran = explorer.run_all();

    assert_eq!(ran[0].code, Some(1), "{}", ran[0].said());
    let status = |name: &str| explorer.status(&format!("tests.test_fixtures.{name}"));
    assert_eq!(status("Broken.test_needs_it"), Status::Failed);
    assert_eq!(status("Broken.test_needs_it_too"), Status::Failed);
    assert_eq!(status("Untidy.test_works"), Status::Failed);
    assert_eq!(status("Fine.test_fine"), Status::Passed);
    let failure = explorer
        .outcome("tests.test_fixtures.Broken.test_needs_it")
        .failure
        .clone()
        .expect("a failure");
    assert!(
        failure.message.starts_with("setUpClass failed\n"),
        "{failure:?}"
    );
    assert!(failure.message.contains("no database"), "{failure:?}");
    let place = failure.place.expect("a place");
    assert_eq!(place.line, line_of(FIXTURE_TESTS, "no database"));
    let untidy = explorer
        .outcome("tests.test_fixtures.Untidy.test_works")
        .failure
        .clone()
        .expect("a failure");
    assert!(untidy.message.contains("could not clean up"), "{untidy:?}");
}
