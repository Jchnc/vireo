//! The JSON Schema of `.vireo/launch.json`, which the JSON language server completes and checks
//! it with: the keys every configuration takes, and for each debugger an extension declares its
//! name under `adapter`, the attributes it declares for its configurations and the
//! configurations to start from as snippets.

use serde_json::{Value, json};

use crate::extensions::DebuggerSpec;

/// The adapters of Vireo's own, which `adapter` names, with what each debugs.
const BUILT_IN: [(&str, &str); 6] = [
    ("codelldb", "CodeLLDB: Rust, C and C++"),
    ("lldb-dap", "LLDB DAP: Rust, C and C++"),
    ("debugpy", "debugpy: Python"),
    ("js-debug", "js-debug: JavaScript and TypeScript"),
    ("java", "Java and Kotlin"),
    ("delve", "Delve: Go"),
];

/// The schema of the launch file, for the adapters of Vireo and those of `debuggers`.
pub(crate) fn schema(debuggers: &[DebuggerSpec]) -> Value {
    let mut adapters: Vec<Value> = BUILT_IN
        .iter()
        .map(|(name, what)| json!({ "const": name, "description": what }))
        .collect();
    adapters.extend(debuggers.iter().map(|spec| {
        json!({
            "const": spec.debugger.kind,
            "description": format!("{}, from {}", spec.debugger.label, spec.name),
        })
    }));
    adapters.push(json!({ "type": "string" }));

    let mut configuration = json!({
        "type": "object",
        "required": ["name"],
        "properties": common_properties(&adapters),
    });
    let snippets: Vec<Value> = debuggers
        .iter()
        .flat_map(|spec| {
            spec.debugger.configurations.iter().map(|configuration| {
                json!({
                    "label": configuration.label,
                    "description": configuration.description,
                    "body": configuration.body,
                })
            })
        })
        .collect();
    if !snippets.is_empty() {
        configuration["defaultSnippets"] = Value::Array(snippets);
    }
    let attributes: Vec<Value> = debuggers
        .iter()
        .filter(|spec| !spec.debugger.attributes.is_empty())
        .map(|spec| {
            let kind = &spec.debugger.kind;
            json!({
                "if": {
                    "anyOf": [
                        { "properties": { "adapter": { "const": kind } }, "required": ["adapter"] },
                        { "properties": { "type": { "const": kind } }, "required": ["type"] }
                    ]
                },
                "then": spec.debugger.attributes_schema()
            })
        })
        .collect();
    if !attributes.is_empty() {
        configuration["allOf"] = Value::Array(attributes);
    }

    json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "Vireo launch configurations",
        // The file holds comments and trailing commas, which Vireo reads.
        "allowComments": true,
        "allowTrailingCommas": true,
        "type": "object",
        "properties": {
            "configurations": {
                "type": "array",
                "description": "What \"Run and Debug\" lists. F5 starts the one that is chosen.",
                "items": { "$ref": "#/definitions/configuration" }
            }
        },
        "definitions": { "configuration": configuration }
    })
}

/// The keys every configuration takes, with `adapters` as the values of `adapter` and `type`.
fn common_properties(adapters: &[Value]) -> Value {
    json!({
        "name": {
            "type": "string",
            "description": "What the list of configurations shows. Different for each configuration."
        },
        "adapter": {
            "description": "The debug adapter to use. Chosen by the program when left out.",
            "anyOf": adapters
        },
        "type": {
            "description": "The same as `adapter`.",
            "anyOf": adapters
        },
        "request": {
            "enum": ["launch", "attach"],
            "default": "launch",
            "description": "Whether to start the program or to join one that runs already."
        },
        "program": {
            "type": "string",
            "description": "The executable, or for Python and Node the script. `${workspaceFolder}` stands for the folder that is open."
        },
        "args": {
            "type": "array",
            "items": { "type": "string" },
            "description": "Words passed to the program."
        },
        "cwd": {
            "type": "string",
            "description": "The folder the program runs in; the project's by default."
        },
        "env": {
            "type": "object",
            "additionalProperties": { "type": "string" },
            "description": "Environment variables to add."
        },
        "preLaunchTask": {
            "type": "string",
            "description": "The key or the name of a task to run first, and wait for."
        },
        "stopOnEntry": {
            "type": "boolean",
            "description": "Whether to stop at the program's first line."
        },
        "console": {
            "enum": ["internalConsole", "integratedTerminal", "externalTerminal"],
            "description": "Where the program's input and output are: the debug console, or a terminal to type to."
        },
        "adapterPath": {
            "type": "string",
            "description": "The adapter's executable, when it is not on the PATH."
        },
        "mode": {
            "enum": ["debug", "test", "exec"],
            "description": "For Go (`delve`): build and debug the package in `program` (the default), debug its tests, or run a program that is built already."
        },
        "buildFlags": {
            "type": ["string", "array"],
            "items": { "type": "string" },
            "description": "For Go (`delve`): flags for the build, such as `-race` or `-tags=integration`."
        },
        "runtime": {
            "enum": ["deno"],
            "description": "For `js-debug`: a runtime other than Node that `program` is run with. Deno runs `deno run --allow-all` unless `runtimeArgs` says otherwise."
        },
        "runtimeArgs": {
            "type": "array",
            "items": { "type": "string" },
            "description": "For `js-debug`: the arguments of the runtime before the program. With no `program`, they say what to run: `[\"--test\", \"test/\"]` debugs Node's test runner."
        },
        "pid": {
            "type": "integer",
            "description": "The process to attach to."
        },
        "host": {
            "type": "string",
            "description": "The host of the program to attach to; this machine by default."
        },
        "port": {
            "type": "integer",
            "description": "The port of the program to attach to."
        }
    })
}

#[cfg(test)]
mod tests {
    use vireo_extensions::DebuggerContribution;

    use super::*;

    fn spec(debugger: Value) -> DebuggerSpec {
        DebuggerSpec {
            extension: "acme.dart".to_owned(),
            name: "Dart Tools".to_owned(),
            dir: std::path::PathBuf::from("/extensions/acme.dart"),
            debugger: serde_json::from_value::<DebuggerContribution>(debugger).expect("a debugger"),
        }
    }

    #[test]
    fn the_schema_of_vireos_own_adapters_stands_alone() {
        let schema = schema(&[]);
        let configuration = &schema["definitions"]["configuration"];
        assert_eq!(configuration["required"], json!(["name"]));
        let adapters = configuration["properties"]["adapter"]["anyOf"]
            .as_array()
            .expect("adapters");
        assert_eq!(adapters.len(), BUILT_IN.len() + 1);
        assert!(configuration.get("allOf").is_none());
        assert!(configuration.get("defaultSnippets").is_none());
    }

    #[test]
    fn the_attributes_of_a_go_configuration_are_declared() {
        let schema = schema(&[]);
        let properties = &schema["definitions"]["configuration"]["properties"];
        assert_eq!(properties["mode"]["enum"], json!(["debug", "test", "exec"]));
        assert_eq!(properties["buildFlags"]["type"], json!(["string", "array"]));
        for key in ["program", "args", "env", "cwd", "stopOnEntry"] {
            assert!(properties.get(key).is_some(), "{key}");
        }
    }

    #[test]
    fn a_debugger_of_an_extension_adds_its_name_its_attributes_and_its_snippets() {
        let dart = spec(json!({
            "type": "dart",
            "label": "Dart",
            "program": "dart",
            "attributes": [
                { "name": "toolArgs", "type": "array", "description": "Arguments for the tool." }
            ],
            "configurations": [
                {
                    "label": "Dart: launch",
                    "description": "Runs a file.",
                    "body": { "name": "Debug Dart", "type": "dart", "program": "${workspaceFolder}/bin/main.dart" }
                }
            ]
        }));
        let schema = schema(&[dart]);
        let configuration = &schema["definitions"]["configuration"];
        let names: Vec<&str> = configuration["properties"]["adapter"]["anyOf"]
            .as_array()
            .expect("adapters")
            .iter()
            .filter_map(|adapter| adapter["const"].as_str())
            .collect();
        assert!(names.contains(&"dart") && names.contains(&"codelldb"));
        let rule = &configuration["allOf"][0];
        assert_eq!(rule["then"]["properties"]["toolArgs"]["type"], "array");
        assert_eq!(
            rule["if"]["anyOf"][0]["properties"]["adapter"]["const"],
            "dart"
        );
        assert_eq!(configuration["defaultSnippets"][0]["label"], "Dart: launch");
        assert_eq!(configuration["defaultSnippets"][0]["body"]["type"], "dart");
    }
}
