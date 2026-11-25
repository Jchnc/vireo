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

use crate::jsonc::{self, blank_comments, blank_trailing_commas, code_indices};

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
//   adapter        codelldb, lldb-dap, debugpy or js-debug; chosen by the program when left out
//   program        the executable, or the script of Python, Node and TypeScript; required to
//                  launch
//   args           words passed to the program
//   cwd            the folder to run in; the project's by default
//   env            environment variables, as { \"NAME\": \"value\" }
//   preLaunchTask  a task to run first, by its key (cargo:build) or its name
//   stopOnEntry    true to stop on the first line
//   console        internalConsole (the default) shows what the program prints in the debug
//                  console; integratedTerminal runs it in the terminal, to be typed to
//   adapterPath    the adapter's executable, when it is not on the PATH; for js-debug its
//                  src/dapDebugServer.js (the copy that VS Code carries is found by itself)
// Anything else is handed to the adapter as it is, such as \"runtimeArgs\" and \"outFiles\".
// To attach, use \"request\": \"attach\" with \"pid\" (LLDB, js-debug) or, for a Python program
// that runs `python -m debugpy --listen`, \"adapter\": \"debugpy\" with \"port\" (and \"host\"),
// or for a Node program started with `node --inspect`, \"adapter\": \"js-debug\" with \"port\".
// \"Add Launch Configuration\" adds a starting point for Rust, Python, Node or TypeScript.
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

/// A configuration to start from, which "Add Launch Configuration" puts in the file.
pub(crate) struct Template {
    /// What the list shows.
    pub label: &'static str,
    /// What it is for.
    pub detail: &'static str,
    /// The entry as it is written in the file, its lines not indented.
    pub text: &'static str,
}

/// The starting points, for the languages that can be debugged.
pub(crate) const TEMPLATES: [Template; 7] = [
    Template {
        label: "Node: launch a program",
        detail: "Runs a script with Node, and debugs it",
        text: r#"{
    "name": "Debug Node program",
    "adapter": "js-debug",
    "program": "${workspaceFolder}/index.js",
    "args": [],
    "cwd": "${workspaceFolder}"
}"#,
    },
    Template {
        label: "Node: attach to a program",
        detail: "Joins a program started with node --inspect",
        text: r#"{
    "name": "Attach to Node",
    "adapter": "js-debug",
    "request": "attach",
    "port": 9229
}"#,
    },
    Template {
        label: "TypeScript: launch the compiled program",
        detail: "Builds first; the breakpoints are in the .ts files",
        text: r#"{
    "name": "Debug TypeScript",
    "adapter": "js-debug",
    "program": "${workspaceFolder}/src/index.ts",
    "preLaunchTask": "npm:build",
    "outFiles": ["${workspaceFolder}/dist/**/*.js"],
    "sourceMaps": true
}"#,
    },
    Template {
        label: "TypeScript: run with tsx",
        detail: "Runs the .ts file as it is, through tsx",
        text: r#"{
    "name": "Debug TypeScript with tsx",
    "adapter": "js-debug",
    "program": "${workspaceFolder}/src/index.ts",
    "runtimeArgs": ["--import", "tsx"]
}"#,
    },
    Template {
        label: "Python: launch a script",
        detail: "Runs a script with debugpy",
        text: r#"{
    "name": "Debug Python script",
    "adapter": "debugpy",
    "program": "${workspaceFolder}/main.py"
}"#,
    },
    Template {
        label: "Python: attach to debugpy",
        detail: "Joins a program started with python -m debugpy --listen",
        text: r#"{
    "name": "Attach to Python",
    "adapter": "debugpy",
    "request": "attach",
    "port": 5678
}"#,
    },
    Template {
        label: "Rust, C or C++: launch a program",
        detail: "Runs an executable with CodeLLDB, after a build",
        text: r#"{
    "name": "Debug the program",
    "adapter": "codelldb",
    "program": "${workspaceFolder}/target/debug/app",
    "args": [],
    "preLaunchTask": "cargo:build"
}"#,
    },
];

/// `text`, the launch file, with `entry` added to its list of configurations: after the last
/// of them, or first when there are none, with the comments of the file where they were.
pub(crate) fn add_configuration(text: &str, entry: &str) -> Result<String, String> {
    let clean = blank_trailing_commas(&blank_comments(text));
    let bytes = clean.as_bytes();
    let code = code_indices(bytes);
    let open = configurations_start(&clean, &code).ok_or_else(|| {
        "The file has no list of configurations. Put them between [ and ] after \"configurations\"."
            .to_owned()
    })?;
    // The list ends at the bracket that closes the one the configurations are in.
    let mut depth = 0_usize;
    let close = code
        .iter()
        .copied()
        .filter(|&at| at >= open)
        .find(|&at| {
            match bytes[at] {
                b'[' | b'{' => depth += 1,
                b']' | b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth == 0
        })
        .ok_or_else(|| "The list of configurations is not closed with a ].".to_owned())?;
    // The last thing in the list besides comments, which is where the new entry follows.
    let last = (open + 1..close)
        .rev()
        .find(|&at| !bytes[at].is_ascii_whitespace());
    // The entry is written as the file writes: its line breaks, and the indentation the last
    // configuration has.
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let indent = last
        .and_then(|at| element_indent(text, bytes, &code, at))
        .unwrap_or_else(|| "        ".to_owned());
    let entry = entry
        .lines()
        .map(|line| format!("{indent}{line}"))
        .collect::<Vec<_>>()
        .join(newline);
    let mut added = text.to_owned();
    match last {
        None => added.insert_str(open + 1, &format!("{newline}{entry}")),
        Some(at) if bytes[at] == b',' => {
            added.insert_str(at + 1, &format!("{newline}{entry}"));
        }
        Some(at) => added.insert_str(at + 1, &format!(",{newline}{entry}")),
    }
    Ok(added)
}

/// The white space that the line of the object that ends at `end` begins with, when the object
/// is the first thing on its line; `None` when `end` is not the end of an object.
fn element_indent(text: &str, bytes: &[u8], code: &[usize], end: usize) -> Option<String> {
    // The comma that follows a configuration is not part of it.
    let end = if bytes[end] == b',' {
        (0..end)
            .rev()
            .find(|&at| !bytes[at].is_ascii_whitespace())?
    } else {
        end
    };
    if bytes[end] != b'}' {
        return None;
    }
    let mut depth = 0_usize;
    let start = code.iter().rev().filter(|&&at| at <= end).find(|&&at| {
        match bytes[at] {
            b'}' | b']' => depth += 1,
            b'{' | b'[' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0
    })?;
    let line = text[..*start].rfind('\n').map_or(0, |at| at + 1);
    let before = &text[line..*start];
    before
        .chars()
        .all(char::is_whitespace)
        .then(|| before.to_owned())
}

/// Where the list of configurations that belongs to the whole file begins: the `[` after the
/// key of that name among the keys of the object the file is.
fn configurations_start(clean: &str, code: &[usize]) -> Option<usize> {
    const KEY: &str = "\"configurations\"";
    let bytes = clean.as_bytes();
    let mut depth = 0_usize;
    let mut position = 0;
    for (key, _) in clean.match_indices(KEY) {
        // Only what is outside strings changes how deep the key is.
        while position < code.len() && code[position] < key {
            match bytes[code[position]] {
                b'{' | b'[' => depth += 1,
                b'}' | b']' => depth = depth.saturating_sub(1),
                _ => {}
            }
            position += 1;
        }
        let after = (key + KEY.len()..bytes.len()).find(|&at| !bytes[at].is_ascii_whitespace());
        if depth == 1
            && let Some(after) = after.filter(|&at| bytes[at] == b':')
        {
            let value = (after + 1..bytes.len()).find(|&at| !bytes[at].is_ascii_whitespace())?;
            return (bytes[value] == b'[').then_some(value);
        }
    }
    None
}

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
    let file: File = match serde_json::from_str(&jsonc::lenient_json(text)) {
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

    #[test]
    fn every_starting_point_is_a_configuration_of_its_own() {
        let mut names = HashSet::new();
        for template in &TEMPLATES {
            let parsed = parse(&format!("{{ \"configurations\": [{}] }}", template.text));

            assert_eq!(parsed.problems, Vec::<String>::new(), "{}", template.label);
            assert_eq!(parsed.configs.len(), 1, "{}", template.label);
            assert!(names.insert(parsed.configs[0].name.clone()));
        }
    }

    #[test]
    fn a_starting_point_goes_first_in_the_starter_file_and_keeps_its_comments() {
        let node = &TEMPLATES[0];

        let added = add_configuration(TEMPLATE, node.text).expect("a list to add to");

        let parsed = parse(&added);
        assert_eq!(parsed.problems, Vec::<String>::new());
        assert_eq!(parsed.configs[0].name, "Debug Node program");
        assert_eq!(parsed.configs[0].adapter.as_deref(), Some("js-debug"));
        // The starter's own comments, and its header, are as they were.
        assert!(added.starts_with(TEMPLATE.lines().next().unwrap_or_default()));
        assert!(added.contains("//     \"name\": \"Debug the program\""));
        assert!(added.contains("        {\n            \"name\": \"Debug Node program\""));
    }

    #[test]
    fn a_starting_point_follows_the_last_configuration_with_or_without_a_trailing_comma() {
        let node = TEMPLATES[0].text;
        let python = TEMPLATES[4].text;
        let plain =
            "{ \"configurations\": [\n        { \"name\": \"a\", \"program\": \"a.js\" }\n    ] }";
        let trailing = "{ \"configurations\": [\n        { \"name\": \"a\", \"program\": \"a.js\" }, // one\n    ] }";

        let after_plain = add_configuration(plain, node).expect("added");
        let after_trailing = add_configuration(trailing, node).expect("added");
        let twice = add_configuration(&after_plain, python).expect("added");

        for text in [&after_plain, &after_trailing, &twice] {
            assert_eq!(parse(text).problems, Vec::<String>::new(), "{text}");
        }
        assert_eq!(parse(&after_plain).configs[1].name, "Debug Node program");
        assert_eq!(parse(&after_trailing).configs.len(), 2);
        assert_eq!(
            parse(&twice)
                .configs
                .iter()
                .map(|config| config.name.as_str())
                .collect::<Vec<_>>(),
            ["a", "Debug Node program", "Debug Python script"]
        );
        assert!(after_trailing.contains("// one"));
    }

    #[test]
    fn a_starting_point_is_written_in_the_line_breaks_and_the_indentation_of_the_file() {
        let text = "{\r\n  \"configurations\": [\r\n    { \"name\": \"a\", \"program\": \"a.js\" }\r\n  ]\r\n}\r\n";

        let added = add_configuration(text, TEMPLATES[1].text).expect("added");

        assert!(!added.replace("\r\n", "").contains('\n'), "{added:?}");
        assert!(
            added.contains(" },\r\n    {\r\n        \"name\": \"Attach to Node\""),
            "{added:?}"
        );
        assert_eq!(parse(&added).configs.len(), 2);
    }

    #[test]
    fn a_file_without_the_list_is_not_added_to_and_a_word_in_a_string_is_not_the_list() {
        let node = TEMPLATES[0].text;

        assert!(add_configuration("{}", node).is_err());
        assert!(add_configuration("", node).is_err());
        assert!(add_configuration("{ \"configurations\": 3 }", node).is_err());
        let tricked = "{ \"note\": \"the \\\"configurations\\\": [ are below\", \"other\": { \"configurations\": [] } }";
        assert!(add_configuration(tricked, node).is_err());
        // A list inside another object is not the file's.
        assert!(add_configuration("{ \"x\": { \"configurations\": [] } }", node).is_err());
    }
}
