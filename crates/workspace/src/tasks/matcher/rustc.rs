//! `rustc` and `cargo` output, which clippy shares, and test panics.
//!
//! A diagnostic is a header, an arrow naming the place, and lines that draw
//! the code with carets under the span:
//!
//! ```text
//! error[E0308]: mismatched types
//!  --> src\main.rs:9:18
//!   |
//! 9 |     let n: u32 = "four";
//!   |            ---   ^^^^^^ expected `u32`, found `&str`
//! ```

use std::sync::LazyLock;

use regex::Regex;

use super::{Finding, LineMatcher, Related, Severity};

static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<level>error|warning|note|help)(?:\[(?P<code>[A-Za-z]+\d+)\])?: (?P<message>.+)$",
    )
    .expect("valid pattern")
});
static ARROW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*--> (?P<path>.+?):(?P<line>\d+):(?P<column>\d+)\s*$").expect("valid pattern")
});
/// A line of the gutter with marks in it, as opposed to one of source code,
/// which starts with its line number.
static MARKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s+\|.*?(?P<carets>\^+)(?: (?P<label>.*))?$").expect("valid pattern")
});
static LINT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*= note: `#\[(?:warn|deny|forbid|allow)\((?P<lint>[A-Za-z0-9_:]+)\)\]`")
        .expect("valid pattern")
});
static PANIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^thread '.*' (?:\(\d+\) )?panicked at (?P<path>.+?):(?P<line>\d+):(?P<column>\d+):$",
    )
    .expect("valid pattern")
});
/// The form older toolchains print, with the message on the same line.
static PANIC_OLD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^thread '.*' panicked at '(?P<message>.*)', (?P<path>.+?):(?P<line>\d+):(?P<column>\d+)$",
    )
    .expect("valid pattern")
});

struct Header {
    /// `error`, `warning`, `note` or `help`.
    level: String,
    severity: Severity,
    code: Option<String>,
    message: String,
}

#[derive(Default)]
pub(super) struct Rustc {
    /// A header whose arrow has not come yet.
    header: Option<Header>,
    /// A diagnostic, which lines to come may still add to. The notes that
    /// follow it are places it points at, not problems of their own.
    pending: Vec<Finding>,
    /// Whether the last arrow was a note's, so that its carets say nothing
    /// of the diagnostic.
    in_note: bool,
    /// Whether the carets of the last one's span were seen.
    measured: bool,
    /// A panic whose message is on the next line.
    panic: Option<Finding>,
    /// Whether diagnostics are left to someone else.
    panics_only: bool,
}

fn finding(path: &str, line: &str, column: &str) -> Finding {
    Finding {
        source: "cargo",
        ..Finding::at(path, line, Some(column))
    }
}

impl Rustc {
    /// A matcher that finds the panics of tests and nothing else.
    pub(super) fn panics_only() -> Self {
        Self {
            panics_only: true,
            ..Self::default()
        }
    }

    fn flush(&mut self, out: &mut Vec<Finding>) {
        out.append(&mut self.pending);
        self.measured = false;
        self.in_note = false;
    }

    /// The carets under the span tell how long it is and add what they say.
    fn measure(&mut self, carets: usize, label: &str) {
        self.measured = true;
        if self.in_note {
            return;
        }
        let Some(pending) = self.pending.last_mut() else {
            return;
        };
        pending.end_column = u32::try_from(carets)
            .ok()
            .and_then(|width| pending.column.checked_add(width));
        let label = label.trim();
        if !label.is_empty() && label != pending.message {
            pending.message.push('\n');
            pending.message.push_str(label);
        }
    }
}

impl LineMatcher for Rustc {
    fn line(&mut self, line: &str, out: &mut Vec<Finding>) {
        if let Some(mut panic) = self.panic.take() {
            line.trim().clone_into(&mut panic.message);
            out.push(panic);
            return;
        }
        if self.panics_only && !PANIC.is_match(line) && !PANIC_OLD.is_match(line) {
            return;
        }
        if let Some(found) = HEADER.captures(line) {
            let severity = match &found["level"] {
                "error" => Severity::Error,
                "warning" => Severity::Warning,
                _ => Severity::Info,
            };
            // Notes belong to the diagnostic before them.
            if severity != Severity::Info {
                self.flush(out);
            }
            self.header = Some(Header {
                level: found["level"].to_owned(),
                severity,
                code: found.name("code").map(|code| code.as_str().to_owned()),
                message: found["message"].to_owned(),
            });
            return;
        }
        if let Some(found) = ARROW.captures(line) {
            if let Some(header) = self.header.take() {
                let place = finding(&found["path"], &found["line"], &found["column"]);
                // A note or help is a place its diagnostic points at, as in
                // cargo's JSON, not a problem of its own.
                self.in_note = header.severity == Severity::Info && !self.pending.is_empty();
                if let (true, Some(parent)) = (self.in_note, self.pending.first_mut()) {
                    parent.related.push(Related {
                        path: place.path,
                        line: place.line,
                        column: place.column,
                        message: format!("{}: {}", header.level, header.message),
                    });
                } else {
                    self.pending.push(Finding {
                        severity: header.severity,
                        code: header.code,
                        message: header.message,
                        ..place
                    });
                }
                self.measured = false;
            }
            return;
        }
        if let Some(found) = PANIC.captures(line) {
            self.flush(out);
            self.panic = Some(finding(&found["path"], &found["line"], &found["column"]));
        } else if let Some(found) = PANIC_OLD.captures(line) {
            self.flush(out);
            out.push(Finding {
                message: found["message"].to_owned(),
                ..finding(&found["path"], &found["line"], &found["column"])
            });
        } else if !self.pending.is_empty() {
            if let (false, Some(found)) = (self.measured, MARKS.captures(line)) {
                self.measure(
                    found["carets"].len(),
                    found.name("label").map_or("", |label| label.as_str()),
                );
            } else if let Some(found) = LINT.captures(line)
                && let Some(first) = self.pending.first_mut()
            {
                // The lint is the code of the diagnostic, not of its notes.
                first.code.get_or_insert_with(|| found["lint"].to_owned());
            }
        }
        self.header = None;
        if line.trim().is_empty() {
            self.flush(out);
        }
    }

    fn finish(&mut self, out: &mut Vec<Finding>) {
        self.flush(out);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MatcherKind, find_all};
    use super::*;

    fn found(output: &str) -> Vec<Finding> {
        find_all(MatcherKind::Rustc, output)
    }

    #[test]
    fn a_failed_build_gives_each_error_and_warning_with_its_span() {
        let found = found(include_str!("../fixtures/cargo_build_plain.txt"));

        assert_eq!(found.len(), 3, "{found:#?}");
        let warning = &found[0];
        assert_eq!(warning.path, r"src\main.rs");
        assert_eq!((warning.line, warning.column), (1, 5));
        assert_eq!(warning.end_column, Some(30));
        assert_eq!(warning.severity, Severity::Warning);
        assert_eq!(
            warning.headline(),
            "unused import: `std::collections::HashMap`"
        );
        assert_eq!(warning.code.as_deref(), Some("unused_imports"));
        assert_eq!(warning.source, "cargo");

        let mismatch = &found[1];
        assert_eq!((mismatch.line, mismatch.column), (9, 18));
        assert_eq!(mismatch.end_column, Some(24));
        assert_eq!(mismatch.severity, Severity::Error);
        assert_eq!(mismatch.code.as_deref(), Some("E0308"));
        assert_eq!(
            mismatch.message,
            "mismatched types\nexpected `u32`, found `&str`"
        );

        let missing = &found[2];
        assert_eq!((missing.line, missing.column), (11, 17));
        assert_eq!(missing.end_column, Some(33));
        assert_eq!(missing.code.as_deref(), Some("E0425"));
    }

    #[test]
    fn a_matcher_for_panics_leaves_the_diagnostics_alone() {
        let panics = find_all(
            MatcherKind::RustcPanics,
            include_str!("../fixtures/cargo_test_plain.txt"),
        );
        let places: Vec<_> = panics
            .iter()
            .map(|panic| (panic.line, panic.column))
            .collect();
        assert_eq!(places, [(23, 9)], "{panics:#?}");

        let build = find_all(
            MatcherKind::RustcPanics,
            include_str!("../fixtures/cargo_build_plain.txt"),
        );
        assert_eq!(build, []);
    }

    #[test]
    fn colored_output_reads_the_same() {
        let plain = found(include_str!("../fixtures/cargo_build_plain.txt"));
        let colored = found(include_str!("../fixtures/cargo_build_color.txt"));

        assert_eq!(plain, colored);
    }

    #[test]
    fn clippy_notes_are_places_of_their_diagnostic_and_the_lint_is_its_code() {
        let found = found(include_str!("../fixtures/cargo_clippy_plain.txt"));

        let places: Vec<_> = found
            .iter()
            .map(|finding| (finding.line, finding.column, finding.severity))
            .collect();
        // The note "same as this" is not a problem of its own.
        assert_eq!(
            places,
            [
                (6, 13, Severity::Warning),
                (11, 14, Severity::Warning),
                (10, 17, Severity::Warning),
            ]
        );
        assert_eq!(found[0].headline(), "this `if` has identical blocks");
        assert_eq!(found[0].code.as_deref(), Some("clippy::if_same_then_else"));
        let notes: Vec<_> = found[0]
            .related
            .iter()
            .map(|place| (place.line, place.column, place.message.as_str()))
            .collect();
        assert_eq!(notes, [(6, 28, "note: same as this")]);
        // Its carets measure the note's span, not the diagnostic's.
        assert_eq!(found[0].end_column, Some(22));
        assert_eq!(
            found[1].code.as_deref(),
            Some("clippy::needless_range_loop")
        );
        assert_eq!(found[2].code.as_deref(), Some("clippy::useless_vec"));
        // The label of the carets, which clippy fills with a suggestion.
        assert!(found[2].message.contains("you can use an array directly"));
    }

    #[test]
    fn a_note_with_no_diagnostic_before_it_stays_a_finding() {
        let found = found("note: defined here\n --> src/lib.rs:3:1\n");

        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].severity, Severity::Info);
    }

    #[test]
    fn a_note_of_the_next_diagnostic_does_not_join_the_one_before() {
        let output = "warning: first\n --> a.rs:1:1\n\nwarning: second\n --> a.rs:5:1\n\
                      note: because\n --> a.rs:7:1\n";

        let found = found(output);

        assert_eq!(found.len(), 2, "{found:#?}");
        assert_eq!(found[0].related, []);
        assert_eq!(found[1].related.len(), 1);
        assert_eq!(found[1].related[0].message, "note: because");
    }

    #[test]
    fn a_test_panic_is_an_error_at_the_assertion() {
        let found = found(include_str!("../fixtures/cargo_test_plain.txt"));

        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].path, r"src\main.rs");
        assert_eq!((found[0].line, found[0].column), (23, 9));
        assert_eq!(found[0].severity, Severity::Error);
        assert_eq!(found[0].message, "assertion `left == right` failed");
    }

    #[test]
    fn the_older_panic_form_has_its_message_on_the_line() {
        let found = found("thread 'main' panicked at 'index out of bounds', src/lib.rs:7:13\n");

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].message, "index out of bounds");
        assert_eq!((found[0].line, found[0].column), (7, 13));
    }

    #[test]
    fn summaries_without_a_place_are_not_problems() {
        let output = "warning: `fx` (bin \"fx\") generated 1 warning\n\
                      error: could not compile `fx` (bin \"fx\") due to 2 previous errors\n\
                      note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n";

        assert_eq!(found(output), []);
    }

    #[test]
    fn a_diagnostic_cut_short_is_still_reported_at_the_end() {
        let found = found("error[E0432]: unresolved import `foo`\n --> src/lib.rs:2:5\n");

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].end_column, None);
        assert_eq!(found[0].headline(), "unresolved import `foo`");
    }

    #[test]
    fn windows_drive_paths_keep_their_colon() {
        let found = found("error: bad\n --> C:\\proj\\src\\lib.rs:2:5\n");

        assert_eq!(found[0].path, "C:\\proj\\src\\lib.rs");
        assert_eq!((found[0].line, found[0].column), (2, 5));
    }

    #[test]
    fn source_lines_with_carets_are_not_spans() {
        let output = "warning: unused\n --> a.rs:1:1\n  |\n1 | let x = a ^^ b;\n  | ^^^\n";

        let found = found(output);

        assert_eq!(found[0].end_column, Some(4));
    }
}
