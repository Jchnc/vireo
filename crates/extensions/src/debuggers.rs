//! Debug adapters an extension adds: how to start each one, which attributes its launch
//! configurations take, and the configurations to start from. Vireo reads them without running
//! any script; the debug view treats the adapter like any other.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// How Vireo reaches the adapter once it is running.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DebuggerConnection {
    /// Over the adapter's standard input and output.
    #[default]
    Stdio,
    /// Over a local port: Vireo picks a free one and writes it where `{port}` stands in the
    /// arguments. What the program prints goes to the terminal that Vireo opens for it.
    Tcp,
    /// Like `tcp`, for an adapter that reports the output of the program itself; what the
    /// process prints is its own, and goes to the log.
    Server,
}

/// What a debugger takes a different value of on one platform.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DebuggerVariant {
    /// The executable on this platform.
    #[serde(default)]
    pub program: Option<String>,
    /// The arguments on this platform; they replace the debugger's own.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// Environment variables added to the debugger's own on this platform.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// Which request an attribute belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AttributeRequest {
    /// Only when a configuration starts the program.
    Launch,
    /// Only when it joins a program that runs already.
    Attach,
}

/// What an attribute holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AttributeKind {
    /// Text.
    #[default]
    String,
    /// A number, whole or not.
    Number,
    /// `true` or `false`.
    Boolean,
    /// A list of texts.
    Array,
    /// A table of values.
    Object,
}

impl AttributeKind {
    /// The JSON Schema type of the value.
    fn schema_type(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Number => "number",
            Self::Boolean => "boolean",
            Self::Array => "array",
            Self::Object => "object",
        }
    }
}

/// An attribute launch.json takes for this debugger: what completion offers and validation
/// checks, and what the person reads when pointing at it.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DebuggerAttribute {
    /// The key in launch.json, such as `program`.
    pub name: String,
    /// What it holds; text when left out.
    #[serde(default, rename = "type")]
    pub kind: AttributeKind,
    /// What it is for, as one or two sentences.
    pub description: String,
    /// The value used when it is left out, which completion inserts. Of the type above.
    #[serde(default)]
    pub default: Option<Value>,
    /// Whether a configuration must have it.
    #[serde(default)]
    pub required: bool,
    /// The values it may have, for a text that is one of a few.
    #[serde(default)]
    pub choices: Vec<String>,
    /// The request it applies to; both when left out.
    #[serde(default)]
    pub request: Option<AttributeRequest>,
}

/// A configuration to start from, which "Add Launch Configuration" offers and launch.json
/// completes as a snippet.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DebuggerConfiguration {
    /// What the list shows, such as `Dart: launch a program`.
    pub label: String,
    /// What it is for, under the label.
    #[serde(default)]
    pub description: Option<String>,
    /// The entry as launch.json writes it: a table with a `name` and the attributes; its
    /// `adapter` is the debugger's type when left out. `${workspaceFolder}` stands for the
    /// folder that is open.
    #[schemars(with = "BTreeMap<String, Value>")]
    pub body: Map<String, Value>,
}

/// A debug adapter the extension adds. Configurations name it by its `type`, as the `adapter`
/// of an entry of launch.json.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DebuggerContribution {
    /// What launch.json names it by: lowercase letters, digits and `-`. Must not be one of
    /// Vireo's own adapters (`codelldb`, `lldb-dap`, `debugpy`, `js-debug`, `java`).
    #[serde(rename = "type")]
    pub kind: String,
    /// The name shown to people.
    pub label: String,
    /// The languages whose programs it debugs, as Vireo names them, such as `Dart`.
    #[serde(default)]
    pub languages: Vec<String>,
    /// The executable that is the adapter. A path that starts inside the extension's folder is
    /// run from there; a name is looked for on the `PATH`. Running one needs the `process`
    /// permission. Without it, `address` says where an adapter that runs already listens.
    #[serde(default)]
    pub program: Option<String>,
    /// Its arguments. `{port}` is replaced with the port to listen on, `${extensionFolder}` with
    /// the folder of the extension.
    #[serde(default)]
    pub args: Vec<String>,
    /// How Vireo talks to it; over standard input and output when left out.
    #[serde(default)]
    pub connection: DebuggerConnection,
    /// Where an adapter that runs already listens, as `host:port`. Nothing is started. An adapter on
    /// another computer than this one needs the `network` permission.
    #[serde(default)]
    pub address: Option<String>,
    /// Environment variables for the adapter.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// What differs on Windows.
    #[serde(default)]
    pub windows: Option<DebuggerVariant>,
    /// What differs on Linux.
    #[serde(default)]
    pub linux: Option<DebuggerVariant>,
    /// What differs on macOS.
    #[serde(default)]
    pub macos: Option<DebuggerVariant>,
    /// The attributes of its configurations beyond those every debugger takes (`name`, `type`,
    /// `request`, `program`, `args`, `cwd`, `env`, `stopOnEntry`, `preLaunchTask`).
    #[serde(default)]
    pub attributes: Vec<DebuggerAttribute>,
    /// Configurations to start from.
    #[serde(default)]
    pub configurations: Vec<DebuggerConfiguration>,
}

/// Something that happened in a debugging session of one of the extension's debuggers, which
/// its script may listen for with `vireo.debug.on`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugEvent {
    /// The session began.
    Started {
        /// The debugger's type.
        kind: String,
        /// The name of the configuration.
        name: String,
        /// Whether it joined a program that ran already, instead of starting it.
        attach: bool,
    },
    /// The program stopped, at a breakpoint or a step or for another reason.
    Stopped {
        /// Why, as the adapter says: `breakpoint`, `step`, `exception`, ...
        reason: String,
        /// More about it, when the adapter says.
        description: Option<String>,
        /// The thread, when the adapter says which.
        thread: Option<i64>,
        /// Where the thread is, once its stack was read, when the code is a file.
        location: Option<StopLocation>,
    },
    /// The session is over.
    Terminated,
    /// An event of the adapter that Vireo has no use for itself, such as one of its own kind.
    Adapter {
        /// The name of the event.
        name: String,
        /// What it carries.
        body: Value,
    },
}

/// Where a stopped program is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopLocation {
    /// The file.
    pub file: String,
    /// The line, counted from 1.
    pub line: u32,
    /// The column, counted from 1.
    pub column: u32,
}

/// The names of Vireo's own adapters, which an extension's debugger cannot take.
pub const RESERVED_TYPES: [&str; 9] = [
    "codelldb", "lldb", "lldb-dap", "debugpy", "python", "js-debug", "node", "java", "kotlin",
];

/// How to start an adapter on this platform, with the placeholders still in the arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterLaunch {
    /// The executable as written in the manifest.
    pub program: Option<String>,
    /// Its arguments.
    pub args: Vec<String>,
    /// Environment variables.
    pub env: Vec<(String, String)>,
}

impl DebuggerContribution {
    /// How to start the adapter on the platform Vireo runs on: the manifest's values with those
    /// of the platform laid over them.
    pub fn launch(&self) -> AdapterLaunch {
        let variant = if cfg!(windows) {
            self.windows.as_ref()
        } else if cfg!(target_os = "macos") {
            self.macos.as_ref()
        } else {
            self.linux.as_ref()
        };
        self.launch_with(variant)
    }

    fn launch_with(&self, variant: Option<&DebuggerVariant>) -> AdapterLaunch {
        let mut env = self.env.clone();
        env.extend(variant.into_iter().flat_map(|v| v.env.clone()));
        AdapterLaunch {
            program: variant
                .and_then(|variant| variant.program.clone())
                .or_else(|| self.program.clone()),
            args: variant
                .and_then(|variant| variant.args.clone())
                .unwrap_or_else(|| self.args.clone()),
            env: env.into_iter().collect(),
        }
    }

    /// Whether the debugger runs a program of its own, which is what the `process` permission
    /// is for.
    pub fn runs_a_program(&self) -> bool {
        self.program.is_some()
            || [&self.windows, &self.linux, &self.macos]
                .into_iter()
                .flatten()
                .any(|variant| variant.program.is_some())
    }

    /// The JSON Schema of one configuration of this debugger, as launch.json is checked and
    /// completed by it: the attributes it declares besides the ones every debugger takes.
    pub fn attributes_schema(&self) -> Value {
        let mut properties = Map::new();
        let (mut always, mut launching, mut attaching) = (Vec::new(), Vec::new(), Vec::new());
        for attribute in &self.attributes {
            let mut property = Map::new();
            property.insert("type".to_owned(), json!(attribute.kind.schema_type()));
            property.insert("description".to_owned(), json!(attribute.description));
            if let Some(default) = &attribute.default {
                property.insert("default".to_owned(), default.clone());
            }
            if !attribute.choices.is_empty() {
                property.insert("enum".to_owned(), json!(attribute.choices));
            }
            if attribute.kind == AttributeKind::Array {
                property.insert("items".to_owned(), json!({ "type": "string" }));
            }
            properties.insert(attribute.name.clone(), Value::Object(property));
            if attribute.required {
                match attribute.request {
                    None => always.push(attribute.name.clone()),
                    Some(AttributeRequest::Launch) => launching.push(attribute.name.clone()),
                    Some(AttributeRequest::Attach) => attaching.push(attribute.name.clone()),
                }
            }
        }
        let mut then = json!({ "properties": properties });
        if !always.is_empty() {
            then["required"] = json!(always);
        }
        // A configuration launches unless it says it attaches.
        let attaches =
            json!({ "properties": { "request": { "const": "attach" } }, "required": ["request"] });
        let mut rules = Vec::new();
        if !attaching.is_empty() {
            rules.push(json!({ "if": attaches, "then": { "required": attaching } }));
        }
        if !launching.is_empty() {
            rules.push(json!({ "if": { "not": attaches }, "then": { "required": launching } }));
        }
        if !rules.is_empty() {
            then["allOf"] = Value::Array(rules);
        }
        then
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn debugger(text: &str) -> DebuggerContribution {
        toml::from_str(text).expect("a debugger")
    }

    #[test]
    fn a_platform_lays_its_values_over_the_manifests() {
        let debugger = debugger(
            r#"
            type = "mock"
            label = "Mock"
            program = "mock-dap"
            args = ["--stdio"]
            env = { A = "1", B = "2" }
            [windows]
            program = "bin/mock-dap.exe"
            env = { B = "3" }
            "#,
        );
        let windows = debugger.launch_with(debugger.windows.as_ref());
        assert_eq!(windows.program.as_deref(), Some("bin/mock-dap.exe"));
        assert_eq!(windows.args, ["--stdio"]);
        assert_eq!(
            windows.env,
            [
                ("A".to_owned(), "1".to_owned()),
                ("B".to_owned(), "3".to_owned())
            ]
        );
        let elsewhere = debugger.launch_with(None);
        assert_eq!(elsewhere.program.as_deref(), Some("mock-dap"));
        assert!(debugger.runs_a_program());
    }

    #[test]
    fn attributes_become_the_schema_of_a_configuration() {
        let debugger = debugger(
            r#"
            type = "mock"
            label = "Mock"
            address = "127.0.0.1:4711"
            [[attributes]]
            name = "program"
            description = "The file to run."
            required = true
            [[attributes]]
            name = "mode"
            type = "string"
            description = "How to run it."
            choices = ["fast", "slow"]
            default = "fast"
            [[attributes]]
            name = "flags"
            type = "array"
            description = "Extra flags."
            [[attributes]]
            name = "uri"
            description = "Where the program listens."
            required = true
            request = "attach"
            "#,
        );
        assert!(!debugger.runs_a_program());
        let schema = debugger.attributes_schema();
        assert_eq!(schema["required"], json!(["program"]));
        assert_eq!(
            schema["properties"]["mode"]["enum"],
            json!(["fast", "slow"])
        );
        assert_eq!(schema["properties"]["mode"]["default"], "fast");
        assert_eq!(schema["properties"]["flags"]["items"]["type"], "string");
        // What only attaching needs is asked for only when the configuration attaches.
        assert_eq!(schema["allOf"][0]["then"]["required"], json!(["uri"]));
        assert_eq!(
            schema["allOf"][0]["if"]["properties"]["request"]["const"],
            "attach"
        );
    }

    #[test]
    fn a_configuration_is_a_table() {
        let debugger = debugger(
            r#"
            type = "mock"
            label = "Mock"
            [[configurations]]
            label = "Mock: launch"
            [configurations.body]
            name = "Debug it"
            type = "mock"
            args = ["a"]
            "#,
        );
        let body = &debugger.configurations[0].body;
        assert_eq!(body["name"], "Debug it");
        assert_eq!(body["args"], json!(["a"]));
    }
}
