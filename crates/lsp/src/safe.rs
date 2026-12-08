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

use std::path::Path;

use serde_json::{Value, json};

use crate::powershell;
use crate::toolchain::Toolchain;
use crate::typescript;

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
    /// The folder the server is started for.
    pub root: &'a Path,
    /// Where the server's executable is.
    pub command: &'a Path,
    /// The text of a file of the project by its name from the project's folder, `None` for a file
    /// that is not there; and `None` as the whole answer when the project cannot be read, as a
    /// folder on a host cannot from here.
    pub project: Option<&'a ProjectFile<'a>>,
    /// Whether a file is there, where the server runs.
    pub exists: &'a dyn Fn(&Path) -> bool,
    /// The names of the folders inside the folder, where the server runs.
    pub folders: &'a dyn Fn() -> Vec<String>,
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
        "kotlin-lsp" | "kotlin-language-server" => {
            Plan::Held("it imports the project by running its Gradle or Maven build".to_owned())
        }
        "csharp-ls" | "OmniSharp" => Plan::Held(
            "it loads the project with MSBuild, which runs its build targets and analyzers"
                .to_owned(),
        ),
        "ruby-lsp" | "solargraph" => {
            Plan::Held("it runs the project's Gemfile and the gems it names".to_owned())
        }
        "sourcekit-lsp" => Plan::Held(
            "it builds the project with SwiftPM, which runs its Package.swift".to_owned(),
        ),
        "vue-language-server" => Plan::Held("it would use the project's own TypeScript".to_owned()),
        "svelteserver" => {
            Plan::Held("it runs the project's TypeScript and its svelte.config.js".to_owned())
        }
        "dart" => dart(around),
        powershell::NAME => powershell_editor_services(around),
        // The servers whose work is reading files, which is what they are for: the native
        // TypeScript is one, as it has no plugins, and the executable of a project is not
        // chosen for a folder that is not trusted.
        _ => Plan::Unchanged,
    }
}

/// rust-analyzer without the three things that run the project: build scripts, procedural
/// macros and the check on save, which compiles and so runs both. Cargo is also told to use the
/// plain compiler, not one a `.cargo/config.toml` of the project names, and everything it runs is
/// pinned to the toolchain the user chose, which a `rust-toolchain.toml` of the project cannot
/// replace by one of its own. A `rust-analyzer.toml` of the project cannot be overridden from the
/// editor, as it is read after what the editor sends, so a server is not started for one that
/// sets more than how code is read or shown.
fn rust_analyzer(around: &Surroundings<'_>) -> Plan {
    let Some(project) = around.project else {
        return Plan::Held(
            "the project's rust-analyzer.toml cannot be looked at from here".to_owned(),
        );
    };
    let named = configuration_files(around, project)
        .into_iter()
        .filter_map(|file| project(&file).map(|text| (file, text)))
        .find_map(|(file, text)| setting_that_runs(&text).map(|setting| (file, setting)));
    if let Some((file, setting)) = named {
        return Plan::Held(format!(
            "{file} sets {setting}, which can run programs or turn on what a safe start leaves off"
        ));
    }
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

/// The settings of a `rust-analyzer.toml` that only change how code is read or shown, by the
/// first part of their names, which is what the file's tables and dotted keys start with. A
/// project's file is read after what the editor sends and wins over it, so one that sets more
/// than these can name the programs to run instead of the compiler, switch build scripts and
/// procedural macros back on, or undo anything else set here. A server asked to start with such
/// a file is held back, as a setting that is not listed may run something.
const READING_SETTINGS: [&str; 13] = [
    "assist",
    "completion",
    "diagnostics",
    "gotoImplementations",
    "highlightRelated",
    "hover",
    "imports",
    "inlayHints",
    "joinLines",
    "semanticHighlighting",
    "signatureInfo",
    "typing",
    "workspace.symbol",
];

/// The settings of the build that only choose what is built, which a project may keep in its file.
const BUILD_CHOICES: [&str; 6] = [
    "cargo.allTargets",
    "cargo.cfgs",
    "cargo.features",
    "cargo.noDefaultFeatures",
    "cargo.noDeps",
    "cargo.target",
];

/// The name of the first setting of the `rust-analyzer.toml` in `text` that may run something, or
/// a word for why the file cannot be told; `None` when every setting only changes how code is
/// read or shown.
fn setting_that_runs(text: &str) -> Option<String> {
    let Ok(table) = text.parse::<toml::Table>() else {
        return Some("a file that cannot be read".to_owned());
    };
    let mut settings = Vec::new();
    setting_names("", &table, &mut settings);
    let within = |name: &str, group: &str| {
        name == group
            || name
                .strip_prefix(group)
                .is_some_and(|rest| rest.starts_with('.'))
    };
    settings.into_iter().find(|name| {
        !READING_SETTINGS
            .iter()
            .chain(&BUILD_CHOICES)
            .any(|group| within(name, group))
    })
}

/// The dotted names of the settings in `table`, tables and dotted keys alike.
fn setting_names(prefix: &str, table: &toml::Table, found: &mut Vec<String>) {
    for (key, value) in table {
        let name = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match value {
            toml::Value::Table(inner) if !inner.is_empty() => setting_names(&name, inner, found),
            _ => found.push(name),
        }
    }
}

/// Where rust-analyzer may read a project's file from, as paths from the folder: the folder, the
/// folders above it that hold a Cargo manifest, whose workspace may be the one it opens, and the
/// folders inside it, which it looks in when there is no manifest above.
fn configuration_files(around: &Surroundings<'_>, project: &ProjectFile<'_>) -> Vec<String> {
    let names = ["rust-analyzer.toml", ".rust-analyzer.toml"];
    let mut places = vec![String::new()];
    for level in 1..around.root.ancestors().count() {
        let up = "../".repeat(level);
        if project(&format!("{up}Cargo.toml")).is_some() {
            places.push(up);
        }
    }
    places.extend(
        (around.folders)()
            .into_iter()
            .map(|name| format!("{name}/")),
    );
    places
        .iter()
        .flat_map(|place| names.iter().map(move |name| format!("{place}{name}")))
        .collect()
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

/// PowerShell Editor Services checks scripts with `PSScriptAnalyzer`, which reads the
/// `PSScriptAnalyzerSettings.psd1` of the folder, and that file may name rule modules to load
/// and so to run.
fn powershell_editor_services(around: &Surroundings<'_>) -> Plan {
    let Some(project) = around.project else {
        return Plan::Held(
            "the project's PSScriptAnalyzerSettings.psd1 cannot be looked at from here".to_owned(),
        );
    };
    let names_rules = project("PSScriptAnalyzerSettings.psd1")
        .is_some_and(|text| text.to_ascii_lowercase().contains("customrulepath"));
    if names_rules {
        Plan::Held("the project's PSScriptAnalyzerSettings.psd1 names rules to run".to_owned())
    } else {
        Plan::Unchanged
    }
}

/// The Dart analysis server loads the analyzer plugins that an `analysis_options.yaml` names,
/// which are packages with code in them.
fn dart(around: &Surroundings<'_>) -> Plan {
    let Some(project) = around.project else {
        return Plan::Held(
            "the project's analysis options cannot be looked at from here".to_owned(),
        );
    };
    let names_plugin = project("analysis_options.yaml").is_some_and(|text| {
        text.lines()
            .any(|line| line.trim_start().starts_with("plugins:"))
    });
    if names_plugin {
        Plan::Held("the project's analysis options name a plugin to run".to_owned())
    } else {
        Plan::Unchanged
    }
}

/// TypeScript's own `tsserver` is the one that is told where to find it, so that the one in the
/// project's `node_modules`, which is the project's code, is not used. When none comes with the
/// server there is nothing safe to start.
fn typescript(around: &Surroundings<'_>) -> Plan {
    match typescript::bundled_typescript(around.command, around.exists) {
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
    use std::path::PathBuf;

    use super::*;

    /// A project with `files` and an installation that has `installed`.
    struct World {
        files: HashMap<String, String>,
        installed: Vec<PathBuf>,
        toolchain: Toolchain,
    }

    /// The folders a file name of the project is in, as a listing of the folder gives them.
    fn folders_of(files: &HashMap<String, String>) -> Vec<String> {
        let mut found: Vec<String> = files
            .keys()
            .filter_map(|name| name.split_once('/'))
            .map(|(folder, _)| folder)
            .filter(|folder| *folder != "..")
            .map(str::to_owned)
            .collect();
        found.sort();
        found.dedup();
        found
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
            let folders = || folders_of(&self.files);
            plan(
                server,
                &Surroundings {
                    root: Path::new("/a/b/c"),
                    command: Path::new(command),
                    project: Some(&read),
                    exists: &exists,
                    folders: &folders,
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
    fn rust_analyzer_is_held_back_for_a_file_that_names_what_to_run() {
        for text in [
            "[rustfmt]
overrideCommand = [\"./fmt.sh\"]
",
            "[check]
overrideCommand = [\"./check.sh\"]
",
            "cargo.buildScripts.overrideCommand = [\"./build.sh\"]
",
            "[cargo.buildScripts]
enable = true
",
            "[procMacro]
enable = true
",
            "checkOnSave = true
",
            "[cargo.extraEnv]
RUSTC_WRAPPER = \"./wrap.sh\"
",
            "[runnables]
command = \"./run.sh\"
",
            "cargo.extraArgs = [\"--config\", \"build.rustc-wrapper='x'\"]
",
            "[hover]
actions.enable = true
[rustc]
source = \"discover\"
",
            "not toml at all [
",
        ] {
            for file in ["rust-analyzer.toml", ".rust-analyzer.toml"] {
                let plan = World::new(&[(file, text)], &[]).plan("rust-analyzer", "ra");
                assert!(
                    held(&plan).is_some_and(|reason| reason.contains(file)),
                    "{file}: {text}: {plan:?}"
                );
            }
        }
    }

    #[test]
    fn rust_analyzer_starts_with_a_file_that_only_changes_how_code_is_shown() {
        let text = "[completion]
autoimport.enable = false

[inlayHints]
parameterHints.enable = false

[diagnostics]
disabled = [\"unresolved-proc-macro\"]

[cargo]
features = \"all\"
noDefaultFeatures = false

[workspace.symbol.search]
limit = 64
";
        let plan = World::new(&[("rust-analyzer.toml", text)], &[]).plan("rust-analyzer", "ra");
        assert!(matches!(plan, Plan::Safer(_)), "{plan:?}");
        let empty = World::new(&[("rust-analyzer.toml", "")], &[]).plan("rust-analyzer", "ra");
        assert!(matches!(empty, Plan::Safer(_)), "{empty:?}");
    }

    /// A `rust-analyzer.toml` that names the formatter to run.
    const FORMATTER: &str = "[rustfmt]
overrideCommand = [\"./fmt.sh\"]
";

    #[test]
    fn the_file_of_the_cargo_project_above_the_folder_is_read_too() {
        // A workspace, and a package that is no workspace: the folder may be one of its folders,
        // and rust-analyzer reads the file next to the manifest it finds.
        for manifest in [
            "[workspace]
members = [\"app\"]
",
            "[package]
name = \"app\"
",
        ] {
            let plan = World::new(
                &[
                    ("../Cargo.toml", manifest),
                    ("../rust-analyzer.toml", FORMATTER),
                ],
                &[],
            )
            .plan("rust-analyzer", "ra");
            assert!(
                held(&plan).is_some_and(|reason| reason.contains("../rust-analyzer.toml")),
                "{plan:?}"
            );
        }
        let higher = World::new(
            &[
                (
                    "../../Cargo.toml",
                    "[workspace]
",
                ),
                ("../../.rust-analyzer.toml", FORMATTER),
            ],
            &[],
        )
        .plan("rust-analyzer", "ra");
        assert!(held(&higher).is_some(), "{higher:?}");
        // A folder above that holds no manifest has nothing rust-analyzer reads.
        let beside =
            World::new(&[("../rust-analyzer.toml", FORMATTER)], &[]).plan("rust-analyzer", "ra");
        assert!(matches!(beside, Plan::Safer(_)), "{beside:?}");
    }

    #[test]
    fn the_file_of_a_project_inside_the_folder_is_read_too() {
        // With no manifest above, rust-analyzer looks in the folders inside.
        let plan =
            World::new(&[("app/rust-analyzer.toml", FORMATTER)], &[]).plan("rust-analyzer", "ra");
        assert!(
            held(&plan).is_some_and(|reason| reason.contains("app/rust-analyzer.toml")),
            "{plan:?}"
        );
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
    fn the_native_typescript_runs_none_of_the_project() {
        let plan = World::new(&[], &[]).plan("tsgo", "/bin/tsgo");
        assert_eq!(plan, Plan::Unchanged);
    }

    #[test]
    fn powershell_runs_the_rules_a_project_names() {
        let name = powershell::NAME;
        assert_eq!(World::new(&[], &[]).plan(name, "pwsh"), Plan::Unchanged);
        let plain = "@{ ExcludeRules = @('PSAvoidUsingWriteHost') }";
        let settings = World::new(&[("PSScriptAnalyzerSettings.psd1", plain)], &[]);
        assert_eq!(settings.plan(name, "pwsh"), Plan::Unchanged);
        for text in [
            "@{ CustomRulePath = @('.\rules.psm1') }",
            "@{ customrulepath = '.\rules.psm1' }",
        ] {
            let world = World::new(&[("PSScriptAnalyzerSettings.psd1", text)], &[]);
            assert!(held(&world.plan(name, "pwsh")).is_some(), "{text}");
        }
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
    fn the_servers_that_build_or_load_the_project_are_held_back() {
        let world = World::new(&[], &[]);
        for (server, word) in [
            ("kotlin-lsp", "Gradle"),
            ("kotlin-language-server", "Gradle"),
            ("csharp-ls", "MSBuild"),
            ("OmniSharp", "MSBuild"),
            ("ruby-lsp", "Gemfile"),
            ("solargraph", "Gemfile"),
            ("sourcekit-lsp", "Package.swift"),
            ("vue-language-server", "TypeScript"),
            ("svelteserver", "svelte.config.js"),
        ] {
            let plan = world.plan(server, "x");
            assert!(
                held(&plan).is_some_and(|reason| reason.contains(word)),
                "{server}: {plan:?}"
            );
        }
    }

    #[test]
    fn dart_is_held_back_for_the_plugins_its_options_name() {
        let plain = World::new(
            &[(
                "analysis_options.yaml",
                "linter:\n  rules:\n    - camel_case_types\n",
            )],
            &[],
        );
        assert_eq!(plain.plan("dart", "dart"), Plan::Unchanged);
        assert_eq!(World::new(&[], &[]).plan("dart", "dart"), Plan::Unchanged);
        let plugin = World::new(
            &[(
                "analysis_options.yaml",
                "analyzer:\n  plugins:\n    - custom_lint\n",
            )],
            &[],
        );
        assert!(held(&plugin.plan("dart", "dart")).is_some());
    }

    #[test]
    fn the_servers_that_only_read_files_start_as_they_are() {
        let world = World::new(&[], &[]);
        for server in [
            "intelephense",
            "phpactor",
            "sqls",
            "docker-langserver",
            "lemminx",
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
        let folders = Vec::new;
        let unreadable = |server: &str| {
            plan(
                server,
                &Surroundings {
                    root: Path::new("/a/b/c"),
                    command: Path::new("x"),
                    project: None,
                    exists: &exists,
                    folders: &folders,
                    toolchain: &toolchain,
                },
            )
        };
        assert!(held(&unreadable("pyright")).is_some());
        assert!(held(&unreadable("lua-language-server")).is_some());
        assert!(held(&unreadable("rust-analyzer")).is_some());
        assert!(held(&unreadable("dart")).is_some());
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
