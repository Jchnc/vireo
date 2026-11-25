//! Problems that a language server and a task both report.
//!
//! `rust-analyzer` runs `cargo check` itself, so while it is running, what a
//! cargo task finds is mostly what it already shows. The server's problems
//! are the live ones for files that are open, so a task's problem that the
//! server reports too is left out; what only the task knows stays. Two
//! tasks that report the same problem, such as `cargo check` and
//! `cargo clippy` with a warning of the compiler, show it once as well.

pub(crate) mod notes;

use crate::problems_panel::Problem;

/// Whether `problem`, which a task reported, is one of `served`, which a
/// language server reported for the same file.
pub(crate) fn is_served(problem: &Problem, served: &[Problem]) -> bool {
    served.iter().any(|other| same_problem(problem, other))
}

/// Which of `reported`, the problems tasks reported for one file, are new:
/// those that a language server does not show and that no task before them
/// reported just the same.
pub(crate) fn fresh(served: &[Problem], reported: &[Problem]) -> Vec<bool> {
    let mut kept: Vec<&Problem> = Vec::new();
    reported
        .iter()
        .map(|problem| {
            let new =
                !is_served(problem, served) && !kept.iter().any(|other| identical(problem, other));
            if new {
                kept.push(problem);
            }
            new
        })
        .collect()
}

/// Puts the problems `reported` by tasks among `served`, which the language
/// server reported for the same file. One the server shows too, or that a
/// task before it reported, is not listed again; it lends what it knows,
/// the places it points at, to the one that is. The rest are added.
pub(crate) fn absorb(served: &mut Vec<Problem>, reported: Vec<Problem>) {
    let servers = served.len();
    for problem in reported {
        let twin = served[..servers]
            .iter()
            .position(|other| same_problem(&problem, other))
            .or_else(|| {
                served[servers..]
                    .iter()
                    .position(|other| identical(&problem, other))
                    .map(|at| at + servers)
            });
        match twin {
            Some(at) => lend_places(&mut served[at], problem),
            None => served.push(problem),
        }
    }
}

/// Adds to `kept` the places `lender` points at that it does not know yet.
fn lend_places(kept: &mut Problem, lender: Problem) {
    for place in lender.related {
        let known = kept.related.iter().any(|other| {
            other.position == place.position && headline(&other.message) == headline(&place.message)
        });
        if !known {
            kept.related.push(place);
        }
    }
}

/// Whether two problems say the same thing in the same place, which is
/// more than being the same problem seen by two tools.
fn identical(a: &Problem, b: &Problem) -> bool {
    a.level == b.level
        && a.range == b.range
        && a.code == b.code
        && headline(&a.message) == headline(&b.message)
}

/// Whether two problems are the same one: the same code on spans that
/// overlap, or, when a code is missing, the same words.
fn same_problem(a: &Problem, b: &Problem) -> bool {
    let overlap = a.range.start <= b.range.end && b.range.start <= a.range.end;
    match (&a.code, &b.code) {
        (Some(a), Some(b)) => overlap && lint_name(a) == lint_name(b),
        _ => overlap && headline(&a.message) == headline(&b.message),
    }
}

/// A code without the `clippy::` some servers leave out.
fn lint_name(code: &str) -> &str {
    code.strip_prefix("clippy::").unwrap_or(code)
}

fn headline(message: &str) -> &str {
    message.lines().next().unwrap_or_default().trim()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use vireo_lsp::PositionEncoding;
    use vireo_lsp::lsp_types::{Position, Range};

    use super::*;
    use crate::problems_panel::{Level, Related};

    fn problem(code: Option<&str>, message: &str, from: (u32, u32), to: (u32, u32)) -> Problem {
        Problem {
            level: Level::Warning,
            message: message.to_owned(),
            source: None,
            code: code.map(str::to_owned),
            code_url: None,
            range: Range::new(Position::new(from.0, from.1), Position::new(to.0, to.1)),
            encoding: PositionEncoding::Utf16,
            related: Vec::new(),
        }
    }

    #[test]
    fn the_same_code_on_the_same_span_is_one_problem() {
        let task = problem(Some("E0425"), "cannot find value `x`", (4, 8), (4, 9));
        let served = [problem(Some("E0425"), "different words", (4, 8), (4, 9))];

        assert!(is_served(&task, &served));
    }

    #[test]
    fn a_task_span_that_starts_the_servers_is_the_same_problem() {
        // A task that did not know how long the span is marks its start only.
        let task = problem(
            Some("clippy::len_zero"),
            "length comparison",
            (1, 7),
            (1, 7),
        );
        let served = [problem(
            Some("clippy::len_zero"),
            "length comparison",
            (1, 7),
            (1, 23),
        )];

        assert!(is_served(&task, &served));
    }

    #[test]
    fn a_server_may_leave_the_tool_out_of_a_lint_code() {
        let task = problem(Some("clippy::ptr_arg"), "writing `&Vec`", (0, 19), (0, 31));
        let served = [problem(Some("ptr_arg"), "writing `&Vec`", (0, 19), (0, 31))];

        assert!(is_served(&task, &served));
    }

    #[test]
    fn another_code_or_another_place_is_another_problem() {
        let task = problem(
            Some("unused_variables"),
            "unused variable: `a`",
            (3, 8),
            (3, 9),
        );

        let other_code = problem(Some("unused_mut"), "unused variable: `a`", (3, 8), (3, 9));
        let other_place = problem(
            Some("unused_variables"),
            "unused variable: `b`",
            (3, 20),
            (3, 21),
        );
        let other_line = problem(
            Some("unused_variables"),
            "unused variable: `a`",
            (5, 8),
            (5, 9),
        );

        assert!(!is_served(&task, &[other_code, other_place, other_line]));
        assert!(!is_served(&task, &[]));
    }

    #[test]
    fn a_span_over_several_lines_covers_the_lines_it_runs_through() {
        let task = problem(Some("E0308"), "mismatched types", (6, 4), (6, 4));
        let served = [problem(Some("E0308"), "mismatched types", (5, 0), (9, 1))];

        assert!(is_served(&task, &served));
    }

    #[test]
    fn without_a_code_the_words_must_match() {
        let task = problem(None, "expected `;`\nhere", (2, 5), (2, 5));

        let same = problem(Some("E0001"), "expected `;`", (2, 0), (2, 9));
        let other = problem(None, "unexpected token", (2, 0), (2, 9));

        // A server that names a code the task did not know says the same.
        assert!(is_served(&task, &[same]));
        assert!(!is_served(&task, &[other]));
    }

    fn place(line: u32, message: &str) -> Related {
        Related {
            message: message.to_owned(),
            path: PathBuf::from("src/main.rs"),
            position: Position::new(line, 0),
            place: format!("src/main.rs:{}:1", line + 1),
        }
    }

    #[test]
    fn two_tasks_that_report_the_same_warning_show_it_once() {
        let check = problem(Some("unused_variables"), "unused `a`", (3, 8), (3, 9));
        let clippy = problem(Some("unused_variables"), "unused `a`", (3, 8), (3, 9));
        let other = problem(Some("unused_variables"), "unused `b`", (4, 8), (4, 9));

        let new = fresh(&[], &[check, clippy, other]);

        assert_eq!(new, [true, false, true]);
    }

    #[test]
    fn what_a_server_shows_is_not_new_and_a_different_level_is_not_a_repeat() {
        let served = [problem(Some("E0425"), "cannot find `x`", (1, 0), (1, 1))];
        let task = problem(Some("E0425"), "cannot find `x`", (1, 0), (1, 1));
        let mut error = problem(Some("dead_code"), "never used", (2, 0), (2, 4));
        let warning = problem(Some("dead_code"), "never used", (2, 0), (2, 4));
        error.level = Level::Error;

        assert_eq!(fresh(&served, &[task]), [false]);
        assert_eq!(fresh(&[], &[error, warning]), [true, true]);
    }

    #[test]
    fn a_problem_both_tools_report_is_one_with_the_places_either_knows() {
        let mut served = vec![problem(
            Some("E0382"),
            "borrow of moved",
            (10, 15),
            (10, 19),
        )];
        served[0].related.push(place(9, "value moved here"));
        let mut task = problem(Some("E0382"), "borrow of moved", (10, 15), (10, 19));
        task.related = vec![
            place(9, "value moved here"),
            place(8, "help: consider cloning"),
        ];

        absorb(&mut served, vec![task]);

        assert_eq!(served.len(), 1);
        let notes: Vec<_> = served[0]
            .related
            .iter()
            .map(|related| related.message.as_str())
            .collect();
        // What both said is said once.
        assert_eq!(notes, ["value moved here", "help: consider cloning"]);
    }

    #[test]
    fn a_problem_only_a_task_knows_is_added_and_its_repeats_join_it() {
        let mut served = vec![problem(
            Some("E0382"),
            "borrow of moved",
            (10, 15),
            (10, 19),
        )];
        let mut check = problem(Some("dead_code"), "never used", (2, 0), (2, 4));
        let mut clippy = check.clone();
        clippy.related = vec![place(1, "note: defined here")];
        check.related = Vec::new();

        absorb(&mut served, vec![check, clippy]);

        assert_eq!(served.len(), 2);
        assert_eq!(served[1].related.len(), 1);
    }
}
