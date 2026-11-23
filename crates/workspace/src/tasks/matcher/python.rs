//! Python tracebacks and syntax errors. The problem is the exception, put
//! at the frame it came from: the last one, where the program stopped.
//!
//! ```text
//! Traceback (most recent call last):
//!   File "app.py", line 8, in <module>
//!     main()
//! ValueError: bad input
//! ```

use std::sync::LazyLock;

use regex::Regex;

use super::{Finding, LineMatcher};

static FRAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*File "(?P<path>.+)", line (?P<line>\d+)(?:, in .+)?$"#)
        .expect("valid pattern")
});

#[derive(Default)]
pub(super) struct Python {
    /// The last frame seen since the traceback began.
    frame: Option<(String, String)>,
}

impl LineMatcher for Python {
    fn line(&mut self, line: &str, out: &mut Vec<Finding>) {
        if let Some(found) = FRAME.captures(line) {
            // `<stdin>` and `<string>` are no files.
            self.frame = (!found["path"].starts_with('<'))
                .then(|| (found["path"].to_owned(), found["line"].to_owned()));
            return;
        }
        if line.starts_with([' ', '\t']) || line.trim().is_empty() {
            // The source of the frame and the carets under it.
            return;
        }
        let Some((path, number)) = self.frame.take() else {
            return;
        };
        // The line after the frames names the exception; the heading of the
        // traceback comes before them.
        out.push(Finding {
            message: line.trim().to_owned(),
            source: "python",
            ..Finding::at(&path, &number, None)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MatcherKind, find_all};

    #[test]
    fn a_traceback_is_one_problem_at_its_last_frame() {
        let found = find_all(
            MatcherKind::Python,
            include_str!("../fixtures/python_trace.txt"),
        );

        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].path, r"C:\proj\helper.py");
        assert_eq!((found[0].line, found[0].column), (2, 1));
        assert_eq!(found[0].message, "ValueError: bad input");
        assert_eq!(found[0].source, "python");
    }

    #[test]
    fn a_syntax_error_is_at_its_line() {
        let found = find_all(
            MatcherKind::Python,
            include_str!("../fixtures/python_syntax.txt"),
        );

        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].path, r"C:\proj\broken.py");
        assert_eq!(found[0].line, 4);
        assert!(
            found[0]
                .message
                .starts_with("SyntaxError: Missing parentheses")
        );
    }

    #[test]
    fn frames_in_no_file_are_skipped() {
        let found = find_all(
            MatcherKind::Python,
            "Traceback (most recent call last):\n  File \"<stdin>\", line 1, in <module>\nNameError: name 'x' is not defined\n",
        );

        assert_eq!(found, []);
    }

    #[test]
    fn two_tracebacks_are_two_problems() {
        let text = format!(
            "{}{}",
            include_str!("../fixtures/python_trace.txt"),
            include_str!("../fixtures/python_trace.txt")
        );

        assert_eq!(find_all(MatcherKind::Python, &text).len(), 2);
    }
}
