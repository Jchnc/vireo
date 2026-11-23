//! Any line that starts with a place: `path:line:column: message`, or
//! `path:line: message`. The message may begin with a level such as
//! `error:` or `warning:`; without one the problem is an error.

use std::sync::LazyLock;

use regex::Regex;

use super::{Finding, LineMatcher, Severity};

/// The path must end in an extension, so that times and ratios such as
/// `12:30: started` are not read as places.
static LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<path>(?:[A-Za-z]:)?[^:\s][^:]*\.[A-Za-z0-9_+-]+):(?P<line>\d+):(?:(?P<column>\d+):)?\s*(?P<message>\S.*)$",
    )
    .expect("valid pattern")
});
static LEVEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?i)(?P<level>fatal error|error|warning|warn|note|info|hint)\s*:\s*(?P<message>.*)$",
    )
    .expect("valid pattern")
});

pub(super) struct Generic;

impl LineMatcher for Generic {
    fn line(&mut self, line: &str, out: &mut Vec<Finding>) {
        let Some(found) = LINE.captures(line) else {
            return;
        };
        let text = found["message"].trim_end();
        let (severity, message) = match LEVEL.captures(text) {
            Some(level) => (
                match level["level"].to_ascii_lowercase().as_str() {
                    "warning" | "warn" => Severity::Warning,
                    "note" | "info" | "hint" => Severity::Info,
                    _ => Severity::Error,
                },
                level.name("message").map_or("", |message| message.as_str()),
            ),
            None => (Severity::Error, text),
        };
        // `src/a.rs:1:2:` has no message: the column is not one.
        if message
            .trim_end_matches(':')
            .chars()
            .all(|c| c.is_ascii_digit())
        {
            return;
        }
        out.push(Finding {
            severity,
            message: message.to_owned(),
            ..Finding::at(
                &found["path"],
                &found["line"],
                found.name("column").map(|column| column.as_str()),
            )
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MatcherKind, find_all};
    use super::*;

    fn found(output: &str) -> Vec<Finding> {
        find_all(MatcherKind::Generic, output)
    }

    #[test]
    fn a_place_and_a_message_make_a_problem() {
        let found = found("src/main.rs:12:5: something is wrong\n");

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, "src/main.rs");
        assert_eq!((found[0].line, found[0].column), (12, 5));
        assert_eq!(found[0].severity, Severity::Error);
        assert_eq!(found[0].message, "something is wrong");
        assert_eq!(found[0].source, "");
    }

    #[test]
    fn the_column_is_optional() {
        let found = found("tests/test_a.py:30: AssertionError: 1 != 2\n");

        assert_eq!((found[0].line, found[0].column), (30, 1));
        assert_eq!(found[0].message, "AssertionError: 1 != 2");
    }

    #[test]
    fn a_level_in_the_message_sets_the_severity() {
        let found = found(
            "a.c:1:1: warning: careless\nb.c:2:2: Note: see here\nc.c:3:3: error: broken\nd.c:4:4: fatal error: gone\n",
        );

        let levels: Vec<_> = found.iter().map(|finding| finding.severity).collect();
        assert_eq!(
            levels,
            [
                Severity::Warning,
                Severity::Info,
                Severity::Error,
                Severity::Error
            ]
        );
        assert_eq!(found[0].message, "careless");
        assert_eq!(found[3].message, "gone");
    }

    #[test]
    fn windows_paths_are_places_too() {
        let found = found("C:\\work\\lib\\a.rb:7:3: undefined variable\n");

        assert_eq!(found[0].path, "C:\\work\\lib\\a.rb");
        assert_eq!((found[0].line, found[0].column), (7, 3));
    }

    #[test]
    fn lines_that_only_look_like_places_are_not() {
        let found = found(
            "started at 12:30: waiting\nhttp://localhost:3000/health: ok\nsrc/a.rs:1:2:\nsrc/a.rs:1:2:   \nno place here\n",
        );

        assert!(found.is_empty(), "{found:#?}");
    }
}
