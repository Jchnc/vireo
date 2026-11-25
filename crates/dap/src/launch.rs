//! Launch configurations: what to debug and how, as `.vireo/launch.json` writes them, and the
//! arguments each adapter wants for them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::DapError;
use crate::adapter::AdapterKind;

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
    /// The adapter to use: `codelldb`, `lldb-dap` or `debugpy`; the one that suits the
    /// program when absent.
    #[serde(default, alias = "type")]
    pub adapter: Option<String>,
    /// Whether to start the program or to attach to one.
    #[serde(default)]
    pub request: RequestKind,
    /// The program to run: an executable, or for Python the script.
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
    /// The process to attach to, for the LLDB adapters.
    #[serde(default)]
    pub pid: Option<u32>,
    /// The host of the program to attach to, for `debugpy`; this machine by default.
    #[serde(default)]
    pub host: Option<String>,
    /// The port of the program to attach to, for `debugpy`.
    #[serde(default)]
    pub port: Option<u16>,
    /// What the adapter is given besides.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl LaunchConfig {
    /// The adapter that debugs `program`, going by its extension.
    pub fn guess_adapter(program: &str) -> AdapterKind {
        let python = Path::new(program)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("py"));
        if python {
            AdapterKind::DebugPy
        } else {
            AdapterKind::CodeLldb
        }
    }

    /// The adapters to try, in order: the one named, or the ones that suit the program.
    pub fn adapters(&self) -> Result<Vec<AdapterKind>, DapError> {
        if let Some(name) = &self.adapter {
            return AdapterKind::from_name(name)
                .map(|kind| vec![kind])
                .ok_or_else(|| {
                    DapError::Config(format!(
                        "\"{}\": the adapter \"{name}\" is not one of codelldb, lldb-dap \
                         and debugpy.",
                        self.name
                    ))
                });
        }
        let first = Self::guess_adapter(self.program.as_deref().unwrap_or_default());
        Ok(match first {
            AdapterKind::DebugPy => vec![AdapterKind::DebugPy],
            _ => vec![AdapterKind::CodeLldb, AdapterKind::LldbDap],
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
        let mut set = |key: &str, value: Value| {
            arguments.insert(key.to_owned(), value);
        };
        set("name", json!(self.name));
        match (adapter, self.request) {
            (_, RequestKind::Launch) => {
                let Some(program) = &self.program else {
                    return missing("program");
                };
                set("program", json!(program));
                set("args", json!(self.args));
                set("cwd", json!(self.cwd));
                set("stopOnEntry", json!(self.stop_on_entry));
                match adapter {
                    AdapterKind::CodeLldb => {
                        set("type", json!("lldb"));
                        set("request", json!("launch"));
                        set("env", json!(self.env));
                    }
                    AdapterKind::LldbDap => set("env", json!(env_list(&self.env))),
                    AdapterKind::DebugPy => {
                        set("type", json!("python"));
                        set("request", json!("launch"));
                        set("env", json!(self.env));
                        // The program's output comes as events, shown in the debug console.
                        set("console", json!("internalConsole"));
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
        let dap = config.arguments(AdapterKind::LldbDap).expect("arguments");
        assert_eq!(dap["env"], json!(["A=1"]));
        assert_eq!(dap["stopOnEntry"], true);
        let python = config.arguments(AdapterKind::DebugPy).expect("arguments");
        assert_eq!(python["console"], "internalConsole");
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
