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

use serde::Deserialize;
use vireo_dap::LaunchConfig;

use crate::keymap;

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
    pub problems: Vec<String>,
}

/// Other keys, such as the `version` files written for other tools have, are accepted and
/// ignored.
#[derive(Deserialize)]
struct File {
    #[serde(default)]
    configurations: Vec<serde_json::Value>,
}

/// Reads the file, ignoring a byte order mark.
pub(crate) fn parse(text: &str) -> Parsed {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let file: File = match serde_json::from_str(&keymap::lenient_json(text)) {
        Ok(file) => file,
        Err(error) => {
            return Parsed {
                configs: Vec::new(),
                problems: vec![format!("The file is not valid: {error}")],
            };
        }
    };
    let mut parsed = Parsed::default();
    let mut names = HashSet::new();
    for (index, value) in file.configurations.into_iter().enumerate() {
        let label = value
            .get("name")
            .and_then(serde_json::Value::as_str)
            .map_or_else(
                || format!("Configuration {}", index + 1),
                |name| format!("\"{name}\""),
            );
        match entry(value) {
            Ok(config) if names.insert(config.name.clone()) => parsed.configs.push(config),
            Ok(config) => parsed.problems.push(format!(
                "{label}: another configuration is named \"{}\"",
                config.name
            )),
            Err(problem) => parsed.problems.push(format!("{label}: {problem}")),
        }
    }
    parsed
}

fn entry(value: serde_json::Value) -> Result<LaunchConfig, String> {
    let mut config: LaunchConfig =
        serde_json::from_value(value).map_err(|error| error.to_string())?;
    config.name = config.name.trim().to_owned();
    if config.name.is_empty() {
        return Err("the name is empty".to_owned());
    }
    config.adapters().map_err(|error| error.to_string())?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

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

        assert_eq!(parsed.problems, Vec::<String>::new());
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

        assert_eq!(parsed.problems, Vec::<String>::new());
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
        assert!(parsed.problems[0].starts_with("Configuration 2: missing field `name`"));
        assert!(parsed.problems[1].contains("the name is empty"));
        assert!(parsed.problems[2].contains("\"gdb\" is not one of"));
        assert_eq!(
            parsed.problems[3],
            "\"ok\": another configuration is named \"ok\""
        );
    }

    #[test]
    fn a_file_that_is_not_json_gives_one_problem() {
        let parsed = parse("{ \"configurations\": [ ");

        assert_eq!(parsed.configs.len(), 0);
        assert!(parsed.problems[0].starts_with("The file is not valid:"));
        assert_eq!(parse("{}"), Parsed::default());
        assert_eq!(parse("").configs.len(), 0);
    }
}
