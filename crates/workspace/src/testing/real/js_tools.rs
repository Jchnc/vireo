//! What the tests of the JavaScript tools share: a project inside the folder
//! of the installed tools, and the checks of a run of the sample project.

use super::{Explorer, Project, available, javascript_tools, line_of};
use crate::testing::model::Status;

/// A project inside the folder of the installed tools, so that they are
/// found from it, as the tools of a monorepo's top are.
pub(super) fn project(name: &str) -> Option<Project> {
    if !available(&["node"]) {
        return None;
    }
    let tools = javascript_tools()?;
    let base = tools.join("projects");
    std::fs::create_dir_all(&base).expect("a folder");
    Some(Project::in_folder(&base, name))
}

/// How a tool names a test: the file, then the titles joined as it likes.
pub(super) enum Titles {
    /// `file > block > test`, as Vitest and Jest print them.
    Arrows,
    /// `file > block test`, as Mocha's full titles are.
    Spaces,
}

impl Titles {
    /// The name of the test whose titles, joined by ` > `, are `titles`.
    pub(super) fn name(&self, file: &str, titles: &str) -> String {
        match self {
            Self::Arrows => format!("{file} > {titles}"),
            Self::Spaces => format!("{file} > {}", titles.replace(" > ", " ")),
        }
    }
}

/// What every one of the tools' projects below has the same shape of: the
/// tests the loops and tables make, a failure, a skip and a slow test.
pub(super) fn check_run(
    explorer: &mut Explorer,
    file: &str,
    source: &str,
    tests: usize,
    titles: &Titles,
) {
    assert_eq!(explorer.tree().len(), tests, "{:#?}", explorer.tree());
    let ran = explorer.run_all();
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].code, Some(1), "{}", ran[0].said());
    let status = |name: &str| explorer.status(&titles.name(file, name));
    assert_eq!(
        status("math > adds"),
        Status::Passed,
        "{}",
        explorer.summary()
    );
    assert_eq!(status("math > fails on purpose"), Status::Failed);
    assert_eq!(status("math > division > is skipped"), Status::Skipped);
    assert_eq!(status("math > division > prints something"), Status::Passed);
    assert_eq!(status("math > loops alpha"), Status::Passed);
    assert_eq!(status("math > loops with space"), Status::Passed);
    assert_eq!(status("math > loops q'uote"), Status::Passed);
    assert_eq!(status("top level"), Status::Passed);
    assert_eq!(status("throws"), Status::Failed);
    let failure = explorer
        .outcome(&titles.name(file, "math > fails on purpose"))
        .failure
        .clone()
        .expect("a failure");
    let place = failure.place.expect("a place");
    assert!(place.path.ends_with("math.test.js"), "{place:?}");
    assert!(place.path.contains("vireo real"), "{place:?}");
    let want = line_of(source, "fails on purpose") + 1;
    assert_eq!(place.line, want, "{}", explorer.summary());
    let thrown = explorer
        .outcome(&titles.name(file, "throws"))
        .failure
        .clone()
        .expect("a failure");
    assert!(thrown.message.contains("boom"), "{thrown:?}");
    assert_eq!(
        thrown.place.map(|place| place.line),
        Some(line_of(source, "throw new Error"))
    );
    let slow = explorer.outcome(&titles.name(file, "math > is slow"));
    assert!(
        slow.took.is_some_and(|took| took.as_millis() >= 350),
        "{}",
        explorer.summary()
    );
}

/// Runs some of the tests alone, by names with spaces and quotes in them.
pub(super) fn check_run_alone(explorer: &mut Explorer, file: &str, titles: &Titles) {
    explorer.run_all();
    explorer.run_filters(&[
        &titles.name(file, "math > adds"),
        &titles.name(file, "math > loops q'uote"),
        &titles.name(file, "math > loops with space"),
    ]);
    let status = |name: &str| explorer.status(&titles.name(file, name));
    assert_eq!(status("math > loops q'uote"), Status::Passed);
    // What was not asked for keeps what it had.
    assert_eq!(status("throws"), Status::Failed, "{}", explorer.summary());
    assert_eq!(status("math > fails on purpose"), Status::Failed);
}
