//! Starting a language server for a folder the user has not trusted.
//!
//! A language server reads a project to understand it, and some of them run parts of it to do
//! so: rust-analyzer runs build scripts and procedural macros, TypeScript loads the `tsserver`
//! and the plugins a project names, Pyright runs the interpreter of the project's virtual
//! environment, a Java server imports a Maven or Gradle build. For a folder that is not trusted
//! each server is started in the safest way it has, and one that has none is held back, with
//! the reason said where the server would be shown.
//!
//! The decision is plain data in, plain data out: which server, where it is installed and what
//! the project's files say.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::toolchain::Toolchain;

/// How a server is started for a folder that is not trusted.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// As it always is: it runs nothing of the project.
    Unchanged,
    /// With these options, which switch off what would run the project's code.
    Safer(Safe),
    /// Not at all, for this reason.
    Held(String),
}

/// What a server is started with in place of what it would have started with.
#[derive(Debug, Clone, PartialEq)]
pub struct Safe {
    /// Merged over its `initializationOptions`.
    pub initialization_options: Option<Value>,
    /// Merged over the settings it asks for with `workspace/configuration`.
    pub settings: Option<Value>,
    /// Set in the environment of the server's process.
    pub env: Vec<(String, String)>,
    /// What is off, in a few words, for the status bar.
    pub note: &'static str,
}

/// Reads a file of a project by its name from the project's folder.
pub type ProjectFile<'a> = dyn Fn(&str) -> Option<String> + 'a;

/// What a decision looks at besides the name of the server.
pub struct Surroundings<'a> {
    /// Where the server's executable is.
    pub command: &'a Path,
    /// The text of a file of the project by its name from the project's folder, `None` for a file
    /// that is not there; and `None` as the whole answer when the project cannot be read, as a
    /// folder on a host cannot from here.
    pub project: Option<&'a ProjectFile<'a>>,
    /// Whether a file is there, where the server runs.
    pub exists: &'a dyn Fn(&Path) -> bool,
    /// The Rust toolchain the user chose, which a server that runs the compiler is pinned to.
    /// Asked only by a server that needs it, as it can take a moment.
    pub toolchain: &'a dyn Fn() -> Toolchain,
}

/// How the server called `server` is started for a folder that is not trusted.
#[must_use]
pub fn plan(server: &str, around: &Surroundings<'_>) -> Plan {
    match server {
        "rust-analyzer" => rust_analyzer(around),
        "typescript-language-server" => typescript(around),
        "pyright" | "basedpyright" => pyright(around),
        "pylsp" => Plan::Safer(pylsp()),
        "lua-language-server" => lua(around),
        "jdtls" => {
            Plan::Held("it imports the project by running its Maven or Gradle build".to_owned())
        }
        // The servers whose work is reading files, which is what they are for.
        _ => Plan::Unchanged,
    }
}

/// rust-analyzer without the three things that run the project: build scripts, procedural
/// macros and the check on save, which compiles and so runs both. Cargo is also told to use the
/// plain compiler, not one a `.cargo/config.toml` of the project names, and everything it runs is
/// pinned to the toolchain the user chose, which a `rust-toolchain.toml` of the project cannot
/// replace by one of its own.
fn rust_analyzer(around: &Surroundings<'_>) -> Plan {
    let env = match (around.toolchain)() {
        Toolchain::Default(name) => vec![("RUSTUP_TOOLCHAIN".to_owned(), name)],
        Toolchain::Unmanaged => Vec::new(),
        Toolchain::Unknown => {
            return Plan::Held(
                "rustup did not say which toolchain is your default, and the project may name \
                 one of its own to run"
                    .to_owned(),
            );
        }
    };
    let options = json!({
        "cargo": {
            "buildScripts": { "enable": false },
            "extraEnv": {
                "RUSTC_WRAPPER": "",
                "RUSTC_WORKSPACE_WRAPPER": "",
                "RUSTC": "rustc"
            }
        },
        "procMacro": { "enable": false },
        "checkOnSave": false
    });
    Plan::Safer(Safe {
        settings: Some(json!({ "rust-analyzer": options })),
        initialization_options: Some(options),
        env,
        note: "no build scripts, procedural macros or check on save",
    })
}

/// pylsp without the plugins that run what the project configures: pylint and mypy load plugins
/// the project names, flake8 does too, rope runs the project's `.ropeproject/config.py`, and Jedi
/// is told to use the environment pylsp runs in rather than the project's.
fn pylsp() -> Safe {
    Safe {
        initialization_options: None,
        settings: Some(json!({ "pylsp": { "plugins": {
            "pylint": { "enabled": false },
            "flake8": { "enabled": false },
            "pylsp_mypy": { "enabled": false },
            "rope_completion": { "enabled": false },
            "rope_autoimport": { "enabled": false },
            "jedi": { "environment": null }
        } } })),
        env: Vec::new(),
        note: "no pylint, flake8, mypy or rope, and not the project's environment",
    }
}

/// The names a Pyright configuration gives an interpreter by, which Pyright then runs to ask for
/// the paths it searches.
const INTERPRETER_KEYS: [&str; 3] = ["venvPath", "\"venv\"", "pythonPath"];

/// Pyright runs the Python of the environment it finds, which is the project's own when the
/// project names one or keeps one in its folder.
fn pyright(around: &Surroundings<'_>) -> Plan {
    let Some(project) = around.project else {
        return Plan::Held(
            "the project's Python environment cannot be looked at from here".to_owned(),
        );
    };
    let names_one = ["pyrightconfig.json", "pyproject.toml"]
        .iter()
        .filter_map(|file| project(file))
        .any(|text| INTERPRETER_KEYS.iter().any(|key| text.contains(key)));
    let keeps_one = [".venv/pyvenv.cfg", "venv/pyvenv.cfg"]
        .iter()
        .any(|file| project(file).is_some());
    if names_one || keeps_one {
        Plan::Held("it would run the Python of the project's virtual environment".to_owned())
    } else {
        Plan::Unchanged
    }
}

/// Lua Language Server loads the plugin a `.luarc.json` or `.vscode/settings.json` names, which
/// is a program.
fn lua(around: &Surroundings<'_>) -> Plan {
    let Some(project) = around.project else {
        return Plan::Held("the project's configuration cannot be looked at from here".to_owned());
    };
    let names_plugin = [".luarc.json", ".luarc.jsonc", ".vscode/settings.json"]
        .iter()
        .filter_map(|file| project(file))
        .any(|text| text.contains("\"plugin") || text.contains(".plugin\""));
    if names_plugin {
        Plan::Held("the project's configuration names a plugin to run".to_owned())
    } else {
        Plan::Unchanged
    }
}

/// The TypeScript the server comes with: the folder `lib` of the `typescript` package installed
/// beside it. Searched in the layouts of a global npm install on each system, first the
/// package a server brings, then the one installed next to it.
fn bundled_typescript(around: &Surroundings<'_>) -> Option<PathBuf> {
    let beside = around.command.parent()?;
    let up = beside.parent();
    let packages = [
        Some(beside.join("node_modules")),
        up.map(|up| up.join("lib").join("node_modules")),
    ];
    packages.into_iter().flatten().find_map(|modules| {
        [
            modules
                .join("typescript-language-server")
                .join("node_modules")
                .join("typescript")
                .join("lib"),
            modules.join("typescript").join("lib"),
        ]
        .into_iter()
        .find(|lib| (around.exists)(&lib.join("tsserver.js")))
    })
}

/// TypeScript's own `tsserver` is the one that is told where to find it, so that the one in the
/// project's `node_modules`, which is the project's code, is not used. When none comes with the
/// server there is nothing safe to start.
fn typescript(around: &Surroundings<'_>) -> Plan {
    match bundled_typescript(around) {
        Some(lib) => Plan::Safer(Safe {
            initialization_options: Some(json!({
                "tsserver": { "path": lib.display().to_string() }
            })),
            settings: None,
            env: Vec::new(),
            note: "the TypeScript that comes with the server, not the project's",
        }),
        None => Plan::Held(
            "it would use the project's own TypeScript, and none comes with the server".to_owned(),
        ),
    }
}

/// `over` merged into `base`: objects key by key, anything else replaced.
#[must_use]
pub fn merged(base: Option<Value>, over: Option<&Value>) -> Option<Value> {
    let Some(over) = over else {
        return base;
    };
    let Some(mut base) = base else {
        return Some(over.clone());
    };
    merge(&mut base, over);
    Some(base)
}

fn merge(into: &mut Value, over: &Value) {
    match (into, over) {
        (Value::Object(into), Value::Object(over)) => {
            for (key, value) in over {
                match into.get_mut(key) {
                    Some(slot) => merge(slot, value),
                    None => {
                        into.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (slot, value) => *slot = value.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    /// A project with `files` and an installation that has `installed`.
    struct World {
        files: HashMap<String, String>,
        installed: Vec<PathBuf>,
        toolchain: Toolchain,
    }

    impl World {
        fn new(files: &[(&str, &str)], installed: &[&str]) -> Self {
            Self {
                files: files
                    .iter()
                    .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
                    .collect(),
                installed: installed.iter().map(PathBuf::from).collect(),
                toolchain: Toolchain::Unmanaged,
            }
        }

        /// The same, for a user whose toolchain is `toolchain`.
        fn on(mut self, toolchain: Toolchain) -> Self {
            self.toolchain = toolchain;
            self
        }

        fn plan(&self, server: &str, command: &str) -> Plan {
            let read = |name: &str| self.files.get(name).cloned();
            let exists = |path: &Path| self.installed.iter().any(|known| known == path);
            let toolchain = || self.toolchain.clone();
            plan(
                server,
                &Surroundings {
                    command: Path::new(command),
                    project: Some(&read),
                    exists: &exists,
                    toolchain: &toolchain,
                },
            )
        }
    }

    fn held(plan: &Plan) -> Option<&str> {
        match plan {
            Plan::Held(reason) => Some(reason),
            _ => None,
        }
    }

    #[test]
    fn rust_analyzer_starts_without_what_runs_the_project() {
        let Plan::Safer(safe) = World::new(&[], &[]).plan("rust-analyzer", "ra") else {
            panic!("rust-analyzer has a safe mode");
        };
        let options = safe.initialization_options.expect("options");
        assert_eq!(options["cargo"]["buildScripts"]["enable"], json!(false));
        assert_eq!(options["procMacro"]["enable"], json!(false));
        assert_eq!(options["checkOnSave"], json!(false));
        assert_eq!(options["cargo"]["extraEnv"]["RUSTC_WRAPPER"], json!(""));
        // The same, for a server that asks for its settings instead.
        assert_eq!(safe.settings.expect("settings")["rust-analyzer"], options);
    }

    #[test]
    fn rust_analyzer_runs_on_the_toolchain_the_user_chose_not_the_one_the_project_names() {
        let world = World::new(
            &[(
                "rust-toolchain.toml",
                "[toolchain]\npath = \"./tools/rust\"\n",
            )],
            &[],
        )
        .on(Toolchain::Default(
            "stable-x86_64-pc-windows-msvc".to_owned(),
        ));
        let Plan::Safer(safe) = world.plan("rust-analyzer", "ra") else {
            panic!("rust-analyzer has a safe mode");
        };
        assert_eq!(
            safe.env,
            [(
                "RUSTUP_TOOLCHAIN".to_owned(),
                "stable-x86_64-pc-windows-msvc".to_owned()
            )]
        );
    }

    #[test]
    fn rust_analyzer_has_nothing_to_pin_where_the_environment_or_no_rustup_decides() {
        let Plan::Safer(safe) = World::new(&[], &[]).plan("rust-analyzer", "ra") else {
            panic!("rust-analyzer has a safe mode");
        };
        assert_eq!(safe.env, Vec::<(String, String)>::new());
    }

    #[test]
    fn rust_analyzer_is_held_back_when_the_default_toolchain_is_not_known() {
        let plan = World::new(&[], &[])
            .on(Toolchain::Unknown)
            .plan("rust-analyzer", "ra");
        assert!(held(&plan).is_some_and(|reason| reason.contains("toolchain")));
    }

    #[test]
    fn typescript_is_told_to_use_the_one_that_comes_with_the_server() {
        let command = if cfg!(windows) {
            "C:/npm/typescript-language-server.cmd"
        } else {
            "/usr/local/bin/typescript-language-server"
        };
        let lib = if cfg!(windows) {
            "C:/npm/node_modules/typescript/lib"
        } else {
            "/usr/local/lib/node_modules/typescript/lib"
        };
        let tsserver = format!("{lib}/tsserver.js");
        let plan = World::new(&[], &[&tsserver]).plan("typescript-language-server", command);
        let Plan::Safer(safe) = plan else {
            panic!("a bundled TypeScript is a safe start");
        };
        let path = safe.initialization_options.expect("options")["tsserver"]["path"].clone();
        assert_eq!(
            path.as_str().map(|path| path.replace('\\', "/")),
            Some(lib.to_owned())
        );
    }

    #[test]
    fn typescript_without_one_of_its_own_is_held_back() {
        let plan = World::new(&[], &[]).plan("typescript-language-server", "/bin/tsls");
        assert!(held(&plan).is_some_and(|reason| reason.contains("TypeScript")));
    }

    #[test]
    fn pyright_runs_the_environment_a_project_names_or_keeps() {
        let plain = World::new(&[("pyrightconfig.json", r#"{ "include": ["src"] }"#)], &[]);
        assert_eq!(plain.plan("pyright", "pyright-langserver"), Plan::Unchanged);
        for (file, text) in [
            (
                "pyrightconfig.json",
                r#"{ "venvPath": ".", "venv": ".venv" }"#,
            ),
            (
                "pyproject.toml",
                "[tool.pyright]\nvenv = \"env\"\nvenvPath = \".\"\n",
            ),
            (
                "pyrightconfig.json",
                r#"{ "pythonPath": "./tools/python" }"#,
            ),
            (".venv/pyvenv.cfg", "home = x"),
        ] {
            let world = World::new(&[(file, text)], &[]);
            for server in ["pyright", "basedpyright"] {
                let planned = world.plan(server, "langserver");
                assert!(
                    held(&planned).is_some(),
                    "{server} with {file}: {planned:?}"
                );
            }
        }
    }

    #[test]
    fn pylsp_loses_the_plugins_that_run_what_the_project_configures() {
        let Plan::Safer(safe) = World::new(&[], &[]).plan("pylsp", "pylsp") else {
            panic!("pylsp has a safe mode");
        };
        let plugins = &safe.settings.expect("settings")["pylsp"]["plugins"];
        for plugin in ["pylint", "flake8", "pylsp_mypy", "rope_completion"] {
            assert_eq!(plugins[plugin]["enabled"], json!(false), "{plugin}");
        }
        assert_eq!(plugins["jedi"]["environment"], Value::Null);
    }

    #[test]
    fn lua_is_held_back_only_when_the_project_names_a_plugin() {
        let plain = World::new(
            &[(".luarc.json", r#"{ "runtime.version": "Lua 5.4" }"#)],
            &[],
        );
        assert_eq!(plain.plan("lua-language-server", "lls"), Plan::Unchanged);
        let plugin = World::new(
            &[(".luarc.json", r#"{ "runtime.plugin": "plugin.lua" }"#)],
            &[],
        );
        assert!(held(&plugin.plan("lua-language-server", "lls")).is_some());
        let nested = World::new(
            &[(
                ".vscode/settings.json",
                r#"{ "Lua": { "runtime": { "plugin": "p.lua" } } }"#,
            )],
            &[],
        );
        assert!(held(&nested.plan("lua-language-server", "lls")).is_some());
    }

    #[test]
    fn java_is_held_back_for_the_build_it_imports() {
        let plan = World::new(&[], &[]).plan("jdtls", "jdtls");
        assert!(held(&plan).is_some_and(|reason| reason.contains("Gradle")));
    }

    #[test]
    fn the_servers_that_only_read_files_start_as_they_are() {
        let world = World::new(&[], &[]);
        for server in [
            "gopls",
            "clangd",
            "luau-lsp",
            "bash-language-server",
            "vscode-json-language-server",
            "vscode-css-language-server",
            "vscode-html-language-server",
            "yaml-language-server",
            "taplo",
            "marksman",
            "a-server-an-extension-brings",
        ] {
            assert_eq!(world.plan(server, "x"), Plan::Unchanged, "{server}");
        }
    }

    #[test]
    fn a_project_that_cannot_be_read_holds_back_the_servers_that_need_to_look() {
        let exists = |_: &Path| false;
        let toolchain = || Toolchain::Unmanaged;
        let unreadable = |server: &str| {
            plan(
                server,
                &Surroundings {
                    command: Path::new("x"),
                    project: None,
                    exists: &exists,
                    toolchain: &toolchain,
                },
            )
        };
        assert!(held(&unreadable("pyright")).is_some());
        assert!(held(&unreadable("lua-language-server")).is_some());
        assert!(matches!(unreadable("rust-analyzer"), Plan::Safer(_)));
        assert_eq!(unreadable("gopls"), Plan::Unchanged);
    }

    #[test]
    fn options_are_merged_over_what_a_server_has() {
        let base = Some(json!({ "a": { "x": 1, "y": 2 }, "b": 1 }));
        let over = json!({ "a": { "y": 3 }, "c": true });
        assert_eq!(
            merged(base, Some(&over)),
            Some(json!({ "a": { "x": 1, "y": 3 }, "b": 1, "c": true }))
        );
        assert_eq!(merged(None, Some(&over)), Some(over));
        assert_eq!(merged(Some(json!(1)), None), Some(json!(1)));
        assert_eq!(merged(None, None), None);
    }
}
