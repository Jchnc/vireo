//! `go test` against a module written for the purpose.

use super::{Explorer, Project, available, line_of};
use crate::testing::model::Status;

const MOD: &str = "module example.com/sample\n\ngo 1.21\n";

const MATH: &str = r"package sample

func Add(a, b int) int { return a + b }
";

const TESTS: &str = r#"package sample

import (
	"fmt"
	"testing"
	"time"
)

func TestAdds(t *testing.T) {
	if Add(2, 2) != 4 {
		t.Fatal("two and two are four")
	}
}

func TestAddsWrongly(t *testing.T) {
	if got := Add(2, 2); got != 5 {
		t.Errorf("Add(2, 2) = %d, want 5", got)
	}
}

func TestSkipped(t *testing.T) {
	t.Skip("not on this machine")
}

func TestPrints(t *testing.T) {
	fmt.Println("hello from a passing test")
	t.Log("a log line")
}

func TestTable(t *testing.T) {
	for _, c := range []struct {
		name string
		a, b, want int
	}{{"one", 1, 1, 2}, {"two words", 3, 3, 7}} {
		t.Run(c.name, func(t *testing.T) {
			if Add(c.a, c.b) != c.want {
				t.Errorf("got %d", Add(c.a, c.b))
			}
		})
	}
}

func TestSlow(t *testing.T) {
	time.Sleep(400 * time.Millisecond)
}

func TestPanics(t *testing.T) {
	var m map[string]int
	m["a"] = 1
}
"#;

const OTHER: &str = r#"package sample

import "testing"

func TestInAnotherFile(t *testing.T) {
	if Add(1, 2) != 3 {
		t.Fatal("broken")
	}
}
"#;

const SUB: &str = r#"package sub

import "testing"

func TestSub(t *testing.T) {}
"#;

pub(super) fn project() -> Project {
    let project = Project::new("go");
    project
        .write("go.mod", MOD)
        .write("math.go", MATH)
        .write("math_test.go", TESTS)
        .write("other_test.go", OTHER)
        .write("sub/sub.go", "package sub\n")
        .write("sub/sub_test.go", SUB);
    project
}

#[test]
#[ignore = "runs Go, which may not be installed"]
fn a_go_module_is_listed_run_and_read() {
    if !available(&["go"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "go");

    assert_eq!(explorer.tree().len(), 9, "{:#?}", explorer.tree());

    let ran = explorer.run_all();
    eprintln!(
        "{}
{}",
        ran[0].said(),
        explorer.summary()
    );

    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].code, Some(1), "{}", ran[0].said());
    let status = |name: &str| explorer.status(&format!("example.com/sample::{name}"));
    assert_eq!(status("TestAdds"), Status::Passed, "{}", explorer.summary());
    assert_eq!(status("TestAddsWrongly"), Status::Failed);
    assert_eq!(status("TestSkipped"), Status::Skipped);
    assert_eq!(status("TestPrints"), Status::Passed);
    assert_eq!(status("TestTable"), Status::Failed);
    assert_eq!(status("TestSlow"), Status::Passed);
    assert_eq!(status("TestPanics"), Status::Failed);
    // A panic ends the test binary, so the tests after it never ran.
    assert_eq!(status("TestInAnotherFile"), Status::NotRun);
    assert_eq!(
        explorer.status("example.com/sample/sub::TestSub"),
        Status::Passed
    );
    let failure = explorer
        .outcome("example.com/sample::TestAddsWrongly")
        .failure
        .clone()
        .expect("a failure");
    assert!(failure.message.contains("want 5"), "{failure:?}");
    let place = failure.place.expect("a place");
    assert!(place.path.ends_with("math_test.go"), "{place:?}");
    assert_eq!(place.line, line_of(TESTS, "t.Errorf(\"Add(2, 2)"));
    let panic = explorer
        .outcome("example.com/sample::TestPanics")
        .failure
        .clone()
        .expect("a failure");
    assert_eq!(
        panic.message,
        "panic: assignment to entry in nil map [recovered, repanicked]"
    );
    let place = panic.place.expect("a place");
    assert!(place.path.ends_with("math_test.go"), "{place:?}");
    assert!(place.path.contains("go project"), "{place:?}");
    assert_eq!(place.line, line_of(TESTS, "m[\"a\"] = 1"));
    let slow = explorer.outcome("example.com/sample::TestSlow");
    assert!(
        slow.took.is_some_and(|took| took.as_millis() >= 350),
        "{}",
        explorer.summary()
    );
}

#[test]
#[ignore = "runs Go, which may not be installed"]
fn some_go_tests_are_run_alone() {
    if !available(&["go"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "go");

    let ran = explorer.run_filters(&[
        "example.com/sample::TestAdds",
        "example.com/sample::TestPrints",
    ]);

    assert_eq!(ran[0].code, Some(0), "{}", ran[0].said());
    assert_eq!(
        explorer.status("example.com/sample::TestAdds"),
        Status::Passed
    );
    assert_eq!(
        explorer.status("example.com/sample::TestPrints"),
        Status::Passed
    );
    assert_eq!(
        explorer.status("example.com/sample::TestSlow"),
        Status::NotRun
    );
    // A package alone, with the whole of it run.
    let ran = explorer.run_where(|case| case.unit.ends_with("/sub"));
    assert_eq!(ran[0].code, Some(0), "{}", ran[0].said());
    assert_eq!(
        explorer.status("example.com/sample/sub::TestSub"),
        Status::Passed
    );
}
