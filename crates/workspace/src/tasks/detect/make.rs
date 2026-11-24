//! The targets of a Makefile.

use std::sync::LazyLock;

use regex::Regex;

use super::super::{Group, MatcherKind, Source, Task};
use super::{Folder, promote, read_first, task};

const FILES: [&str; 3] = ["Makefile", "makefile", "GNUmakefile"];

/// A rule: target names at the start of a line, then a colon that does not
/// start an assignment (`:=`, `::=`).
static RULE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<names>[A-Za-z0-9_.][^:=\s#$%]*(?:[ \t]+[A-Za-z0-9_.][^:=\s#$%]*)*)[ \t]*:{1,2}(?:[^=:]|$)")
        .expect("valid pattern")
});

/// The tasks of the Makefile in `root`, if it has one.
pub(super) fn detect(folder: &dyn Folder) -> Vec<Task> {
    read_first(folder, &FILES).map_or_else(Vec::new, |text| tasks(&text))
}

/// A task for each target that is a name: not a pattern, not special.
pub(super) fn tasks(makefile: &str) -> Vec<Task> {
    let mut names: Vec<String> = Vec::new();
    for line in makefile.lines() {
        let Some(rule) = RULE.captures(line) else {
            continue;
        };
        for name in rule["names"].split_whitespace() {
            if !name.starts_with('.') && !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
        }
    }
    let mut tasks: Vec<Task> = names
        .into_iter()
        .map(|name| task(Source::Make, &name, "make", &[&name], MatcherKind::Auto))
        .collect();
    promote(&mut tasks, "all", Group::Build);
    promote(&mut tasks, "check", Group::Test);
    tasks
}

#[cfg(test)]
mod tests {
    use super::super::Local;
    use super::*;

    const MAKEFILE: &str = "\
# Build everything
CC := gcc
CFLAGS = -Wall
.PHONY: all build test clean

all: build

build: main.o util.o
\t$(CC) -o app main.o util.o

%.o: %.c
\t$(CC) $(CFLAGS) -c $< -o $@

test: build
\t./app --self-test

clean:
\trm -f *.o app

lint format: ; echo $@
ifeq ($(OS),Windows_NT)
endif
";

    fn names(makefile: &str) -> Vec<String> {
        tasks(makefile)
            .iter()
            .map(|task| task.name.clone())
            .collect()
    }

    #[test]
    fn targets_are_listed_once_in_file_order() {
        assert_eq!(
            names(MAKEFILE),
            ["all", "build", "test", "clean", "lint", "format"]
        );
    }

    #[test]
    fn assignments_patterns_special_targets_and_recipes_are_not_targets() {
        let found = names(MAKEFILE);

        for not in ["CC", "CFLAGS", ".PHONY", "%.o", "$(CC)", "ifeq"] {
            assert!(!found.contains(&not.to_owned()), "{not} in {found:?}");
        }
    }

    #[test]
    fn a_target_runs_through_make() {
        let tasks = tasks("lint:\n\techo\n");

        assert_eq!(tasks[0].command, "make");
        assert_eq!(tasks[0].args, ["lint"]);
        assert_eq!(tasks[0].label(), "make: lint");
    }

    #[test]
    fn build_and_test_lead_the_groups_and_all_and_check_stand_in() {
        let tasks = tasks(MAKEFILE);

        let default = |group| {
            tasks
                .iter()
                .find(|task| task.group == Some(group) && task.default)
                .map(|task| task.name.as_str())
        };
        assert_eq!(default(Group::Build), Some("build"));
        assert_eq!(default(Group::Test), Some("test"));

        let fallback = super::tasks("all:\n\techo\ncheck:\n\techo\n");
        assert_eq!(fallback[0].group, Some(Group::Build));
        assert!(fallback[0].default);
        assert_eq!(fallback[1].group, Some(Group::Test));
        assert!(fallback[1].default);
    }

    #[test]
    fn a_double_colon_rule_is_a_target_and_an_assignment_is_not() {
        assert_eq!(
            names("docs::\n\techo\nVERSION := 1\nOTHER ::= 2\n"),
            ["docs"]
        );
    }

    #[test]
    fn detection_reads_whichever_file_name_is_used() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("GNUmakefile"), "all:\n\techo\n").expect("write");

        assert_eq!(detect(&Local(dir.path())).len(), 1);
        assert_eq!(detect(&Local(&dir.path().join("missing"))), []);
    }
}
