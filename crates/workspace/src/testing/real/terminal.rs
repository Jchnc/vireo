//! The same projects run in a terminal, whose screen the workspace reads its
//! lines from, give the same results as when the output is read from a pipe.
//! The terminal wraps what is wider than it, makes the tools print as they
//! do for a person, and starts the shell the user has.

use super::{Explorer, Project, available, javascript_tools};

/// Lists the tests of the tool `id` in the project at `dir`, runs all of them
/// by a pipe and in a terminal, and says what differs.
fn same_results(dir: &std::path::Path, id: &str) {
    let mut piped = Explorer::list(dir, id);
    piped.run_all();
    let mut screen = Explorer::list(dir, id).in_terminal();
    let ran = screen.run_all();

    assert_eq!(
        screen.results(),
        piped.results(),
        "{id} in a terminal read:\n{}",
        ran[0].said()
    );
}

#[test]
#[ignore = "builds a Cargo project, which takes a few seconds"]
fn cargo_test_reads_the_same_in_a_terminal() {
    if available(&["cargo"]) {
        same_results(super::rust::project().path(), "cargo");
    }
}

#[test]
#[ignore = "runs pytest, which may not be installed"]
fn pytest_reads_the_same_in_a_terminal() {
    if available(&["pytest"]) {
        same_results(super::pytest::pytest_project().path(), "pytest");
    }
}

#[test]
#[ignore = "runs Python, which may not be installed"]
fn unittest_reads_the_same_in_a_terminal() {
    if available(&["python"]) {
        same_results(super::unittest::unittest_project().path(), "unittest");
    }
}

#[test]
#[ignore = "runs Node.js, which may not be installed"]
fn node_test_reads_the_same_in_a_terminal() {
    if available(&["node"]) {
        same_results(super::node::project().path(), "node");
    }
}

#[test]
#[ignore = "runs Go, which may not be installed"]
fn go_test_reads_the_same_in_a_terminal() {
    if available(&["go"]) {
        same_results(super::go::project().path(), "go");
    }
}

#[test]
#[ignore = "runs .NET, which may not be installed, and restores packages"]
fn dotnet_test_reads_the_same_in_a_terminal() {
    if available(&["dotnet"]) {
        same_results(super::dotnet::project().path(), "dotnet");
    }
}

#[test]
#[ignore = "runs Bun, which may not be installed"]
fn bun_test_reads_the_same_in_a_terminal() {
    if available(&["bun"]) {
        same_results(super::bun::project().path(), "bun");
    }
}

#[test]
#[ignore = "runs Deno, which may not be installed"]
fn deno_test_reads_the_same_in_a_terminal() {
    if available(&["deno"]) {
        same_results(super::deno::project().path(), "deno");
    }
}

#[test]
#[ignore = "needs the tools of VIREO_REAL_JS"]
fn vitest_reads_the_same_in_a_terminal() {
    let Some(tools) = javascript_tools() else {
        return;
    };
    let base = tools.join("projects");
    std::fs::create_dir_all(&base).expect("a folder");
    let project = Project::in_folder(&base, "vitest");
    super::vitest::write_vitest(&project);
    same_results(project.path(), "vitest");
}

/// A project of the JavaScript tools, written by `write`.
fn javascript(name: &str, write: impl Fn(&Project), id: &str) {
    let Some(tools) = javascript_tools() else {
        return;
    };
    let base = tools.join("projects");
    std::fs::create_dir_all(&base).expect("a folder");
    let project = Project::in_folder(&base, name);
    write(&project);
    same_results(project.path(), id);
}

#[test]
#[ignore = "needs the tools of VIREO_REAL_JS"]
fn jest_reads_the_same_in_a_terminal() {
    javascript("jest", super::jest::write_jest, "jest");
}

#[test]
#[ignore = "needs the tools of VIREO_REAL_JS"]
fn mocha_reads_the_same_in_a_terminal() {
    javascript("mocha", super::mocha::write_mocha, "mocha");
}

#[test]
#[ignore = "needs the tools of VIREO_REAL_JS"]
fn playwright_reads_the_same_in_a_terminal() {
    javascript("playwright", super::playwright::write, "playwright");
}

#[test]
#[ignore = "runs PHPUnit, which may not be installed"]
fn phpunit_reads_the_same_in_a_terminal() {
    if let (true, Some(project)) = (available(&["php"]), super::php::project()) {
        same_results(project.path(), "phpunit");
    }
}

#[test]
#[ignore = "runs Dart, which may not be installed, and fetches packages"]
fn dart_test_reads_the_same_in_a_terminal() {
    if let (true, Some(project)) = (available(&["dart"]), super::dart::project()) {
        same_results(project.path(), "dart");
    }
}

#[test]
#[ignore = "runs RSpec, which may not be installed"]
fn rspec_reads_the_same_in_a_terminal() {
    if available(&["ruby", "rspec"]) {
        same_results(super::ruby::project().path(), "rspec");
    }
}

#[test]
#[ignore = "runs Ruby, which may not be installed"]
fn minitest_reads_the_same_in_a_terminal() {
    if available(&["ruby"]) {
        same_results(super::ruby::minitest_project().path(), "minitest");
    }
}

#[test]
#[ignore = "runs Elixir, which may not be installed"]
fn mix_test_reads_the_same_in_a_terminal() {
    if available(&["mix", "erl"]) {
        same_results(super::elixir::project().path(), "mix");
    }
}
