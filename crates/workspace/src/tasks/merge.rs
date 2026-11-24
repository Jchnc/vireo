//! Problems that a language server and a task both report.
//!
//! `rust-analyzer` runs `cargo check` itself, so while it is running, what a
//! cargo task finds is mostly what it already shows. The server's problems
//! are the live ones for files that are open, so a task's problem that the
//! server reports too is left out; what only the task knows stays.

use crate::problems_panel::Problem;

/// Whether `problem`, which a task reported, is one of `served`, which a
/// language server reported for the same file.
pub(crate) fn is_served(problem: &Problem, served: &[Problem]) -> bool {
    served.iter().any(|other| same_problem(problem, other))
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
    use vireo_lsp::PositionEncoding;
    use vireo_lsp::lsp_types::{Position, Range};

    use super::*;
    use crate::problems_panel::Level;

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
}
