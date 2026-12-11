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
use std::path::{Path, PathBuf};

use vireo_dap::LaunchConfig;

use crate::config_problems::{Located, Problem, entries_in, read_entry};
use crate::json_tree::Node;
use crate::jsonc::{blank_comments, blank_trailing_commas, code_indices};

/// Name of the file, in the folder of the project's own files.
pub(crate) const FILE: &str = "launch.json";

/// The launch file of the folder `root`, unless a link on the way to it leads out of the folder.
/// A repository can ship `.vireo` or the file as a link, and writing through it would create or
/// change a file somewhere else.
pub(crate) fn launch_file(root: &Path) -> Result<PathBuf, String> {
    let dir = root.join(crate::tasks::config::DIR);
    let file = dir.join(FILE);
    let home = std::fs::canonicalize(root).map_err(|error| error.to_string())?;
    for step in [&dir, &file] {
        if std::fs::symlink_metadata(step).is_err() {
            continue;
        }
        let stays = std::fs::canonicalize(step).is_ok_and(|real| real.starts_with(&home));
        if !stays {
            return Err(format!(
                "{} leads out of the folder.",
                step.strip_prefix(root).unwrap_or(step).display()
            ));
        }
    }
    Ok(file)
}

/// What a new file holds: the format, and an entry to start from.
pub(crate) const TEMPLATE: &str = "\
// Launch configurations of this project. \"Run and Debug\" lists them, and F5 starts the one
// that is chosen. A Rust or Go project needs none: the play buttons beside `main` and the
// tests have a Debug command that builds and launches them.
//
// Each configuration has:
//   name           what the list shows; required, and different for each configuration
//   adapter        codelldb, lldb-dap, debugpy, js-debug, java (Java and Kotlin) or delve (Go);
//                  chosen by the program when left out
//   program        the executable, or the script of Python, Node and TypeScript; required to
//                  launch (Java and Kotlin name their class with mainClass, or the file it is in here;
//                  the build tool of the project builds it and says where its libraries are)
//   args           words passed to the program
//   cwd            the folder to run in; the project's by default
//   env            environment variables, as { \"NAME\": \"value\" }
//   preLaunchTask  a task to run first, by its key (cargo:build) or its name
//   stopOnEntry    true to stop on the first line
//   console        internalConsole (the default) shows what the program prints in the debug
//                  console; integratedTerminal runs it in the terminal, to be typed to
//   adapterPath    the adapter's executable, when it is not on the PATH; for js-debug its
//                  src/dapDebugServer.js (the copy that VS Code carries is found by itself)
//   runtime        deno, for a program that Deno runs (\"program\" is the script, and
//                  \"runtimeArgs\" replaces \"run --allow-all\"); Bun cannot be debugged
// Anything else is handed to the adapter as it is, such as \"runtimeArgs\" and \"outFiles\".
// To attach, use \"request\": \"attach\" with \"pid\" (LLDB, js-debug) or, for a Python program
// that runs `python -m debugpy --listen`, \"adapter\": \"debugpy\" with \"port\" (and \"host\"),
// or for a Node program started with `node --inspect`, \"adapter\": \"js-debug\" with \"port\".
// \"Add Launch Configuration\" adds a starting point for Rust, Go, Python, Node, TypeScript, Java or
// Kotlin.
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
pub(crate) const TEMPLATES: [Template; 16] = [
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
        label: "TypeScript: run with Node",
        detail: "Runs the .ts file as it is; Node 22.18 or newer removes the types itself",
        text: r#"{
    "name": "Debug TypeScript with Node",
    "adapter": "js-debug",
    "program": "${workspaceFolder}/src/index.ts",
    "cwd": "${workspaceFolder}"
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
        label: "Deno: run a program",
        detail: "Runs a script with deno run, with every permission, and debugs it",
        text: r#"{
    "name": "Debug Deno program",
    "adapter": "js-debug",
    "runtime": "deno",
    "program": "${workspaceFolder}/main.ts",
    "cwd": "${workspaceFolder}"
}"#,
    },
    Template {
        label: "Node: run the tests of node --test",
        detail: "Runs Node's own test runner on the files, and follows each test process",
        text: r#"{
    "name": "Debug node --test",
    "adapter": "js-debug",
    "runtimeArgs": ["--test", "test/"],
    "cwd": "${workspaceFolder}"
}"#,
    },
    Template {
        label: "Java or Kotlin: launch a program",
        detail: "Builds the project, then runs the class of a file that has a main function",
        text: r#"{
    "name": "Debug Java or Kotlin program",
    "adapter": "java",
    "program": "${workspaceFolder}/src/main/java/app/Main.java",
    "args": []
}"#,
    },
    Template {
        label: "Java or Kotlin: launch a class by its name",
        detail: "For a class that no single file names, or a project with several programs",
        text: r#"{
    "name": "Debug Java or Kotlin class",
    "adapter": "java",
    "mainClass": "app.Main",
    "args": []
}"#,
    },
    Template {
        label: "Java or Kotlin: attach to a program",
        detail: "Joins a program started with -agentlib:jdwp=transport=dt_socket,server=y,address=5005",
        text: r#"{
    "name": "Attach to Java",
    "adapter": "java",
    "request": "attach",
    "port": 5005
}"#,
    },
    Template {
        label: "Go: launch a package",
        detail: "Builds the package in the folder with Delve, and debugs it",
        text: r#"{
    "name": "Debug Go program",
    "adapter": "delve",
    "program": "${workspaceFolder}",
    "args": []
}"#,
    },
    Template {
        label: "Go: debug the tests of a package",
        detail: "Runs go test under Delve; -test.run chooses the tests",
        text: r#"{
    "name": "Debug Go tests",
    "adapter": "delve",
    "mode": "test",
    "program": "${workspaceFolder}",
    "cwd": "${workspaceFolder}",
    "args": ["-test.v", "-test.timeout=0"]
}"#,
    },
    Template {
        label: "Go: attach to a process",
        detail: "Joins a running Go program by its process id, or a dlv --headless server by its port",
        text: r#"{
    "name": "Attach to Go",
    "adapter": "delve",
    "request": "attach",
    "pid": 0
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

/// The starting points the debuggers of extensions bring, as the label and the detail the list
/// shows and the entry as the file writes it, its lines not indented.
pub(crate) fn extension_templates(
    debuggers: &[crate::extensions::DebuggerSpec],
) -> Vec<(String, String, String)> {
    debuggers
        .iter()
        .flat_map(|spec| {
            spec.debugger.configurations.iter().map(|configuration| {
                let entry = entry_text(&configuration.body);
                (
                    configuration.label.clone(),
                    configuration
                        .description
                        .clone()
                        .unwrap_or_else(|| format!("{}, from {}", spec.debugger.label, spec.name)),
                    entry,
                )
            })
        })
        .collect()
}

/// An entry as the file writes it: `name`, the adapter and the request first, as the starting
/// points of Vireo's own have them, then the rest.
fn entry_text(body: &serde_json::Map<String, serde_json::Value>) -> String {
    const FIRST: [&str; 5] = ["name", "adapter", "type", "request", "program"];
    let keys = FIRST
        .into_iter()
        .filter(|key| body.contains_key(*key))
        .chain(
            body.keys()
                .map(String::as_str)
                .filter(|key| !FIRST.contains(key)),
        );
    let lines: Vec<String> = keys
        .map(|key| {
            let value = serde_json::to_string_pretty(&body[key]).unwrap_or_default();
            let key = serde_json::to_string(key).unwrap_or_default();
            format!("    {key}: {}", value.replace('\n', "\n    "))
        })
        .collect();
    format!("{{\n{}\n}}", lines.join(",\n"))
}

/// The starting point `text` for a project whose scripts are run with `runner`, which names
/// their tasks (`npm:build`, `pnpm:build`, `yarn:build`): the ones that build first ask for
/// the task of that manager. A folder with no `package.json` has none, and they stay as written.
pub(crate) fn fit_template(text: &str, runner: Option<&str>) -> String {
    match runner {
        Some(runner) => text.replace("\"npm:build\"", &format!("\"{runner}:build\"")),
        None => text.to_owned(),
    }
}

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
    /// One for each entry left out, and one for a file that cannot be read.
    pub problems: Vec<Problem>,
}

/// Reads the file, which may have comments, trailing commas and a byte order
/// mark. Each mistake says where it is in `text`.
#[cfg(test)]
pub(crate) fn parse(text: &str) -> Parsed {
    parse_with(text, &[])
}

/// [`parse`], for a window whose extensions bring the debuggers `extension_adapters`: a
/// configuration may name one of them besides the adapters of Vireo's own.
pub(crate) fn parse_with(text: &str, extension_adapters: &[String]) -> Parsed {
    let found = entries_in(text, "configurations", "launch configurations");
    let mut parsed = Parsed {
        configs: Vec::new(),
        problems: found.problems,
    };
    let mut names = HashSet::new();
    for node in &found.items {
        match entry(&found.clean, node, extension_adapters) {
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

fn entry(clean: &str, node: &Node, extension_adapters: &[String]) -> Result<LaunchConfig, Located> {
    let mut config: LaunchConfig = read_entry(clean, node)?;
    let trimmed = config.name.trim().to_owned();
    config.name = trimmed;
    if config.name.is_empty() {
        return Err(Located::new(node.place("name"), "the name is empty"));
    }
    if config
        .adapter
        .as_ref()
        .is_some_and(|name| extension_adapters.contains(name))
    {
        return Ok(config);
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
    fn the_launch_file_is_where_the_project_keeps_it() {
        let dir = tempfile::tempdir().expect("a folder");
        let expected = dir.path().join(".vireo").join(FILE);
        assert_eq!(launch_file(dir.path()).expect("a path"), expected);
        std::fs::create_dir_all(dir.path().join(".vireo")).expect("a folder");
        std::fs::write(&expected, "{}").expect("a file");
        assert_eq!(launch_file(dir.path()).expect("a path"), expected);
    }

    #[cfg(unix)]
    #[test]
    fn a_launch_file_that_is_a_link_out_of_the_folder_is_not_written() {
        let outer = tempfile::tempdir().expect("a folder");
        let project = outer.path().join("project");
        let elsewhere = outer.path().join("elsewhere");
        std::fs::create_dir_all(project.join(".vireo")).expect("a folder");
        std::fs::create_dir_all(&elsewhere).expect("a folder");
        let file = project.join(".vireo").join(FILE);

        // A link to a file that is not there yet, and one to a file that is.
        let target = elsewhere.join("created.json");
        std::os::unix::fs::symlink(&target, &file).expect("a link");
        assert!(launch_file(&project).is_err());
        std::fs::remove_file(&file).expect("removed");
        std::fs::write(elsewhere.join("existing.json"), "{}").expect("a file");
        std::os::unix::fs::symlink(elsewhere.join("existing.json"), &file).expect("a link");
        assert!(launch_file(&project).is_err());
        std::fs::remove_file(&file).expect("removed");

        // The folder of the file, as a link.
        std::fs::remove_dir(project.join(".vireo")).expect("removed");
        std::os::unix::fs::symlink(&elsewhere, project.join(".vireo")).expect("a link");
        assert!(launch_file(&project).is_err());
        assert!(!target.exists());

        // A link that stays inside the folder is the project's own business.
        std::fs::remove_file(project.join(".vireo")).expect("removed");
        std::fs::create_dir_all(project.join("settings")).expect("a folder");
        std::os::unix::fs::symlink(project.join("settings"), project.join(".vireo"))
            .expect("a link");
        assert!(launch_file(&project).is_ok());
    }

    #[test]
    fn an_adapter_of_an_extension_is_known_only_when_the_extension_is() {
        let text = r#"{ "configurations": [{ "name": "Run", "adapter": "dart" }] }"#;

        assert_eq!(parse(text).configs.len(), 0);
        assert_eq!(parse(text).problems.len(), 1);
        let parsed = parse_with(text, &["dart".to_owned()]);
        assert_eq!(parsed.configs.len(), 1);
        assert_eq!(parsed.problems.len(), 0);
    }

    #[test]
    fn a_starting_point_of_an_extension_is_written_with_its_name_and_adapter_first() {
        let body = serde_json::json!({
            "toolArgs": ["--enable-asserts"],
            "program": "${workspaceFolder}/bin/main.dart",
            "adapter": "dart",
            "name": "Debug Dart"
        });
        let text = entry_text(body.as_object().expect("a table"));

        assert_eq!(
            text,
            "{\n    \"name\": \"Debug Dart\",\n    \"adapter\": \"dart\",\n    \"program\": \"${workspaceFolder}/bin/main.dart\",\n    \"toolArgs\": [\n      \"--enable-asserts\"\n    ]\n}"
        );
        let parsed = parse_with(
            &format!("{{ \"configurations\": [{text}] }}"),
            &["dart".to_owned()],
        );
        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
    }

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
            "the adapter \"gdb\" is not one of codelldb, lldb-dap, debugpy, js-debug, java and delve"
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

    #[test]
    fn every_starting_point_is_a_configuration_of_its_own() {
        let mut names = HashSet::new();
        for template in &TEMPLATES {
            let parsed = parse(&format!("{{ \"configurations\": [{}] }}", template.text));

            assert_eq!(parsed.problems, Vec::<Problem>::new(), "{}", template.label);
            assert_eq!(parsed.configs.len(), 1, "{}", template.label);
            assert!(names.insert(parsed.configs[0].name.clone()));
        }
    }

    #[test]
    fn the_build_of_a_starting_point_is_the_task_of_the_manager_the_project_uses() {
        let compiled = TEMPLATES
            .iter()
            .find(|template| template.label.contains("compiled"))
            .expect("the compiled TypeScript starting point");
        let wanted = |runner| {
            let text = fit_template(compiled.text, runner);
            let parsed = parse(&format!("{{ \"configurations\": [{text}] }}"));
            assert_eq!(parsed.problems, Vec::<Problem>::new());
            parsed.configs[0].pre_launch_task.clone()
        };

        assert_eq!(wanted(None).as_deref(), Some("npm:build"));
        assert_eq!(wanted(Some("npm")).as_deref(), Some("npm:build"));
        assert_eq!(wanted(Some("pnpm")).as_deref(), Some("pnpm:build"));
        assert_eq!(wanted(Some("yarn")).as_deref(), Some("yarn:build"));
        // What does not build is as it was.
        assert_eq!(
            fit_template(TEMPLATES[0].text, Some("pnpm")),
            TEMPLATES[0].text
        );
    }

    #[test]
    fn a_starting_point_goes_first_in_the_starter_file_and_keeps_its_comments() {
        let node = &TEMPLATES[0];

        let added = add_configuration(TEMPLATE, node.text).expect("a list to add to");

        let parsed = parse(&added);
        assert_eq!(parsed.problems, Vec::<Problem>::new());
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
        let python = TEMPLATES[5].text;
        let plain =
            "{ \"configurations\": [\n        { \"name\": \"a\", \"program\": \"a.js\" }\n    ] }";
        let trailing = "{ \"configurations\": [\n        { \"name\": \"a\", \"program\": \"a.js\" }, // one\n    ] }";

        let after_plain = add_configuration(plain, node).expect("added");
        let after_trailing = add_configuration(trailing, node).expect("added");
        let twice = add_configuration(&after_plain, python).expect("added");

        for text in [&after_plain, &after_trailing, &twice] {
            assert_eq!(parse(text).problems, Vec::<Problem>::new(), "{text}");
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
