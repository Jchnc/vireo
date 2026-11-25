//! The project's launch configurations, read from `.vireo/launch.json`.
//!
//! The file is JSON that may hold comments and trailing commas:
//!
//! ```json
//! {
//!     "configurations": [
//!         {
//!             "name": "Debug the server",
//!             "adapter": "codelldb",
//!             "program": "${workspaceFolder}/target/debug/server",
//!             "args": ["--port", "8080"],
//!             "cwd": "${workspaceFolder}",
//!             "env": { "RUST_LOG": "debug" },
//!             "preLaunchTask": "cargo: build",
//!             "stopOnEntry": false
//!         }
//!     ]
//! }
//! ```

use std::collections::HashSet;

use vireo_dap::LaunchConfig;

use crate::config_problems::{Located, Problem, entries_in, read_entry};
use crate::json_tree::Node;

/// Name of the file, in the folder of the project's own files.
pub(crate) const FILE: &str = "launch.json";

/// What a new file holds: the format, and an entry to start from.
pub(crate) const TEMPLATE: &str = "\
// Launch configurations of this project. \"Run and Debug\" lists them, and F5 starts the one
// that is chosen. A Rust project needs none: the play buttons beside `main` and the tests
// have a Debug command that builds and launches them.
//
// Each configuration has:
//   name           what the list shows; required, and different for each configuration
//   adapter        codelldb, lldb-dap or debugpy; chosen by the program when left out
//   program        the executable, or for Python the script; required to launch
//   args           words passed to the program
//   cwd            the folder to run in; the project's by default
//   env            environment variables, as { \"NAME\": \"value\" }
//   preLaunchTask  a task to run first, by its key (cargo:build) or its name
//   stopOnEntry    true to stop on the first line
//   adapterPath    the adapter's executable, when it is not on the PATH
// To attach, use \"request\": \"attach\" with \"pid\" (LLDB) or, for a Python program that
// runs `python -m debugpy --listen`, \"adapter\": \"debugpy\" with \"port\" (and \"host\").
// ${workspaceFolder} stands for the project's folder.
{
    \"configurations\": [
        // {
        //     \"name\": \"Debug the program\",
        //     \"program\": \"${workspaceFolder}/target/debug/app\",
        //     \"args\": [],
        //     \"preLaunchTask\": \"cargo:build\"
        // }
    ]
}
";

/// The configurations of a file and what was wrong with the entries left out.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Parsed {
    pub configs: Vec<LaunchConfig>,
    /// One for each entry left out, and one for a file that cannot be read.
    pub problems: Vec<Problem>,
}

/// Reads the file, which may have comments, trailing commas and a byte order
/// mark. Each mistake says where it is in `text`.
pub(crate) fn parse(text: &str) -> Parsed {
    let found = entries_in(text, "configurations", "launch configurations");
    let mut parsed = Parsed {
        configs: Vec::new(),
        problems: found.problems,
    };
    let mut names = HashSet::new();
    for node in &found.items {
        match entry(&found.clean, node) {
            Ok(config) if names.insert(config.name.clone()) => parsed.configs.push(config),
            Ok(config) => {
                let message = format!("another configuration is named \"{}\"", config.name);
                parsed
                    .problems
                    .push(Located::new(node.place("name"), message).warning(text));
            }
            Err(mistake) => parsed.problems.push(mistake.warning(text)),
        }
    }
    parsed
}

fn entry(clean: &str, node: &Node) -> Result<LaunchConfig, Located> {
    let mut config: LaunchConfig = read_entry(clean, node)?;
    config.name = config.name.trim().to_owned();
    if config.name.is_empty() {
        return Err(Located::new(node.place("name"), "the name is empty"));
    }
    config.adapters().map_err(|error| {
        // The place says which configuration, so its name is left out.
        let message = error.to_string();
        let message = message
            .strip_prefix(&format!("\"{}\": ", config.name))
            .unwrap_or(&message);
        Located::new(node.place("adapter"), message.trim_end_matches('.'))
    })?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_problems::Severity;

    #[test]
    fn the_starter_file_is_valid_and_holds_no_configurations() {
        assert_eq!(parse(TEMPLATE), Parsed::default());
    }

    #[test]
    fn the_starter_example_is_valid_once_uncommented() {
        let example = TEMPLATE
            .lines()
            .map(|line| line.strip_prefix("        // ").unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n");

        let parsed = parse(&example);

        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        assert_eq!(parsed.configs.len(), 1);
        assert_eq!(
            parsed.configs[0].pre_launch_task.as_deref(),
            Some("cargo:build")
        );
    }

    #[test]
    fn a_full_entry_is_read_with_comments_and_trailing_commas() {
        let text = "\u{feff}// debug\n{ \"configurations\": [\n  { \"name\": \"Run\", \"program\": \"app\", \
                    \"args\": [\"-v\"], /* one */ \"stopOnEntry\": true, },\n] }";

        let parsed = parse(text);

        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        assert_eq!(parsed.configs[0].name, "Run");
        assert_eq!(parsed.configs[0].args, ["-v"]);
        assert!(parsed.configs[0].stop_on_entry);
    }

    #[test]
    fn a_wrong_entry_is_left_out_and_explained() {
        let text = r#"{ "configurations": [
            { "name": "ok", "program": "a" },
            { "program": "a" },
            { "name": " ", "program": "a" },
            { "name": "gdb", "adapter": "gdb" },
            { "name": "ok", "program": "b" }
        ] }"#;

        let parsed = parse(text);

        assert_eq!(parsed.configs.len(), 1);
        assert_eq!(parsed.problems.len(), 4, "{:#?}", parsed.problems);
        // What each is about, where it is, and what is said of it.
        let found: Vec<(&str, usize)> = parsed
            .problems
            .iter()
            .map(|problem| (&text[problem.range.clone()], problem.line))
            .collect();
        assert_eq!(
            found,
            [("{", 3), ("\" \"", 4), ("\"gdb\"", 5), ("\"ok\"", 6)]
        );
        assert_eq!(parsed.problems[0].message, "missing field `name`");
        assert_eq!(parsed.problems[1].message, "the name is empty");
        assert_eq!(
            parsed.problems[2].message,
            "the adapter \"gdb\" is not one of codelldb, lldb-dap and debugpy"
        );
        assert_eq!(
            parsed.problems[3].located(),
            "another configuration is named \"ok\" at line 6 column 23"
        );
    }

    #[test]
    fn a_value_of_the_wrong_kind_is_told_short_at_the_value() {
        let text = r#"{ "configurations": [
            { "name": "a", "program": 7 },
            { "name": "b", "program": "p", "args": "-v" }
        ] }"#;

        let parsed = parse(text);

        let found: Vec<(&str, &str)> = parsed
            .problems
            .iter()
            .map(|problem| (&text[problem.range.clone()], problem.message.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("7", "expected a string, found a number"),
                ("\"-v\"", "expected a list, found a string"),
            ]
        );
    }

    #[test]
    fn a_file_that_is_not_json_gives_one_error_where_it_breaks() {
        let parsed = parse("{ \"configurations\": [ ");

        assert_eq!(parsed.configs.len(), 0);
        assert_eq!(parsed.problems.len(), 1);
        assert_eq!(parsed.problems[0].severity, Severity::Error);
        assert_eq!(parsed.problems[0].message, "unexpected end of file");
        assert_eq!(parse("{}"), Parsed::default());
        assert_eq!(parse("").configs.len(), 0);
        assert_eq!(
            parse("[]").problems[0].message,
            "the file must hold an object with a list of launch configurations"
        );
    }
}
