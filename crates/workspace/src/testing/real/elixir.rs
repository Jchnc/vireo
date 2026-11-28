//! `mix test` against a project written for the purpose.

use super::{Explorer, Project, available, line_of};
use crate::testing::model::Status;

const MIX: &str = r#"defmodule Sample.MixProject do
  use Mix.Project

  def project do
    [app: :sample, version: "0.1.0", elixir: "~> 1.15", deps: []]
  end
end
"#;

const MATH: &str = "defmodule Math do
  def add(a, b), do: a + b
end
";

const TESTS: &str = r#"defmodule MathTest do
  use ExUnit.Case

  test "adds" do
    assert Math.add(2, 2) == 4
  end

  test "fails on purpose" do
    assert Math.add(2, 2) == 5
  end

  @tag :skip
  test "is skipped" do
  end

  test "prints something" do
    IO.puts("hello from a passing test")
  end

  for word <- ["alpha", "with space", "q'uote"] do
    test "loops #{word}" do
      assert unquote(word) != ""
    end
  end

  describe "division" do
    test "halves" do
      assert div(8, 2) == 4
    end
  end

  test "is slow" do
    Process.sleep(400)
  end

  test "raises" do
    raise ArgumentError, "boom"
  end
end
"#;

pub(super) fn project() -> Project {
    let project = Project::new("elixir");
    project
        .write("mix.exs", MIX)
        .write("lib/math.ex", MATH)
        .write("test/test_helper.exs", "ExUnit.start()\n")
        .write("test/math_test.exs", TESTS);
    project
}

#[test]
#[ignore = "runs Elixir, which may not be installed"]
fn a_mix_project_is_listed_run_and_read() {
    if !available(&["mix", "erl"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "mix");
    assert_eq!(explorer.tree().len(), 8, "{:#?}", explorer.tree());

    let ran = explorer.run_all();

    assert_eq!(ran.len(), 1);
    // The exit code of the tests comes through the program that runs them.
    assert_ne!(ran[0].code, Some(0), "{}", ran[0].said());
    let status =
        |text: &str| explorer.status(&format!("test/math_test.exs:{}", line_of(TESTS, text)));
    assert_eq!(
        status("test \"adds\""),
        Status::Passed,
        "{}",
        explorer.summary()
    );
    assert_eq!(status("test \"fails on purpose\""), Status::Failed);
    assert_eq!(status("test \"is skipped\""), Status::Skipped);
    assert_eq!(status("test \"prints something\""), Status::Passed);
    assert_eq!(status("test \"halves\""), Status::Passed);
    assert_eq!(status("test \"raises\""), Status::Failed);
    // The tests of a loop are one in the tree, as the source has them.
    assert_eq!(status("test \"loops"), Status::Passed);
    let failure = explorer
        .outcome(&format!(
            "test/math_test.exs:{}",
            line_of(TESTS, "test \"fails on purpose\"")
        ))
        .failure
        .clone()
        .expect("a failure");
    assert!(failure.message.contains("left:  4"), "{failure:?}");
    let place = failure.place.expect("a place");
    assert!(place.path.ends_with("math_test.exs"), "{place:?}");
    assert!(place.path.contains("elixir project"), "{place:?}");
    assert_eq!(place.line, line_of(TESTS, "assert Math.add(2, 2) == 5"));
    assert!(
        explorer
            .outcome(&format!(
                "test/math_test.exs:{}",
                line_of(TESTS, "test \"is slow\"")
            ))
            .took
            .is_some_and(|took| took.as_millis() >= 350),
        "{}",
        explorer.summary()
    );
}

#[test]
#[ignore = "runs Elixir, which may not be installed"]
fn some_mix_tests_are_run_alone_by_their_lines() {
    if !available(&["mix", "erl"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "mix");
    let adds = format!("test/math_test.exs:{}", line_of(TESTS, "test \"adds\""));
    let halves = format!("test/math_test.exs:{}", line_of(TESTS, "test \"halves\""));

    let ran = explorer.run_filters(&[&adds, &halves]);

    assert_eq!(ran[0].code, Some(0), "{}", ran[0].said());
    assert_eq!(explorer.status(&adds), Status::Passed);
    assert_eq!(explorer.status(&halves), Status::Passed);
}
