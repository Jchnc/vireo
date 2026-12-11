//! The project's own tasks, read from `.vireo/tasks.json`.
//!
//! The file is JSON that may hold comments and trailing commas:
//!
//! ```json
//! {
//!     "tasks": [
//!         {
//!             "name": "Serve docs",
//!             "command": "mdbook",
//!             "args": ["serve", "--port", "3001"],
//!             "cwd": "docs",
//!             "env": { "RUST_LOG": "debug" },
//!             "group": "build",
//!             "default": true,
//!             "problem_matcher": "auto"
//!         }
//!     ]
//! }
//! ```

use std::collections::{BTreeMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{Group, MatcherKind, Source, Task};
use crate::config_problems::{Located, Problem, entries_in, read_entry};
use crate::json_tree::Node;
use crate::roots::lexical;
use crate::suggest;

/// The folder in the project that holds Vireo's own files.
pub(crate) const DIR: &str = ".vireo";
/// Name of the file in it.
pub(crate) const FILE: &str = "tasks.json";

/// What a new file holds: the format, and an entry to start from.
pub(crate) const TEMPLATE: &str = "\
// Tasks of this project. \"Tasks: Run Task…\" lists them beside the ones found in
// Cargo.toml, package.json, Makefile and justfile.
//
// Each task has:
//   name             what the list shows; required, and different for each task
//   command          the program, or a whole command line for the shell; required
//   args             words added after the command, quoted for the shell
//   cwd              the folder to run in, from the project's and inside it; the project's by
//                    default
//   env              environment variables, as { \"NAME\": \"value\" }
//   group            \"build\" or \"test\"
//   default          true to make it the task its group runs without asking:
//                    Ctrl+Shift+B runs the default build task
//   problem_matcher  how the output is read for errors and warnings: rustc, cargo,
//                    tsc, eslint, gcc, python, generic, auto (the default) or none
// ${workspaceFolder} stands for the project's folder in command, args, cwd and env.
{
    \"tasks\": [
        // {
        //     \"name\": \"Serve docs\",
        //     \"command\": \"mdbook\",
        //     \"args\": [\"serve\", \"--port\", \"3001\"],
        //     \"cwd\": \"docs\",
        //     \"group\": \"build\",
        //     \"default\": true
        // }
    ]
}
";

/// Writes [`TEMPLATE`] to `path`, with its folder, unless the file is
/// there already.
pub(crate) fn create_starter(path: &Path) -> std::io::Result<()> {
    create_with(path, TEMPLATE)
}

/// Writes `text` to `path`, with its folder, unless the file is there already. A link that leads
/// nowhere is not followed: a project could name any place that way, and the file is made only
/// where nothing is yet.
pub(crate) fn create_with(path: &Path, text: &str) -> std::io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists && path.exists() => {
            return Ok(());
        }
        Err(err) => return Err(err),
    };
    file.write_all(text.as_bytes())
}

/// Like [`create_starter`] for a file of another machine, which `fs` reaches.
pub(crate) async fn create_starter_on(fs: &dyn vireo_fs::Fs, path: &Path) -> std::io::Result<()> {
    if fs.metadata(path).await.is_ok() {
        return Ok(());
    }
    if let Some(folder) = path.parent() {
        fs.create_dir(folder).await?;
    }
    fs.write(path, TEMPLATE.as_bytes().to_vec()).await
}

/// The tasks of a file and what was wrong with the entries left out.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Parsed {
    pub tasks: Vec<Task>,
    /// One for each entry left out, and one for a file that cannot be read.
    pub problems: Vec<Problem>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    default: bool,
    #[serde(default, alias = "problemMatcher")]
    problem_matcher: Option<String>,
}

/// Reads the file, which may have comments, trailing commas and a byte order
/// mark. `root` is the project's folder, which relative folders are taken
/// from. Each mistake says where it is in `text`.
pub(crate) fn parse(text: &str, root: &Path) -> Parsed {
    let found = entries_in(text, "tasks", "tasks");
    let mut parsed = Parsed {
        tasks: Vec::new(),
        problems: found.problems,
    };
    let mut names = HashSet::new();
    for node in &found.items {
        match entry(&found.clean, node, root) {
            Ok(task) if names.insert(task.name.clone()) => parsed.tasks.push(task),
            Ok(task) => {
                let message = format!("another task is named \"{}\"", task.name);
                parsed
                    .problems
                    .push(Located::new(node.place("name"), message).warning(text));
            }
            Err(mistake) => parsed.problems.push(mistake.warning(text)),
        }
    }
    parsed
}

fn entry(clean: &str, node: &Node, root: &Path) -> Result<Task, Located> {
    let raw: Entry = read_entry(clean, node)?;
    let wrong = |field: &str, message: String| Located::new(node.place(field), message);
    if raw.name.trim().is_empty() {
        return Err(wrong("name", "the name is empty".to_owned()));
    }
    if raw.command.trim().is_empty() {
        return Err(wrong("command", "the command is empty".to_owned()));
    }
    let group = match raw.group.as_deref() {
        None => None,
        Some("build") => Some(Group::Build),
        Some("test") => Some(Group::Test),
        Some(other) => {
            return Err(wrong(
                "group",
                format!("the group \"{other}\" is not \"build\" or \"test\""),
            ));
        }
    };
    let matcher = match raw.problem_matcher.as_deref() {
        None => MatcherKind::Auto,
        Some(name) => MatcherKind::from_name(name).ok_or_else(|| {
            let message = match suggest::closest(name, MatcherKind::NAMES.split(", ")) {
                Some(near) => {
                    format!(
                        "the problem matcher \"{name}\" is not known (did you mean \"{near}\"?)"
                    )
                }
                None => format!(
                    "the problem matcher \"{name}\" is not one of {}",
                    MatcherKind::NAMES
                ),
            };
            Located::new(
                node.place_of(&["problem_matcher", "problemMatcher"]),
                message,
            )
        })?,
    };
    let folder = root.to_string_lossy();
    let expand = |text: &str| text.replace("${workspaceFolder}", &folder);
    let cwd = match raw.cwd.as_deref().filter(|cwd| !cwd.trim().is_empty()) {
        Some(cwd) => Some(inside(root, &expand(cwd)).ok_or_else(|| {
            wrong(
                "cwd",
                format!("the folder \"{cwd}\" is not inside the project"),
            )
        })?),
        None => None,
    };
    Ok(Task {
        source: Source::Project,
        name: raw.name.trim().to_owned(),
        command: expand(&raw.command),
        args: raw.args.iter().map(|arg| expand(arg)).collect(),
        cwd,
        env: raw
            .env
            .into_iter()
            .map(|(name, value)| (name, expand(&value)))
            .collect(),
        group,
        default: raw.default && group.is_some(),
        matcher,
        scope: None,
    })
}

/// The folder `folder` names, taken from `root` when it is relative and written without its `.`
/// and `..` parts; `None` when it is not inside `root`. A task runs in this folder, and which
/// folder it is, what that is trusted for and which machine it is on all follow from where it
/// is, so a file of the project cannot send a task outside the project.
pub(crate) fn inside(root: &Path, folder: &str) -> Option<PathBuf> {
    let root = lexical(root);
    let folder = lexical(&root.join(folder));
    folder.starts_with(&root).then_some(folder)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::config_problems::Severity;

    fn root() -> PathBuf {
        std::env::temp_dir().join("vireo-config-test")
    }

    #[test]
    fn the_starter_file_is_created_once_with_its_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(DIR).join(FILE);

        create_starter(&path).expect("created");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), TEMPLATE);

        std::fs::write(&path, "{}").expect("write");
        create_starter(&path).expect("left alone");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "{}");
    }

    #[test]
    fn a_full_entry_is_read() {
        let text = r#"{
            "tasks": [{
                "name": "Serve docs",
                "command": "mdbook",
                "args": ["serve", "--port", "3001"],
                "cwd": "docs",
                "env": { "RUST_LOG": "debug", "A": "1" },
                "group": "build",
                "default": true,
                "problem_matcher": "cargo"
            }]
        }"#;

        let parsed = parse(text, &root());

        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        assert_eq!(
            parsed.tasks,
            [Task {
                source: Source::Project,
                name: "Serve docs".to_owned(),
                command: "mdbook".to_owned(),
                args: vec!["serve".to_owned(), "--port".to_owned(), "3001".to_owned()],
                cwd: Some(root().join("docs")),
                env: vec![
                    ("A".to_owned(), "1".to_owned()),
                    ("RUST_LOG".to_owned(), "debug".to_owned())
                ],
                group: Some(Group::Build),
                default: true,
                matcher: MatcherKind::Rustc,
                scope: None,
            }]
        );
    }

    #[test]
    fn only_name_and_command_are_required() {
        let parsed = parse(
            r#"{ "tasks": [{ "name": "a", "command": "make" }] }"#,
            &root(),
        );

        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        let task = &parsed.tasks[0];
        assert!(task.args.is_empty() && task.env.is_empty());
        assert_eq!(task.cwd, None);
        assert_eq!(task.group, None);
        assert!(!task.default);
        assert_eq!(task.matcher, MatcherKind::Auto);
    }

    #[test]
    fn comments_trailing_commas_and_a_byte_order_mark_are_allowed() {
        let text = "\u{feff}// tasks\n{\n  /* all */ \"tasks\": [\n    { \"name\": \"a\", \"command\": \"x\", }, // one\n  ],\n}\n";

        let parsed = parse(text, &root());

        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        assert_eq!(parsed.tasks.len(), 1);
    }

    #[test]
    fn the_starter_file_is_valid_and_holds_no_tasks() {
        let parsed = parse(TEMPLATE, &root());

        assert_eq!(parsed, Parsed::default());
    }

    #[test]
    fn the_starter_example_is_valid_once_uncommented() {
        let example = TEMPLATE
            .lines()
            .map(|line| line.strip_prefix("        // ").unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n");

        let parsed = parse(&example, &root());

        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        assert_eq!(parsed.tasks.len(), 1);
        assert_eq!(parsed.tasks[0].name, "Serve docs");
        assert_eq!(parsed.tasks[0].group, Some(Group::Build));
    }

    #[test]
    fn the_workspace_folder_is_filled_in() {
        let text = r#"{ "tasks": [{
            "name": "a", "command": "${workspaceFolder}/run.sh",
            "args": ["--out", "${workspaceFolder}/out"],
            "env": { "ROOT": "${workspaceFolder}" }
        }] }"#;

        let parsed = parse(text, &root());

        let folder = root().to_string_lossy().into_owned();
        let task = &parsed.tasks[0];
        assert_eq!(task.command, format!("{folder}/run.sh"));
        assert_eq!(task.args[1], format!("{folder}/out"));
        assert_eq!(task.env[0].1, folder);
    }

    #[test]
    fn a_default_needs_a_group() {
        let text = r#"{ "tasks": [{ "name": "a", "command": "x", "default": true }] }"#;

        assert!(!parse(text, &root()).tasks[0].default);
    }

    #[test]
    fn problem_matchers_may_be_written_as_other_tools_do() {
        let text = r#"{ "tasks": [{ "name": "a", "command": "x", "problemMatcher": "tsc" }] }"#;

        assert_eq!(parse(text, &root()).tasks[0].matcher, MatcherKind::Tsc);
    }

    #[test]
    fn a_wrong_entry_is_left_out_and_explained() {
        let text = r#"{ "tasks": [
            { "name": "ok", "command": "x" },
            { "name": "no command" },
            { "name": "bad group", "command": "x", "group": "deploy" },
            { "name": "bad matcher", "command": "x", "problem_matcher": "javac" },
            { "name": "typo", "command": "x", "arg": [] },
            { "name": " ", "command": "x" },
            { "name": "empty", "command": "" },
            { "command": "x" },
            { "name": "ok", "command": "y" }
        ] }"#;

        let parsed = parse(text, &root());

        assert_eq!(parsed.tasks.len(), 1);
        // What each is about, where it is, and what is said of it.
        let found: Vec<(&str, usize, &str)> = parsed
            .problems
            .iter()
            .map(|problem| {
                (
                    &text[problem.range.clone()],
                    problem.line,
                    problem.message.as_str(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("\"no command\"", 3, "missing field `command`"),
                (
                    "\"deploy\"",
                    4,
                    "the group \"deploy\" is not \"build\" or \"test\""
                ),
                (
                    "\"javac\"",
                    5,
                    &*format!(
                        "the problem matcher \"javac\" is not one of {}",
                        MatcherKind::NAMES
                    )
                ),
                ("\"arg\"", 6, "unknown field `arg` (did you mean `args`?)"),
                ("\" \"", 7, "the name is empty"),
                ("\"\"", 8, "the command is empty"),
                ("{", 9, "missing field `name`"),
                ("\"ok\"", 10, "another task is named \"ok\""),
            ]
        );
        assert_eq!(
            parsed.problems[3].located(),
            "unknown field `arg` (did you mean `args`?) at line 6 column 47"
        );
    }

    #[test]
    fn a_mistyped_problem_matcher_offers_the_one_it_is_near() {
        let text = r#"{ "tasks": [{ "name": "a", "command": "x", "problem_matcher": "cargoo" }] }"#;

        let parsed = parse(text, &root());

        assert_eq!(
            parsed.problems[0].message,
            "the problem matcher \"cargoo\" is not known (did you mean \"cargo\"?)"
        );
        assert_eq!(&text[parsed.problems[0].range.clone()], "\"cargoo\"");
    }

    #[test]
    fn a_value_of_the_wrong_kind_is_told_short_at_the_value() {
        let text = r#"{ "tasks": [
            { "name": "a", "command": "x", "args": "--fast" },
            { "name": "b", "command": 5 },
            { "name": "c", "command": "x", "default": "yes" }
        ] }"#;

        let parsed = parse(text, &root());

        let found: Vec<(&str, &str)> = parsed
            .problems
            .iter()
            .map(|problem| (&text[problem.range.clone()], problem.message.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("\"--fast\"", "expected a list, found a string"),
                ("5", "expected a string, found a number"),
                ("\"yes\"", "expected a boolean, found a string"),
            ]
        );
    }

    #[test]
    fn a_file_that_is_not_json_gives_one_error_where_it_breaks() {
        let parsed = parse("{ \"tasks\": [ ", &root());

        assert_eq!(parsed.tasks, []);
        assert_eq!(parsed.problems.len(), 1);
        assert_eq!(parsed.problems[0].severity, Severity::Error);
        assert_eq!(parsed.problems[0].message, "unexpected end of file");
        assert_eq!(parsed.problems[0].line, 1);
    }

    #[test]
    fn a_file_that_is_not_an_object_or_has_no_list_of_tasks_is_told_so() {
        let parsed = parse("[1]", &root());
        assert_eq!(
            parsed.problems[0].message,
            "the file must hold an object with a list of tasks"
        );
        let text = r#"{ "tasks": { "a": 1 } }"#;
        let parsed = parse(text, &root());
        assert_eq!(
            parsed.problems[0].message,
            "`tasks` must be a list of tasks"
        );
        assert_eq!(&text[parsed.problems[0].range.clone()], "{");
    }

    #[test]
    fn an_empty_file_and_an_empty_object_have_no_tasks() {
        assert_eq!(parse("{}", &root()), Parsed::default());
        assert_eq!(
            parse(r#"{ "version": "2.0.0" }"#, &root()),
            Parsed::default()
        );
        assert_eq!(parse("", &root()).tasks.len(), 0);
    }

    #[test]
    fn a_task_runs_in_a_folder_inside_the_project_only() {
        let text = r#"{ "tasks": [
            { "name": "docs", "command": "x", "cwd": "docs/../docs/./site" },
            { "name": "whole", "command": "x", "cwd": "${workspaceFolder}/build" },
            { "name": "up", "command": "x", "cwd": ".." },
            { "name": "sibling", "command": "x", "cwd": "../other" },
            { "name": "deep", "command": "x", "cwd": "a/../../other" },
            { "name": "away", "command": "x", "cwd": "ELSEWHERE" }
        ] }"#;
        let away = std::env::temp_dir().join("elsewhere");
        let written = serde_json::to_string(&away.to_string_lossy()).expect("a string");
        let text = text.replace("\"ELSEWHERE\"", &written);

        let parsed = parse(&text, &root());

        let kept: Vec<_> = parsed
            .tasks
            .iter()
            .map(|task| (task.name.as_str(), task.cwd.clone()))
            .collect();
        assert_eq!(
            kept,
            [
                ("docs", Some(root().join("docs").join("site"))),
                ("whole", Some(root().join("build"))),
            ]
        );
        let told: Vec<_> = parsed
            .problems
            .iter()
            .map(|problem| problem.message.as_str())
            .collect();
        assert_eq!(told.len(), 4);
        assert!(
            told.iter()
                .all(|message| message.ends_with("is not inside the project"))
        );
    }

    #[test]
    fn the_starter_file_is_not_written_through_a_link_to_a_file_that_is_not_there() {
        let dir = tempfile::tempdir().expect("tempdir");
        let outside = dir.path().join("outside.json");
        let project = dir.path().join("project");
        std::fs::create_dir_all(project.join(DIR)).expect("mkdir");
        let path = project.join(DIR).join(FILE);
        if !link(&outside, &path) {
            return;
        }

        assert!(create_starter(&path).is_err());
        assert!(!outside.exists());
    }

    #[test]
    fn the_starter_file_is_not_made_in_a_folder_that_is_a_link_to_nowhere() {
        let dir = tempfile::tempdir().expect("tempdir");
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).expect("mkdir");
        if !link(&dir.path().join("nowhere"), &project.join(DIR)) {
            return;
        }

        assert!(create_starter(&project.join(DIR).join(FILE)).is_err());
        assert!(!dir.path().join("nowhere").exists());
    }

    /// Makes `at` a link to `target`; `false` where a link cannot be made.
    fn link(target: &Path, at: &Path) -> bool {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, at).is_ok();
        #[cfg(windows)]
        return std::os::windows::fs::symlink_file(target, at).is_ok();
    }
}
