//! Launch configurations: what to debug and how, as `.vireo/launch.json` writes them, and the
//! arguments each adapter wants for them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::DapError;
use crate::adapter::AdapterKind;
use crate::java;

/// What `${workspaceFolder}` stands for in a configuration.
const FOLDER_VARIABLE: &str = "${workspaceFolder}";

/// How the debugger gets hold of the program.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestKind {
    /// It starts the program.
    #[default]
    Launch,
    /// It joins a program that runs already.
    Attach,
}

/// One entry of the launch file.
///
/// Fields Vireo does not know are handed to the adapter as they are, so the options of each
/// adapter can be written without waiting for a Vireo release.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchConfig {
    /// What the list of configurations shows.
    pub name: String,
    /// The adapter to use: `codelldb`, `lldb-dap`, `debugpy`, `js-debug` or `java`; the one that
    /// suits the program when absent.
    #[serde(default, alias = "type")]
    pub adapter: Option<String>,
    /// Whether to start the program or to attach to one.
    #[serde(default)]
    pub request: RequestKind,
    /// The program to run: an executable, or for Python and Node the script.
    #[serde(default)]
    pub program: Option<String>,
    /// Its arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// The folder it runs in; the project's by default.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Environment variables to add.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// The key or the name of a task to run first, and wait for.
    #[serde(default)]
    pub pre_launch_task: Option<String>,
    /// Whether to stop at the program's first line.
    #[serde(default)]
    pub stop_on_entry: bool,
    /// The adapter's executable, when it is not on the `PATH`.
    #[serde(default)]
    pub adapter_path: Option<String>,
    /// The process to attach to, for the LLDB adapters and for js-debug.
    #[serde(default)]
    pub pid: Option<u32>,
    /// The host of the program to attach to, for `debugpy` and js-debug; this machine by default.
    #[serde(default)]
    pub host: Option<String>,
    /// The port of the program to attach to: the one `debugpy` listens on, or the inspector's
    /// of Node (`node --inspect`).
    #[serde(default)]
    pub port: Option<u16>,
    /// What the adapter is given besides.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl LaunchConfig {
    /// The adapter that debugs `program`, going by its extension.
    pub fn guess_adapter(program: &str) -> AdapterKind {
        let extension = Path::new(program)
            .extension()
            .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        match extension.as_str() {
            "py" => AdapterKind::DebugPy,
            "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" => AdapterKind::JsDebug,
            "java" | "kt" | "kts" | "class" | "jar" => AdapterKind::Jvm,
            _ => AdapterKind::CodeLldb,
        }
    }

    /// Where the program's own input and output are: `internalConsole` for the debug console,
    /// `integratedTerminal` for a terminal of the window, where the program can be typed to,
    /// and `externalTerminal`, which is the same here.
    pub fn console(&self) -> &str {
        self.extra
            .get("console")
            .and_then(Value::as_str)
            .unwrap_or("internalConsole")
    }

    /// The class of a Java program that the configuration names with `mainClass`.
    pub fn main_class(&self) -> Option<&str> {
        self.extra.get("mainClass").and_then(Value::as_str)
    }

    /// This configuration for the Java class `class`, with where the language server says its
    /// classes and libraries are, as the Java debugger takes them.
    #[must_use]
    pub fn for_java_class(mut self, class: &java::MainClass, paths: &java::ClassPaths) -> Self {
        self.extra.insert("mainClass".to_owned(), json!(class.name));
        self.extra
            .insert("projectName".to_owned(), json!(class.project));
        self.extra
            .insert("classPaths".to_owned(), json!(paths.classes));
        self.extra
            .insert("modulePaths".to_owned(), json!(paths.modules));
        self
    }

    /// The adapters to try, in order: the one named, or the ones that suit the program.
    pub fn adapters(&self) -> Result<Vec<AdapterKind>, DapError> {
        if let Some(name) = &self.adapter {
            return AdapterKind::from_name(name)
                .map(|kind| vec![kind])
                .ok_or_else(|| {
                    DapError::Config(format!(
                        "\"{}\": the adapter \"{name}\" is not one of codelldb, lldb-dap, \
                         debugpy, js-debug and java.",
                        self.name
                    ))
                });
        }
        let first = Self::guess_adapter(self.program.as_deref().unwrap_or_default());
        Ok(match first {
            AdapterKind::CodeLldb | AdapterKind::LldbDap => {
                vec![AdapterKind::CodeLldb, AdapterKind::LldbDap]
            }
            only => vec![only],
        })
    }

    /// Replaces `${workspaceFolder}` with `folder` in every text, and makes the program and the
    /// folder to run in absolute, from `folder`.
    #[must_use]
    pub fn resolved(mut self, folder: &Path) -> Self {
        let root = folder.display().to_string();
        let expand = |text: &str| text.replace(FOLDER_VARIABLE, &root);
        let absolute = |text: &str| {
            let expanded = expand(text);
            let path = PathBuf::from(&expanded);
            let written_as_path = expanded.contains(['/', '\\']) || expanded.starts_with('.');
            if path.is_relative() && written_as_path {
                folder.join(path).display().to_string()
            } else {
                expanded
            }
        };
        self.program = self.program.as_deref().map(absolute);
        self.cwd = Some(self.cwd.as_deref().map_or_else(|| root.clone(), absolute));
        self.args = self.args.iter().map(|arg| expand(arg)).collect();
        self.env = self
            .env
            .iter()
            .map(|(name, value)| (name.clone(), expand(value)))
            .collect();
        self.adapter_path = self.adapter_path.as_deref().map(expand);
        self
    }

    /// Where the program's own debug server listens, for a Python program that is attached
    /// to: `debugpy --listen` speaks the protocol itself, so no adapter is started for it.
    pub fn server_address(&self) -> Option<(String, u16)> {
        let python = self.adapters().ok()? == [AdapterKind::DebugPy];
        let port = self
            .port
            .filter(|_| python && self.request == RequestKind::Attach)?;
        let host = self.host.as_deref().unwrap_or("127.0.0.1");
        Some((host.to_owned(), port))
    }

    /// The arguments of Vireo's debugger of the Java virtual machine, which `arguments` has
    /// started with the fields the configuration has besides: to launch, the class to run and
    /// where its classes are, or to attach, the port.
    fn jvm_arguments(&self, mut arguments: Map<String, Value>) -> Result<Value, DapError> {
        let missing = |what: &str| {
            Err(DapError::Config(format!(
                "\"{}\" has no {what}, which {} needs.",
                self.name,
                AdapterKind::Jvm.label()
            )))
        };
        arguments.insert("name".to_owned(), json!(self.name));
        arguments.insert("type".to_owned(), json!("java"));
        match self.request {
            RequestKind::Launch => {
                if !self.extra.contains_key("mainClass") {
                    return missing("mainClass");
                }
                arguments.insert("request".to_owned(), json!("launch"));
                arguments.insert("args".to_owned(), json!(self.args));
                arguments.insert("cwd".to_owned(), json!(self.cwd));
                arguments.insert("env".to_owned(), json!(self.env));
                arguments.insert("stopOnEntry".to_owned(), json!(self.stop_on_entry));
                arguments.insert("console".to_owned(), json!(self.console()));
            }
            RequestKind::Attach => {
                let Some(port) = self.port else {
                    return missing("port");
                };
                arguments.insert("request".to_owned(), json!("attach"));
                arguments.insert(
                    "hostName".to_owned(),
                    json!(self.host.as_deref().unwrap_or("127.0.0.1")),
                );
                arguments.insert("port".to_owned(), json!(port));
            }
        }
        Ok(Value::Object(arguments))
    }

    /// The arguments of the Java debugger plugin, which `arguments` has started with the fields
    /// the configuration has besides: to launch, the class to run, or to attach, the port.
    fn java_arguments(&self, mut arguments: Map<String, Value>) -> Result<Value, DapError> {
        let missing = |what: &str| {
            Err(DapError::Config(format!(
                "\"{}\" has no {what}, which Java Debug needs.",
                self.name
            )))
        };
        arguments.insert("name".to_owned(), json!(self.name));
        arguments.insert("type".to_owned(), json!("java"));
        match self.request {
            RequestKind::Launch => {
                // The class is named, or worked out from the file by the editor.
                if !self.extra.contains_key("mainClass") {
                    return missing("mainClass");
                }
                arguments.insert("request".to_owned(), json!("launch"));
                arguments.insert("args".to_owned(), json!(java::arguments_text(&self.args)));
                arguments.insert("cwd".to_owned(), json!(self.cwd));
                arguments.insert("env".to_owned(), json!(self.env));
                arguments.insert("stopOnEntry".to_owned(), json!(self.stop_on_entry));
                arguments.insert("console".to_owned(), json!(self.console()));
            }
            RequestKind::Attach => {
                let Some(port) = self.port else {
                    return missing("port");
                };
                arguments.insert("request".to_owned(), json!("attach"));
                let host = self.host.as_deref().unwrap_or("127.0.0.1");
                arguments.insert("hostName".to_owned(), json!(host));
                arguments.insert("port".to_owned(), json!(port));
            }
        }
        Ok(Value::Object(arguments))
    }

    /// The arguments of the `launch` or `attach` request of an adapter that Vireo has no
    /// knowledge of: the fields of the entry, as it was written, under their own names, `type`
    /// being `kind`. Whatever the entry left out is left out.
    pub fn passthrough_arguments(&self, kind: &str) -> Value {
        let mut arguments = self.extra.clone();
        let mut set = |key: &str, value: Value| {
            arguments.insert(key.to_owned(), value);
        };
        set("name", json!(self.name));
        set("type", json!(kind));
        set(
            "request",
            json!(match self.request {
                RequestKind::Launch => "launch",
                RequestKind::Attach => "attach",
            }),
        );
        if let Some(program) = &self.program {
            set("program", json!(program));
        }
        if !self.args.is_empty() {
            set("args", json!(self.args));
        }
        if let Some(cwd) = &self.cwd {
            set("cwd", json!(cwd));
        }
        if !self.env.is_empty() {
            set("env", json!(self.env));
        }
        if self.stop_on_entry {
            set("stopOnEntry", json!(true));
        }
        if let Some(pid) = self.pid {
            set("pid", json!(pid));
        }
        if let Some(host) = &self.host {
            set("host", json!(host));
        }
        if let Some(port) = self.port {
            set("port", json!(port));
        }
        Value::Object(arguments)
    }

    /// The arguments of the `launch` or `attach` request for `adapter`.
    pub fn arguments(&self, adapter: AdapterKind) -> Result<Value, DapError> {
        let missing = |what: &str| {
            Err(DapError::Config(format!(
                "\"{}\" has no {what}, which {} needs.",
                self.name,
                adapter.label()
            )))
        };
        let mut arguments = self.extra.clone();
        match adapter {
            AdapterKind::Jvm => return self.jvm_arguments(arguments),
            AdapterKind::JavaDebug => return self.java_arguments(arguments),
            _ => {}
        }
        let mut set = |key: &str, value: Value| {
            arguments.insert(key.to_owned(), value);
        };
        set("name", json!(self.name));
        match (adapter, self.request) {
            (_, RequestKind::Launch) => {
                // A Python program may be a module, which is run as `python -m`.
                let module = adapter == AdapterKind::DebugPy && self.extra.contains_key("module");
                match &self.program {
                    Some(program) => set("program", json!(program)),
                    None if module => {}
                    None => return missing("program"),
                }
                set("args", json!(self.args));
                set("cwd", json!(self.cwd));
                set("stopOnEntry", json!(self.stop_on_entry));
                match adapter {
                    AdapterKind::CodeLldb => {
                        set("type", json!("lldb"));
                        set("request", json!("launch"));
                        set("env", json!(self.env));
                        // CodeLLDB runs the program in a terminal unless it is told not to.
                        set("console", json!(self.console()));
                    }
                    AdapterKind::LldbDap => set("env", json!(env_list(&self.env))),
                    AdapterKind::DebugPy => {
                        set("type", json!("python"));
                        set("request", json!("launch"));
                        set("env", json!(self.env));
                        set("console", json!(self.console()));
                    }
                    AdapterKind::JsDebug => {
                        set("type", json!("pwa-node"));
                        set("request", json!("launch"));
                        set("env", json!(self.env));
                        set("console", json!(self.console()));
                    }
                    AdapterKind::Jvm | AdapterKind::JavaDebug => {
                        unreachable!("Java is read by its own functions")
                    }
                }
            }
            (AdapterKind::DebugPy, RequestKind::Attach) => {
                // The program's own debug server is reached directly, by `server_address`.
                if self.port.is_none() {
                    return missing("port");
                }
                set("type", json!("python"));
                set("request", json!("attach"));
            }
            (AdapterKind::JsDebug, RequestKind::Attach) => {
                if self.port.is_none() && self.pid.is_none() {
                    return missing("port or pid");
                }
                set("type", json!("pwa-node"));
                set("request", json!("attach"));
                set("cwd", json!(self.cwd));
                if let Some(port) = self.port {
                    set("port", json!(port));
                    set(
                        "address",
                        json!(self.host.as_deref().unwrap_or("127.0.0.1")),
                    );
                }
                if let Some(pid) = self.pid {
                    set("processId", json!(pid.to_string()));
                }
            }
            (_, RequestKind::Attach) => {
                let Some(pid) = self.pid else {
                    return missing("pid");
                };
                set("type", json!("lldb"));
                set("request", json!("attach"));
                set("pid", json!(pid));
            }
        }
        Ok(Value::Object(arguments))
    }
}

/// The environment as `NAME=value` texts, which `lldb-dap` reads.
fn env_list(env: &BTreeMap<String, String>) -> Vec<String> {
    env.iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(json: &str) -> LaunchConfig {
        serde_json::from_str(json).expect("a configuration")
    }

    #[test]
    fn an_adapter_of_an_extension_gets_the_entry_as_it_was_written() {
        let entry = config(
            r#"{"name": "Run", "adapter": "dart", "program": "bin/main.dart",
                "args": ["a"], "toolArgs": ["--enable-asserts"], "request": "attach",
                "port": 8181}"#,
        )
        .resolved(Path::new("/work"));

        let mut arguments = entry.passthrough_arguments("dart");
        let program = arguments["program"].as_str().expect("a program").to_owned();
        assert!(Path::new(&program).starts_with("/work") && program.ends_with("main.dart"));
        arguments["program"] = json!("main.dart");
        assert_eq!(
            arguments,
            json!({
                "name": "Run",
                "type": "dart",
                "request": "attach",
                "program": "main.dart",
                "args": ["a"],
                "cwd": "/work",
                "toolArgs": ["--enable-asserts"],
                "port": 8181,
            })
        );
        // What the entry says nothing of is not made up.
        let bare = config(r#"{"name": "Run", "adapter": "dart"}"#).passthrough_arguments("dart");
        assert!(bare.get("env").is_none() && bare.get("stopOnEntry").is_none());
    }

    #[test]
    fn a_configuration_is_read_with_the_names_other_editors_use() {
        let config = config(
            r#"{"name": "Run", "type": "lldb", "program": "target/debug/app",
                "preLaunchTask": "cargo: build", "stopOnEntry": true,
                "sourceLanguages": ["rust"]}"#,
        );

        assert_eq!(config.adapter.as_deref(), Some("lldb"));
        assert_eq!(config.pre_launch_task.as_deref(), Some("cargo: build"));
        assert!(config.stop_on_entry);
        assert_eq!(config.extra["sourceLanguages"], json!(["rust"]));
        assert_eq!(config.request, RequestKind::Launch);
    }

    #[test]
    fn the_folder_is_filled_in_and_relative_paths_start_from_it() {
        let resolved = config(
            r#"{"name": "Run", "program": "target/debug/app",
                "args": ["${workspaceFolder}/data"], "env": {"ROOT": "${workspaceFolder}"}}"#,
        )
        .resolved(Path::new("/work/demo"));

        let program = Path::new(resolved.program.as_deref().unwrap_or_default());
        assert!(program.ends_with("target/debug/app"));
        assert!(program.starts_with("/work/demo"));
        assert_eq!(resolved.cwd.as_deref(), Some("/work/demo"));
        assert_eq!(resolved.args, ["/work/demo/data"]);
        assert_eq!(resolved.env["ROOT"], "/work/demo");
        // A bare name is a program on the PATH.
        let bare =
            config(r#"{"name": "x", "program": "python"}"#).resolved(Path::new("/work/demo"));
        assert_eq!(bare.program.as_deref(), Some("python"));
    }

    #[test]
    fn each_adapter_gets_the_arguments_it_reads() {
        let config = config(
            r#"{"name": "Run", "program": "app", "args": ["-v"], "env": {"A": "1"},
                "stopOnEntry": true, "sourceLanguages": ["rust"]}"#,
        );

        let lldb = config.arguments(AdapterKind::CodeLldb).expect("arguments");
        assert_eq!(lldb["type"], "lldb");
        assert_eq!(lldb["env"], json!({"A": "1"}));
        assert_eq!(lldb["sourceLanguages"], json!(["rust"]));
        assert_eq!(lldb["console"], "internalConsole");
        let dap = config.arguments(AdapterKind::LldbDap).expect("arguments");
        assert_eq!(dap["env"], json!(["A=1"]));
        assert_eq!(dap["stopOnEntry"], true);
        let python = config.arguments(AdapterKind::DebugPy).expect("arguments");
        assert_eq!(python["console"], "internalConsole");
    }

    #[test]
    fn a_python_module_is_launched_without_a_program() {
        let module = config(
            r#"{"name": "tests", "adapter": "debugpy", "module": "pytest", "args": ["-v", "t.py"]}"#,
        );
        let arguments = module.arguments(AdapterKind::DebugPy).expect("arguments");
        assert_eq!(arguments["module"], "pytest");
        assert_eq!(arguments["args"], json!(["-v", "t.py"]));
        assert!(arguments.get("program").is_none());
        // Only for Python: another adapter has no module to run.
        let lldb = module.arguments(AdapterKind::CodeLldb);
        assert!(lldb.is_err());
        let neither = config(r#"{"name": "none", "adapter": "debugpy"}"#);
        assert!(neither.arguments(AdapterKind::DebugPy).is_err());
    }

    #[test]
    fn a_java_program_is_launched_by_its_class_with_what_the_language_server_resolved() {
        let config = config(
            r#"{"name": "Tool", "adapter": "java-debug", "mainClass": "app.Tool",
                "args": ["-v", "two words"], "vmArgs": "-Xmx1g", "env": {"A": "1"}}"#,
        );
        assert_eq!(
            config.adapters().expect("adapters"),
            [AdapterKind::JavaDebug]
        );
        let class = java::MainClass {
            name: "app.Tool".to_owned(),
            project: "proj".to_owned(),
            file: None,
        };
        let paths = java::ClassPaths {
            modules: Vec::new(),
            classes: vec!["C:/data/bin".to_owned()],
        };
        let arguments = config
            .for_java_class(&class, &paths)
            .arguments(AdapterKind::JavaDebug)
            .expect("arguments");
        assert_eq!(arguments["type"], "java");
        assert_eq!(arguments["request"], "launch");
        assert_eq!(arguments["mainClass"], "app.Tool");
        assert_eq!(arguments["projectName"], "proj");
        assert_eq!(arguments["classPaths"], json!(["C:/data/bin"]));
        assert_eq!(arguments["modulePaths"], json!([]));
        assert_eq!(arguments["args"], "-v \"two words\"");
        assert_eq!(arguments["vmArgs"], "-Xmx1g");
        assert_eq!(arguments["console"], "internalConsole");
    }

    #[test]
    fn a_java_launch_needs_its_class_and_an_attach_its_port() {
        let launch = config(r#"{"name": "A", "adapter": "java-debug", "program": "src/App.java"}"#);
        let err = launch
            .arguments(AdapterKind::JavaDebug)
            .expect_err("no class");
        assert!(err.to_string().contains("mainClass"), "{err}");
        let attach =
            config(r#"{"name": "A", "adapter": "java-debug", "request": "attach", "port": 5005}"#);
        let arguments = attach.arguments(AdapterKind::JavaDebug).expect("arguments");
        assert_eq!(arguments["request"], "attach");
        assert_eq!(arguments["hostName"], "127.0.0.1");
        assert_eq!(arguments["port"], 5005);
    }

    #[test]
    fn java_and_kotlin_go_to_vireos_own_debugger() {
        for program in [
            "src/App.java",
            "src/App.kt",
            "build/app.jar",
            "out/App.class",
        ] {
            assert_eq!(
                LaunchConfig::guess_adapter(program),
                AdapterKind::Jvm,
                "{program}"
            );
        }
        let launch = config(
            r#"{"name": "App", "adapter": "kotlin", "mainClass": "app.AppKt", "args": ["a b"],
                "classPaths": ["out"], "cwd": "/p", "env": {"A": "1"}}"#,
        );
        assert_eq!(launch.adapters().expect("adapters"), [AdapterKind::Jvm]);
        let arguments = launch.arguments(AdapterKind::Jvm).expect("arguments");
        assert_eq!(arguments["request"], "launch");
        assert_eq!(arguments["mainClass"], "app.AppKt");
        // The words stay words: the debugger starts the program itself.
        assert_eq!(arguments["args"], json!(["a b"]));
        assert_eq!(arguments["classPaths"], json!(["out"]));
        assert_eq!(arguments["console"], "internalConsole");
        let nameless = config(r#"{"name": "A", "adapter": "java", "program": "src/App.java"}"#);
        let err = nameless.arguments(AdapterKind::Jvm).expect_err("no class");
        assert!(err.to_string().contains("mainClass"), "{err}");
        let attach = config(
            r#"{"name": "A", "adapter": "java", "request": "attach", "port": 5005, "host": "box"}"#,
        );
        let arguments = attach.arguments(AdapterKind::Jvm).expect("arguments");
        assert_eq!(arguments["hostName"], "box");
        assert_eq!(arguments["port"], 5005);
    }

    #[test]
    fn attaching_needs_what_the_adapter_attaches_by() {
        let lldb = config(r#"{"name": "A", "request": "attach", "pid": 42}"#);
        assert_eq!(
            lldb.arguments(AdapterKind::LldbDap).expect("arguments")["pid"],
            42
        );
        assert!(lldb.arguments(AdapterKind::DebugPy).is_err());
        let python =
            config(r#"{"name": "A", "type": "debugpy", "request": "attach", "port": 5678}"#);
        let arguments = python.arguments(AdapterKind::DebugPy).expect("arguments");
        assert_eq!(arguments["request"], "attach");
        assert_eq!(
            python.server_address(),
            Some(("127.0.0.1".to_owned(), 5678))
        );
        assert!(
            config(r#"{"name": "A"}"#)
                .arguments(AdapterKind::CodeLldb)
                .is_err()
        );
    }

    #[test]
    fn node_programs_go_to_js_debug_with_the_options_it_reads() {
        let config = config(
            r#"{"name": "Run", "program": "src/app.ts", "args": ["-v"], "env": {"A": "1"},
                "runtimeArgs": ["--import", "tsx"], "outFiles": ["dist/**/*.js"]}"#,
        );

        assert_eq!(config.adapters().expect("adapters"), [AdapterKind::JsDebug]);
        let arguments = config.arguments(AdapterKind::JsDebug).expect("arguments");
        assert_eq!(arguments["type"], "pwa-node");
        assert_eq!(arguments["request"], "launch");
        assert_eq!(arguments["env"], json!({"A": "1"}));
        assert_eq!(arguments["console"], "internalConsole");
        assert_eq!(arguments["runtimeArgs"], json!(["--import", "tsx"]));
        assert_eq!(arguments["outFiles"], json!(["dist/**/*.js"]));
        for program in ["a.js", "a.mjs", "a.tsx", "A.TS"] {
            assert_eq!(LaunchConfig::guess_adapter(program), AdapterKind::JsDebug);
        }
    }

    #[test]
    fn the_program_may_ask_for_a_terminal_of_the_window() {
        let config =
            config(r#"{"name": "Run", "program": "a.js", "console": "integratedTerminal"}"#);

        let node = config.arguments(AdapterKind::JsDebug).expect("arguments");
        let python = config.arguments(AdapterKind::DebugPy).expect("arguments");

        assert_eq!(node["console"], "integratedTerminal");
        assert_eq!(python["console"], "integratedTerminal");
    }

    #[test]
    fn node_is_attached_to_by_its_inspector_port_or_a_process() {
        let by_port =
            config(r#"{"name": "A", "adapter": "node", "request": "attach", "port": 9229}"#);
        let by_pid = config(r#"{"name": "A", "adapter": "node", "request": "attach", "pid": 7}"#);

        let arguments = by_port.arguments(AdapterKind::JsDebug).expect("arguments");
        assert_eq!(arguments["request"], "attach");
        assert_eq!(
            (arguments["port"].clone(), arguments["address"].clone()),
            (json!(9229), json!("127.0.0.1"))
        );
        assert_eq!(
            by_pid.arguments(AdapterKind::JsDebug).expect("arguments")["processId"],
            "7"
        );
        assert!(
            config(r#"{"name": "A", "adapter": "node", "request": "attach"}"#)
                .arguments(AdapterKind::JsDebug)
                .is_err()
        );
        // A Node program is reached through js-debug, not through a port of its own.
        assert_eq!(by_port.server_address(), None);
    }

    #[test]
    fn the_adapter_is_the_one_named_or_what_suits_the_program() {
        let adapters = |text: &str| config(text).adapters().ok();
        assert_eq!(
            adapters(r#"{"name": "A", "program": "main.py"}"#),
            Some(vec![AdapterKind::DebugPy])
        );
        assert_eq!(
            adapters(r#"{"name": "A", "program": "app.exe"}"#),
            Some(vec![AdapterKind::CodeLldb, AdapterKind::LldbDap])
        );
        assert_eq!(
            adapters(r#"{"name": "A", "adapter": "lldb-dap"}"#),
            Some(vec![AdapterKind::LldbDap])
        );
        assert_eq!(adapters(r#"{"name": "A", "adapter": "gdb"}"#), None);
    }
}
