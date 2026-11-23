//! `ESLint`'s stylish format, which names a file and lists its problems
//! under it, and its unix format, which has one line for each:
//!
//! ```text
//! /proj/src/index.js
//!   3:7  error  'unused' is assigned a value but never used  no-unused-vars
//!
//! /proj/src/index.js:3:7: 'unused' is assigned a value but never used. [Error/no-unused-vars]
//! ```

use std::sync::LazyLock;

use regex::Regex;

use super::{Finding, LineMatcher, Severity};

static STYLISH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s+(?P<line>\d+):(?P<column>\d+)\s+(?P<level>error|warning)\s+(?P<rest>.+?)\s*$")
        .expect("valid pattern")
});
/// The message and, after two spaces or more, the name of the rule.
static RULE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<message>.*?)(?:\s{2,}(?P<rule>[@\w/.-]+))?$").expect("valid pattern")
});
static UNIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<path>.+?):(?P<line>\d+):(?P<column>\d+): (?P<message>.*) \[(?P<level>Error|Warning)(?:/(?P<rule>[^\]]+))?\]$",
    )
    .expect("valid pattern")
});

#[derive(Default)]
pub(super) struct Eslint {
    /// The file the problems being read belong to.
    file: Option<String>,
}

fn severity(level: &str) -> Severity {
    if level.eq_ignore_ascii_case("error") {
        Severity::Error
    } else {
        Severity::Warning
    }
}

impl LineMatcher for Eslint {
    fn line(&mut self, line: &str, out: &mut Vec<Finding>) {
        if let Some(found) = UNIX.captures(line) {
            out.push(Finding {
                severity: severity(&found["level"]),
                message: found["message"].to_owned(),
                code: found.name("rule").map(|rule| rule.as_str().to_owned()),
                source: "eslint",
                ..Finding::at(&found["path"], &found["line"], Some(&found["column"]))
            });
        } else if let Some(found) = STYLISH.captures(line) {
            let Some(file) = &self.file else {
                return;
            };
            let rest = RULE.captures(&found["rest"]);
            out.push(Finding {
                severity: severity(&found["level"]),
                message: rest.as_ref().map_or_else(
                    || found["rest"].to_owned(),
                    |rest| rest["message"].to_owned(),
                ),
                code: rest
                    .as_ref()
                    .and_then(|rest| rest.name("rule"))
                    .map(|rule| rule.as_str().to_owned()),
                source: "eslint",
                ..Finding::at(file, &found["line"], Some(&found["column"]))
            });
        } else if line.trim().is_empty() {
            self.file = None;
        } else if !line.starts_with([' ', '\t']) {
            self.file = Some(line.trim().to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MatcherKind, find_all};
    use super::*;

    #[test]
    fn stylish_output_puts_each_problem_under_its_file() {
        let found = find_all(
            MatcherKind::Eslint,
            include_str!("../fixtures/eslint_stylish.txt"),
        );

        assert_eq!(found.len(), 4, "{found:#?}");
        assert_eq!(found[0].path, r"C:\proj\src\index.js");
        assert_eq!((found[0].line, found[0].column), (3, 7));
        assert_eq!(found[0].severity, Severity::Error);
        assert_eq!(
            found[0].message,
            "'unused' is assigned a value but never used"
        );
        assert_eq!(found[0].code.as_deref(), Some("no-unused-vars"));
        assert_eq!(found[1].severity, Severity::Warning);
        assert_eq!(found[1].code.as_deref(), Some("no-console"));
        // A parsing error has no rule.
        assert_eq!(found[2].message, "Parsing error: Unexpected token }");
        assert_eq!(found[2].code, None);
        assert_eq!(found[3].path, r"C:\proj\src\util\format.js");
        assert_eq!(found[3].code.as_deref(), Some("strict"));
        assert_eq!(found[3].source, "eslint");
    }

    #[test]
    fn unix_output_has_everything_on_one_line() {
        let found = find_all(
            MatcherKind::Eslint,
            include_str!("../fixtures/eslint_unix.txt"),
        );

        assert_eq!(found.len(), 3, "{found:#?}");
        assert_eq!(found[0].path, "/home/dev/proj/src/index.js");
        assert_eq!(
            found[0].message,
            "'unused' is assigned a value but never used."
        );
        assert_eq!(found[0].code.as_deref(), Some("no-unused-vars"));
        assert_eq!(found[1].severity, Severity::Warning);
        assert_eq!(found[2].code, None);
    }

    #[test]
    fn problem_lines_after_a_blank_line_have_no_file() {
        let found = find_all(MatcherKind::Eslint, "\n  3:7  error  Bad  rule\n");

        assert_eq!(found, []);
    }
}
