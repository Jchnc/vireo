//! The TypeScript compiler, in its plain and its pretty form:
//!
//! ```text
//! src/index.ts(12,5): error TS2322: Type 'string' is not assignable to type 'number'.
//! src/index.ts:12:5 - error TS2322: Type 'string' is not assignable to type 'number'.
//! ```
//!
//! The plain form explains a problem on indented lines that follow it.

use std::sync::LazyLock;

use regex::Regex;

use super::{Finding, LineMatcher, Severity};

static PLAIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<path>.+?)\((?P<line>\d+),(?P<column>\d+)\): (?P<level>error|warning|info) (?P<code>TS\d+): (?P<message>.*)$",
    )
    .expect("valid pattern")
});
static PRETTY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<path>.+?):(?P<line>\d+):(?P<column>\d+) - (?P<level>error|warning|message) (?P<code>TS\d+): (?P<message>.*)$",
    )
    .expect("valid pattern")
});

#[derive(Default)]
pub(super) struct Tsc {
    pending: Option<Finding>,
}

impl LineMatcher for Tsc {
    fn line(&mut self, line: &str, out: &mut Vec<Finding>) {
        if let Some(found) = PLAIN.captures(line).or_else(|| PRETTY.captures(line)) {
            out.extend(self.pending.take());
            self.pending = Some(Finding {
                severity: match &found["level"] {
                    "error" => Severity::Error,
                    "warning" => Severity::Warning,
                    _ => Severity::Info,
                },
                message: found["message"].to_owned(),
                code: Some(found["code"].to_owned()),
                source: "tsc",
                ..Finding::at(&found["path"], &found["line"], Some(&found["column"]))
            });
            return;
        }
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        let detail = line.trim();
        if line.starts_with("  ") && !detail.is_empty() && !detail.starts_with('~') {
            pending.message.push('\n');
            pending.message.push_str(detail);
        } else {
            out.extend(self.pending.take());
        }
    }

    fn finish(&mut self, out: &mut Vec<Finding>) {
        out.extend(self.pending.take());
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MatcherKind, ProblemMatcher, find_all};
    use super::*;

    #[test]
    fn plain_output_gives_each_problem_with_its_explanation() {
        let found = find_all(MatcherKind::Tsc, include_str!("../fixtures/tsc_plain.txt"));

        assert_eq!(found.len(), 4, "{found:#?}");
        assert_eq!(found[0].path, "src/index.ts");
        assert_eq!((found[0].line, found[0].column), (12, 5));
        assert_eq!(found[0].severity, Severity::Error);
        assert_eq!(found[0].code.as_deref(), Some("TS2322"));
        assert_eq!(
            found[0].message,
            "Type 'string' is not assignable to type 'number'."
        );
        assert_eq!(found[1].path, "src/util/format.ts");
        assert_eq!((found[1].line, found[1].column), (3, 10));
        assert_eq!(
            found[2].message,
            "Argument of type '{ id: number; }' is not assignable to parameter of type 'User'.\n\
             Property 'name' is missing in type '{ id: number; }' but required in type 'User'."
        );
        assert_eq!(found[3].severity, Severity::Warning);
        assert_eq!(found[3].source, "tsc");
    }

    #[test]
    fn pretty_output_is_read_and_its_snippets_are_not_explanations() {
        let found = find_all(MatcherKind::Tsc, include_str!("../fixtures/tsc_pretty.txt"));

        assert_eq!(found.len(), 2, "{found:#?}");
        assert_eq!(found[0].path, "src/index.ts");
        assert_eq!((found[0].line, found[0].column), (12, 5));
        assert_eq!(
            found[0].message,
            "Type 'string' is not assignable to type 'number'."
        );
        assert_eq!(found[1].message, "Cannot find name 'fob'.");
    }

    #[test]
    fn the_pretty_form_with_colors_reads_the_same() {
        let mut matcher = ProblemMatcher::new(MatcherKind::Tsc);
        let line = "\u{1b}[96msrc/index.ts\u{1b}[0m:\u{1b}[93m12\u{1b}[0m:\u{1b}[93m5\u{1b}[0m - \
                    \u{1b}[91merror\u{1b}[0m\u{1b}[90m TS2322: \u{1b}[0mType 'string' is bad.";

        let mut found = matcher.feed(line);
        found.extend(matcher.finish());

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, "src/index.ts");
        assert_eq!(found[0].message, "Type 'string' is bad.");
    }

    #[test]
    fn a_problem_is_complete_when_the_next_line_is_not_indented() {
        let mut matcher = ProblemMatcher::new(MatcherKind::Tsc);

        assert_eq!(matcher.feed("a.ts(1,1): error TS1: first"), []);
        assert_eq!(matcher.feed("  more"), []);
        let found = matcher.feed("Found 1 error.");

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].message, "first\nmore");
    }
}
