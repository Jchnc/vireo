//! Per-test outcomes in the output of a Rust test run.

use std::collections::HashMap;

use vireo_editor_view::RunState;

use crate::tasks::ansi;

/// The test a libtest line reports and whether it passed: `test a::b ... ok`
/// is `("a::b", true)`. Lines about ignored tests, and everything else
/// libtest prints, are not results.
pub(crate) fn libtest(line: &str) -> Option<(String, bool)> {
    let line = ansi::strip(line);
    let report = line.trim().strip_prefix("test ")?;
    let (name, outcome) = report.rsplit_once(" ... ")?;
    match outcome.trim() {
        "ok" => Some((name.to_owned(), true)),
        "FAILED" => Some((name.to_owned(), false)),
        _ => None,
    }
}

/// The states of the tests of a file that `results` (by full name) tell
/// of, keyed as the editor keys its items. `module` is the module path of
/// the file, which the full names start with.
pub(crate) fn states(
    results: &HashMap<String, bool>,
    module: &[String],
) -> impl Iterator<Item = (String, RunState)> {
    let prefix = if module.is_empty() {
        String::new()
    } else {
        format!("{}::", module.join("::"))
    };
    results.iter().filter_map(move |(name, passed)| {
        let inside = name.strip_prefix(&prefix)?;
        let state = if *passed {
            RunState::Passed
        } else {
            RunState::Failed
        };
        Some((format!("test:{inside}"), state))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passed_and_failed_tests_are_results() {
        assert_eq!(
            libtest("test tests::adds ... ok"),
            Some(("tests::adds".to_owned(), true))
        );
        assert_eq!(
            libtest("  test tests::fails ... FAILED\r"),
            Some(("tests::fails".to_owned(), false))
        );
        assert_eq!(
            libtest("\u{1b}[32mtest a::b ... ok\u{1b}[0m"),
            Some(("a::b".to_owned(), true))
        );
    }

    #[test]
    fn other_lines_are_not() {
        for line in [
            "test tests::slow ... ignored",
            "test tests::slow ... ignored, takes long",
            "running 3 tests",
            "test result: ok. 3 passed; 0 failed",
            "failures:",
            "test a::b",
            "",
        ] {
            assert_eq!(libtest(line), None, "{line}");
        }
    }

    #[test]
    fn states_are_keyed_like_the_items_of_the_file() {
        let results = HashMap::from([
            ("util::tests::adds".to_owned(), true),
            ("util::tests::subtracts".to_owned(), false),
            ("other::tests::adds".to_owned(), true),
        ]);
        let module = vec!["util".to_owned()];

        let mut states: Vec<_> = states(&results, &module).collect();
        states.sort_by(|a, b| a.0.cmp(&b.0));

        assert_eq!(
            states,
            [
                ("test:tests::adds".to_owned(), RunState::Passed),
                ("test:tests::subtracts".to_owned(), RunState::Failed),
            ]
        );
    }

    #[test]
    fn the_root_of_a_crate_has_no_prefix_to_strip() {
        let results = HashMap::from([("tests::adds".to_owned(), true)]);

        let states: Vec<_> = states(&results, &[]).collect();

        assert_eq!(states, [("test:tests::adds".to_owned(), RunState::Passed)]);
    }
}
