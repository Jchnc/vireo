//! `gcc` and `clang`: `file:line:column: level: message`, with the column
//! missing in some messages and a `[-Wflag]` after warnings.

use std::sync::LazyLock;

use regex::Regex;

use super::{Finding, LineMatcher, Severity};

static LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<path>.+?):(?P<line>\d+):(?:(?P<column>\d+):)? (?P<level>fatal error|error|warning|note): (?P<message>.*?)(?: \[(?P<flag>-W[^\]]*)\])?$",
    )
    .expect("valid pattern")
});

pub(super) struct Gcc;

impl LineMatcher for Gcc {
    fn line(&mut self, line: &str, out: &mut Vec<Finding>) {
        let Some(found) = LINE.captures(line) else {
            return;
        };
        out.push(Finding {
            severity: match &found["level"] {
                "warning" => Severity::Warning,
                "note" => Severity::Info,
                _ => Severity::Error,
            },
            message: found["message"].to_owned(),
            code: found.name("flag").map(|flag| flag.as_str().to_owned()),
            source: "gcc",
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

    #[test]
    fn compiler_messages_become_problems() {
        let found = find_all(MatcherKind::Gcc, include_str!("../fixtures/gcc.txt"));

        let places: Vec<_> = found
            .iter()
            .map(|finding| {
                (
                    finding.path.as_str(),
                    finding.line,
                    finding.column,
                    finding.severity,
                )
            })
            .collect();
        assert_eq!(
            places,
            [
                ("lib.h", 10, 1, Severity::Error),
                ("main.c", 5, 9, Severity::Warning),
                ("main.c", 7, 5, Severity::Error),
                ("main.c", 7, 5, Severity::Info),
                ("main.c", 12, 1, Severity::Error),
            ]
        );
        assert_eq!(found[0].message, "unknown type name 'foo_t'");
        assert_eq!(found[1].message, "unused variable 'x'");
        assert_eq!(found[1].code.as_deref(), Some("-Wunused-variable"));
        assert_eq!(found[1].source, "gcc");
    }

    #[test]
    fn include_chains_and_make_noise_are_not_problems() {
        let found = find_all(
            MatcherKind::Gcc,
            "In file included from lib.h:3,\n                 from main.c:1:\nmake: *** [Makefile:4: main.o] Error 1\n",
        );

        assert_eq!(found, []);
    }

    #[test]
    fn windows_paths_keep_their_drive() {
        let found = find_all(
            MatcherKind::Gcc,
            "C:\\src\\main.c:3:9: error: expected ';' before 'return'\n",
        );

        assert_eq!(found[0].path, "C:\\src\\main.c");
        assert_eq!((found[0].line, found[0].column), (3, 9));
    }
}
