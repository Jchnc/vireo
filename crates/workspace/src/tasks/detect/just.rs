//! The recipes of a justfile that can run as they are.

use std::sync::LazyLock;

use regex::Regex;

use super::super::{MatcherKind, Source, Task};
use super::{Folder, read_first, task};

const FILES: [&str; 3] = ["justfile", "Justfile", ".justfile"];

/// A quoted default, which may hold spaces that do not separate parameters.
static QUOTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""[^"]*"|'[^']*'"#).expect("valid pattern"));

/// A recipe: its name, its parameters, and a colon that does not start `:=`.
/// Parameters may have defaults, which can hold spaces in quotes.
static RECIPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^@?(?P<name>[A-Za-z][A-Za-z0-9_-]*)(?P<params>(?:[ \t]+[^:=\s][^:]*?)?)[ \t]*:(?:[^=]|$)",
    )
    .expect("valid pattern")
});

/// The tasks of the justfile in `root`, if it has one.
pub(super) fn detect(folder: &dyn Folder) -> Vec<Task> {
    read_first(folder, &FILES).map_or_else(Vec::new, |text| tasks(&text))
}

/// Whether a parameter must be given: it has no default and is not a
/// variadic that may be empty.
fn required(param: &str) -> bool {
    !param.contains('=') && !param.starts_with('*') && !param.starts_with('?')
}

/// A task for each recipe that is public and needs no arguments.
pub(super) fn tasks(justfile: &str) -> Vec<Task> {
    let mut tasks: Vec<Task> = Vec::new();
    let mut private = false;
    for line in justfile.lines() {
        let trimmed = line.trim();
        // An attribute applies to the recipe that follows it.
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            private |= trimmed.contains("private");
            continue;
        }
        let Some(recipe) = RECIPE.captures(line) else {
            if !trimmed.starts_with('#') && !trimmed.is_empty() {
                private = false;
            }
            continue;
        };
        let name = &recipe["name"];
        let skip = private
            || QUOTED
                .replace_all(&recipe["params"], "_")
                .split_whitespace()
                .any(required)
            || tasks.iter().any(|task| task.name == name);
        private = false;
        if !skip {
            tasks.push(task(Source::Just, name, "just", &[name], MatcherKind::Auto));
        }
    }
    tasks
}

#[cfg(test)]
mod tests {
    use super::super::super::Group;
    use super::super::Local;
    use super::*;

    const JUSTFILE: &str = "\
set shell := [\"bash\", \"-cu\"]
version := \"1.0\"
export RUST_LOG := \"debug\"
alias b := build

# Compile everything
build:
    cargo build

test: build
    cargo test

[private]
helper:
    echo

_hidden:
    echo

deploy target:
    ./deploy {{target}}

serve port=\"8080\" *flags:
    ./serve {{port}} {{flags}}

@quiet:
    echo hi

fmt:
    cargo fmt
";

    fn names(justfile: &str) -> Vec<String> {
        tasks(justfile)
            .iter()
            .map(|task| task.name.clone())
            .collect()
    }

    #[test]
    fn plain_recipes_are_listed_in_file_order() {
        assert_eq!(names(JUSTFILE), ["build", "test", "serve", "quiet", "fmt"]);
    }

    #[test]
    fn settings_assignments_aliases_private_and_parameterized_recipes_are_left_out() {
        let found = names(JUSTFILE);

        for not in [
            "set", "version", "export", "alias", "helper", "_hidden", "deploy",
        ] {
            assert!(!found.contains(&not.to_owned()), "{not} in {found:?}");
        }
    }

    #[test]
    fn optional_parameters_do_not_stop_a_recipe_from_running() {
        assert_eq!(
            names("a x=\"1\":\n    echo\nb *rest:\n    echo\nc +rest:\n    echo\n"),
            ["a", "b"]
        );
    }

    #[test]
    fn a_recipe_runs_through_just_and_conventional_names_are_grouped() {
        let tasks = tasks(JUSTFILE);

        assert_eq!(tasks[0].command, "just");
        assert_eq!(tasks[0].args, ["build"]);
        assert_eq!(tasks[0].label(), "just: build");
        assert_eq!(
            (tasks[0].group, tasks[0].default),
            (Some(Group::Build), true)
        );
        assert_eq!(
            (tasks[1].group, tasks[1].default),
            (Some(Group::Test), true)
        );
        assert_eq!(tasks[4].group, None);
    }

    #[test]
    fn dependencies_after_the_colon_are_ignored() {
        assert_eq!(names("ci: lint test build\n    echo\n"), ["ci"]);
    }

    #[test]
    fn detection_reads_whichever_file_name_is_used() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join(".justfile"), "fmt:\n    echo\n").expect("write");

        assert_eq!(detect(&Local(dir.path())).len(), 1);
        assert_eq!(detect(&Local(&dir.path().join("missing"))), []);
    }
}
