//! `cargo test` against a Cargo project written for the purpose.

use super::{Explorer, Project, available, line_of, row};
use crate::testing::model::Status;

const MANIFEST: &str = r#"[package]
name = "sample-lib"
version = "0.1.0"
edition = "2021"
"#;

const LIB: &str = r#"pub fn add(a: i32, b: i32) -> i32 {
    a + b
}

pub fn halve(n: i32) -> i32 {
    n / 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds() {
        assert_eq!(add(2, 2), 4);
    }

    #[test]
    fn adds_wrongly() {
        assert_eq!(add(2, 2), 5, "two and two are four");
    }

    #[test]
    #[ignore = "not on this machine"]
    fn skipped() {
        assert_eq!(add(1, 1), 2);
    }

    #[test]
    fn prints_something() {
        println!("hello from a passing test");
        assert!(true);
    }

    #[test]
    fn panics_with_output() {
        println!("about to panic");
        let n: Option<i32> = None;
        n.expect("a value was needed");
    }

    mod nested {
        use super::*;

        #[test]
        fn halves() {
            assert_eq!(halve(8), 4);
        }

        mod deeper {
            #[test]
            fn is_deep() {}
        }
    }

    macro_rules! table {
        ($($name:ident: $a:expr, $b:expr, $want:expr;)*) => {$(
            #[test]
            fn $name() {
                assert_eq!(add($a, $b), $want);
            }
        )*};
    }

    table! {
        table_one: 1, 1, 2;
        table_wrong: 3, 3, 7;
    }

    #[test]
    fn takes_a_moment() {
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}
"#;

const INTEGRATION: &str = r"use sample_lib::add;

#[test]
fn adds_from_outside() {
    assert_eq!(add(10, 5), 15);
}

#[test]
fn fails_from_outside() {
    assert_eq!(add(1, 1), 3);
}
";

pub(super) fn project() -> Project {
    let project = Project::new("cargo");
    project
        .write("Cargo.toml", MANIFEST)
        .write("src/lib.rs", LIB)
        .write("tests/outside.rs", INTEGRATION);
    project
}

#[test]
#[ignore = "builds a Cargo project, which takes a few seconds"]
fn a_cargo_project_is_listed_run_and_read() {
    if !available(&["cargo"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "cargo");

    let tree = explorer.tree();
    assert_eq!(tree.len(), 12, "{tree:#?}");
    for name in [
        "tests::adds",
        "tests::nested::halves",
        "tests::nested::deeper::is_deep",
        "tests::table_wrong",
        "adds_from_outside",
    ] {
        explorer.index(name);
    }
    let located = |filter: &str| {
        let case = &explorer.cases()[explorer.index(filter)];
        let at = case.location.as_ref().expect("a place");
        (
            at.file.file_name().unwrap().to_string_lossy().into_owned(),
            at.line,
        )
    };
    assert_eq!(
        located("tests::adds"),
        ("lib.rs".to_owned(), row(LIB, "fn adds("))
    );
    assert_eq!(
        located("tests::nested::halves"),
        ("lib.rs".to_owned(), row(LIB, "fn halves("))
    );
    assert_eq!(
        located("fails_from_outside"),
        (
            "outside.rs".to_owned(),
            row(INTEGRATION, "fn fails_from_outside(")
        )
    );

    let ran = explorer.run_all();

    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].code, Some(1), "{}", ran[0].said());
    let status = |filter| explorer.status(filter);
    assert_eq!(
        status("tests::adds"),
        Status::Passed,
        "{}",
        explorer.summary()
    );
    assert_eq!(status("tests::adds_wrongly"), Status::Failed);
    assert_eq!(status("tests::skipped"), Status::Skipped);
    assert_eq!(status("tests::panics_with_output"), Status::Failed);
    assert_eq!(status("tests::nested::deeper::is_deep"), Status::Passed);
    assert_eq!(status("tests::table_one"), Status::Passed);
    assert_eq!(status("tests::table_wrong"), Status::Failed);
    assert_eq!(status("adds_from_outside"), Status::Passed);
    assert_eq!(status("fails_from_outside"), Status::Failed);
    let failure = explorer
        .outcome("tests::adds_wrongly")
        .failure
        .as_ref()
        .expect("a failure");
    assert!(
        failure.message.contains("two and two are four"),
        "{failure:?}"
    );
    let place = failure.place.as_ref().expect("a place");
    assert!(place.path.ends_with("lib.rs"), "{place:?}");
    assert_eq!(place.line, line_of(LIB, "two and two are four"));
    let panic = explorer
        .outcome("tests::panics_with_output")
        .failure
        .as_ref()
        .expect("a failure");
    assert!(panic.message.contains("a value was needed"), "{panic:?}");
    assert!(
        explorer
            .outcome("fails_from_outside")
            .failure
            .as_ref()
            .and_then(|f| f.place.as_ref())
            .is_some_and(|place| place.path.ends_with("outside.rs")
                && place.line == line_of(INTEGRATION, "add(1, 1), 3"))
    );
    // libtest times its tests only on nightly, so a stable run has none.
}

#[test]
#[ignore = "builds a Cargo project, which takes a few seconds"]
fn some_tests_and_a_file_are_run_alone() {
    if !available(&["cargo"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "cargo");

    let ran = explorer.run_filters(&["tests::adds", "tests::nested::halves"]);

    assert_eq!(ran[0].code, Some(0), "{}", ran[0].said());
    assert_eq!(explorer.status("tests::adds"), Status::Passed);
    assert_eq!(explorer.status("tests::nested::halves"), Status::Passed);
    assert_eq!(explorer.status("tests::adds_wrongly"), Status::NotRun);
    assert_eq!(explorer.status("adds_from_outside"), Status::NotRun);
    // A test of an integration binary is run on its own too.
    explorer.run_filters(&["fails_from_outside"]);
    assert_eq!(explorer.status("fails_from_outside"), Status::Failed);
    assert_eq!(explorer.status("tests::adds"), Status::Passed);
}

#[test]
#[ignore = "builds a Cargo project, which takes a few seconds"]
fn a_stopped_cargo_run_leaves_the_tests_unreported() {
    if !available(&["cargo"]) {
        return;
    }
    let project = Project::new("cargo stop");
    project.write("Cargo.toml", MANIFEST).write(
        "src/lib.rs",
        "#[test]
fn quick() {}
#[test]
fn forever() {
    std::thread::sleep(std::time::Duration::from_secs(60));
}
",
    );
    let mut explorer = Explorer::list(project.path(), "cargo");
    let started = std::time::Instant::now();

    let ran = explorer.run_until(|_| true, |line| line.contains("test quick ... ok"));

    assert_eq!(ran[0].code, None, "{}", ran[0].said());
    assert!(started.elapsed().as_secs() < 30, "the run was not stopped");
    assert!(
        explorer
            .cases()
            .iter()
            .all(|case| explorer.status(&case.filter) != Status::Running)
    );
}
