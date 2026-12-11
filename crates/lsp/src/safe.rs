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

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::Path;

use serde_json::{Value, json};

use crate::jsonc;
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

/// What reading a file of a project found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// There is no such file.
    Absent,
    /// The text of the file.
    Text(String),
    /// There is a file, and it cannot be read as text: it is not UTF-8, as a file saved as UTF-16
    /// is not, or it cannot be opened. The server may read what this check cannot, so a file
    /// that is looked at and is like this holds the server back.
    Unreadable,
}

impl Found {
    /// What there is at `path`.
    #[must_use]
    pub fn read(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::Text(text),
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
            {
                Self::Absent
            }
            Err(_) => Self::Unreadable,
        }
    }

    fn is_present(&self) -> bool {
        !matches!(self, Self::Absent)
    }
}

/// Reads a file of a project by its name from the project's folder.
pub type ProjectFile<'a> = dyn Fn(&str) -> Found + 'a;

/// What a decision looks at besides the name of the server.
pub struct Surroundings<'a> {
    /// The folder the server is started for.
    pub root: &'a Path,
    /// Where the server's executable is.
    pub command: &'a Path,
    /// What a file of the project holds, by its name from the project's folder; `None` as the
    /// whole answer when the project cannot be read, as a folder on a host cannot from here.
    pub project: Option<&'a ProjectFile<'a>>,
    /// Whether a file is there, where the server runs.
    pub exists: &'a dyn Fn(&Path) -> bool,
    /// The names of the folders inside the folder, where the server runs.
    pub folders: &'a dyn Fn() -> Vec<String>,
    /// The paths from the folder of the files of a name inside it, at any depth; `None` when
    /// there are too many folders to look through.
    pub named: &'a dyn Fn(&str) -> Option<Vec<String>>,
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
        "phpactor" => Plan::Safer(phpactor()),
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
    // A project described by a `rust-project.json` names its own sysroot, whose compiler
    // rust-analyzer runs, and the programs that run the project.
    if let Some(file) = project_description(around, project) {
        return Plan::Held(format!(
            "{file} describes the project and can name the programs rust-analyzer runs"
        ));
    }
    for file in configuration_files(around, project) {
        match project(&file) {
            Found::Absent => {}
            Found::Unreadable => return unreadable(&file),
            Found::Text(text) => {
                if let Some(setting) = setting_that_runs(&text) {
                    return Plan::Held(format!(
                        "{file} sets {setting}, which can run programs or turn on what a safe \
                         start leaves off"
                    ));
                }
            }
        }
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
        if project(&format!("{up}Cargo.toml")).is_present() {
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

/// The `rust-project.json` that describes the project, which rust-analyzer finds in the folder or
/// in one above it, or else in a folder inside: the first there is, from the folder.
fn project_description(around: &Surroundings<'_>, project: &ProjectFile<'_>) -> Option<String> {
    let names = ["rust-project.json", ".rust-project.json"];
    let above = (0..around.root.ancestors().count()).map(|level| "../".repeat(level));
    let inside = (around.folders)()
        .into_iter()
        .map(|name| format!("{name}/"));
    above
        .chain(inside)
        .flat_map(|place| names.iter().map(move |name| format!("{place}{name}")))
        .find(|file| project(file).is_present())
}

/// The plan for a server that is held back as a file of the project cannot be read as text.
fn unreadable(file: &str) -> Plan {
    Plan::Held(format!(
        "{file} cannot be read as text, and the server may read what is in it"
    ))
}

/// The text of each of the files `names` that the project has, or the name of the first that is
/// there and cannot be read.
fn present<'n>(
    project: &ProjectFile<'_>,
    names: &[&'n str],
) -> Result<Vec<(&'n str, String)>, &'n str> {
    let mut found = Vec::new();
    for name in names {
        match project(name) {
            Found::Absent => {}
            Found::Text(text) => found.push((*name, text)),
            Found::Unreadable => return Err(*name),
        }
    }
    Ok(found)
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

/// phpactor without the project's Composer autoloader, which it includes to find classes, and
/// so runs, and without the checkers that run a tool of the project's `vendor/bin`. The
/// configuration files of a project are loaded only for a folder phpactor has been told to
/// trust, which a restricted folder is not.
fn phpactor() -> Safe {
    Safe {
        initialization_options: Some(json!({
            "composer.enable": false,
            "language_server_phpstan.enabled": false,
            "language_server_psalm.enabled": false,
            "language_server_php_cs_fixer.enabled": false
        })),
        settings: None,
        env: Vec::new(),
        note: "not the project's Composer autoloader or its checkers",
    }
}

/// The names a Pyright configuration gives an interpreter by, which Pyright then runs to ask for
/// the paths it searches, and the one that makes it read another file for more of them.
const INTERPRETER_KEYS: [&str; 4] = ["venvPath", "venv", "pythonPath", "extends"];

/// Pyright runs the Python of the environment it finds, which is the project's own when the
/// project names one or keeps one in its folder.
fn pyright(around: &Surroundings<'_>) -> Plan {
    let Some(project) = around.project else {
        return Plan::Held(
            "the project's Python environment cannot be looked at from here".to_owned(),
        );
    };
    let files = match present(project, &["pyrightconfig.json", "pyproject.toml"]) {
        Ok(files) => files,
        Err(name) => return unreadable(name),
    };
    for (name, text) in files {
        let Some(settings) = pyright_settings(name, &text) else {
            return unreadable(name);
        };
        if jsonc::has_key(&settings, &|key| INTERPRETER_KEYS.contains(&key)) {
            return Plan::Held(
                "it would run the Python of the project's virtual environment".to_owned(),
            );
        }
    }
    if [".venv/pyvenv.cfg", "venv/pyvenv.cfg"]
        .iter()
        .any(|file| project(file).is_present())
    {
        return Plan::Held(
            "it would run the Python of the project's virtual environment".to_owned(),
        );
    }
    Plan::Unchanged
}

/// What the file `name` of a project says to Pyright: the whole of a `pyrightconfig.json`, the
/// tables of Pyright in a `pyproject.toml`. `None` for a file that is not what it is named.
fn pyright_settings(name: &str, text: &str) -> Option<Value> {
    if name != "pyproject.toml" {
        return jsonc::parse(text);
    }
    let table = serde_json::to_value(text.parse::<toml::Table>().ok()?).ok()?;
    Some(Value::Array(
        ["pyright", "basedpyright"]
            .iter()
            .filter_map(|tool| table.pointer(&format!("/tool/{tool}")).cloned())
            .collect(),
    ))
}

/// Lua Language Server loads the plugin a `.luarc.json` or `.vscode/settings.json` names, which
/// is a program.
fn lua(around: &Surroundings<'_>) -> Plan {
    let Some(project) = around.project else {
        return Plan::Held("the project's configuration cannot be looked at from here".to_owned());
    };
    let files = match present(
        project,
        &[".luarc.json", ".luarc.jsonc", ".vscode/settings.json"],
    ) {
        Ok(files) => files,
        Err(name) => return unreadable(name),
    };
    for (name, text) in files {
        let Some(settings) = jsonc::parse(&text) else {
            return unreadable(name);
        };
        if jsonc::has_key(&settings, &|key| key.eq_ignore_ascii_case("plugin")) {
            return Plan::Held("the project's configuration names a plugin to run".to_owned());
        }
    }
    Plan::Unchanged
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
    let name = "PSScriptAnalyzerSettings.psd1";
    let text = match project(name) {
        Found::Absent => return Plan::Unchanged,
        Found::Unreadable => return unreadable(name),
        Found::Text(text) => text,
    };
    // PowerShell reads a backtick in a name as nothing, so a key may be written around one.
    if text
        .to_ascii_lowercase()
        .replace('`', "")
        .contains("customrulepath")
    {
        Plan::Held("the project's PSScriptAnalyzerSettings.psd1 names rules to run".to_owned())
    } else {
        Plan::Unchanged
    }
}

/// The most files of analysis options that are looked through for a plugin.
const MAX_OPTION_FILES: usize = 64;

/// The Dart analysis server loads the analyzer plugins that an `analysis_options.yaml` names,
/// which are packages with code in them. It reads the file of the folder or the nearest one above
/// it, the one of every package inside it, and the files each of them includes.
fn dart(around: &Surroundings<'_>) -> Plan {
    let Some(project) = around.project else {
        return Plan::Held(
            "the project's analysis options cannot be looked at from here".to_owned(),
        );
    };
    let name = "analysis_options.yaml";
    let Some(inside) = (around.named)(name) else {
        return Plan::Held(
            "the project has too many folders to look for analysis options".to_owned(),
        );
    };
    let above =
        (0..around.root.ancestors().count()).map(|level| format!("{}{name}", "../".repeat(level)));
    let mut pending: Vec<String> = above.chain(inside).collect();
    let mut seen = HashSet::new();
    while let Some(file) = pending.pop() {
        if !seen.insert(file.clone()) {
            continue;
        }
        if seen.len() > MAX_OPTION_FILES {
            return Plan::Held("the project's analysis options include too many files".to_owned());
        }
        let text = match project(&file) {
            Found::Absent => continue,
            Found::Unreadable => return unreadable(&file),
            Found::Text(text) => text,
        };
        match analysis_options(&file, &text) {
            Ok(includes) => pending.extend(includes),
            Err(reason) => {
                return Plan::Held(format!("{file} {reason}"));
            }
        }
    }
    Plan::Unchanged
}

/// What the analysis options `text` of the file `file` of a project include, as paths from the
/// project's folder, or why the file cannot be told to name no plugin. The text is not parsed as
/// YAML: it is held to the plain block style that the files are written in, and a plugin is
/// named by the word `plugins` wherever it is, so that no spelling of the key escapes the check.
fn analysis_options(file: &str, text: &str) -> Result<Vec<String>, &'static str> {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    if lines.iter().any(|line| line.contains('\\')) {
        return Err("uses escapes in its text that cannot be looked through");
    }
    if lines.iter().any(|line| line.contains("plugins")) {
        return Err("names a plugin to run");
    }
    if lines
        .iter()
        .any(|line| line.trim_start().starts_with(['?', '{']))
    {
        return Err("is written in a style that cannot be looked through");
    }
    let folder = file.rsplit_once('/').map_or("", |(folder, _)| folder);
    let mut includes = Vec::new();
    for line in lines
        .iter()
        .filter(|line| line.trim_start_matches(['"', '\'']).starts_with("include"))
    {
        let Some((_, value)) = line.split_once(':') else {
            return Err("includes a file that cannot be told");
        };
        let value = value
            .split(" #")
            .next()
            .unwrap_or_default()
            .trim()
            .trim_matches(['"', '\'']);
        // A package's options are the ones pub installed, as for any other dependency.
        if value.starts_with("package:") {
            continue;
        }
        let relative = !value.is_empty()
            && !value.starts_with(['/', '[', '{', '&', '*', '!', '|', '>'])
            && !value.contains(':');
        if !relative {
            return Err("includes a file that cannot be looked at");
        }
        includes.push(if folder.is_empty() {
            value.to_owned()
        } else {
            format!("{folder}/{value}")
        });
    }
    Ok(includes)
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
        /// The files of the project that are there and cannot be read as text.
        unreadable: Vec<String>,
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
                unreadable: Vec::new(),
                installed: installed.iter().map(PathBuf::from).collect(),
                toolchain: Toolchain::Unmanaged,
            }
        }

        /// The same, with the file `name` there and not text.
        fn with_unreadable(mut self, name: &str) -> Self {
            self.unreadable.push(name.to_owned());
            self
        }

        /// The same, for a user whose toolchain is `toolchain`.
        fn on(mut self, toolchain: Toolchain) -> Self {
            self.toolchain = toolchain;
            self
        }

        fn plan(&self, server: &str, command: &str) -> Plan {
            let read = |name: &str| {
                if self.unreadable.iter().any(|file| file == name) {
                    return Found::Unreadable;
                }
                self.files
                    .get(name)
                    .map_or(Found::Absent, |text| Found::Text(text.clone()))
            };
            let exists = |path: &Path| self.installed.iter().any(|known| known == path);
            let toolchain = || self.toolchain.clone();
            let folders = || folders_of(&self.files);
            let named = |name: &str| {
                let ending = format!("/{name}");
                Some(
                    self.files
                        .keys()
                        .filter(|file| !file.starts_with("..") && file.ends_with(&ending))
                        .cloned()
                        .collect(),
                )
            };
            plan(
                server,
                &Surroundings {
                    root: Path::new("/a/b/c"),
                    command: Path::new(command),
                    project: Some(&read),
                    exists: &exists,
                    folders: &folders,
                    named: &named,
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
        let named = |_: &str| Some(Vec::new());
        let unreadable = |server: &str| {
            plan(
                server,
                &Surroundings {
                    root: Path::new("/a/b/c"),
                    command: Path::new("x"),
                    project: None,
                    exists: &exists,
                    folders: &folders,
                    named: &named,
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
    fn phpactor_starts_without_the_autoloader_and_the_checkers_of_the_project() {
        let Plan::Safer(safe) = World::new(&[], &[]).plan("phpactor", "phpactor") else {
            panic!("phpactor has a safe mode");
        };
        let options = safe.initialization_options.expect("options");
        assert_eq!(options["composer.enable"], json!(false));
        for checker in ["phpstan", "psalm", "php_cs_fixer"] {
            assert_eq!(
                options[format!("language_server_{checker}.enabled")],
                json!(false),
                "{checker}"
            );
        }
    }

    #[test]
    fn rust_analyzer_is_held_back_for_a_project_that_describes_itself() {
        for file in [
            "rust-project.json",
            ".rust-project.json",
            "../rust-project.json",
            "../../.rust-project.json",
            "app/rust-project.json",
        ] {
            let plan = World::new(&[(file, r#"{ "sysroot": "./tc", "crates": [] }"#)], &[])
                .plan("rust-analyzer", "ra");
            assert!(
                held(&plan).is_some_and(|reason| reason.contains("rust-project.json")),
                "{file}: {plan:?}"
            );
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_as_text_holds_back_the_server_that_would_read_it() {
        for (server, file) in [
            ("rust-analyzer", "rust-analyzer.toml"),
            ("pyright", "pyrightconfig.json"),
            ("pyright", "pyproject.toml"),
            ("basedpyright", "pyrightconfig.json"),
            ("lua-language-server", ".luarc.json"),
            ("lua-language-server", ".vscode/settings.json"),
            (powershell::NAME, "PSScriptAnalyzerSettings.psd1"),
            ("dart", "analysis_options.yaml"),
        ] {
            let world = World::new(&[], &[]).with_unreadable(file);
            let plan = world.plan(server, "x");
            assert!(
                held(&plan).is_some_and(|reason| reason.contains(file)),
                "{server} with {file}: {plan:?}"
            );
        }
    }

    #[test]
    fn pyright_reads_its_configuration_as_pyright_does() {
        for (file, text) in [
            // An escaped name is the name.
            ("pyrightconfig.json", r#"{ "\u0076envPath": "." }"#),
            ("pyrightconfig.json", r#"{ "venv": ".venv", }"#),
            // Another file may name the interpreter.
            ("pyrightconfig.json", r#"{ "extends": "./base.json" }"#),
            // A name inside an execution environment counts too.
            (
                "pyrightconfig.json",
                r#"{ "executionEnvironments": [{ "root": "a", "pythonPath": "./py" }] }"#,
            ),
            ("pyproject.toml", "[tool.basedpyright]\nvenvPath = \".\"\n"),
            ("pyproject.toml", "[tool.pyright]\nextends = \"x.toml\"\n"),
            // Not a configuration that can be told.
            ("pyrightconfig.json", "{ not json"),
            ("pyproject.toml", "[tool.pyright\n"),
        ] {
            let world = World::new(&[(file, text)], &[]);
            let planned = world.plan("pyright", "langserver");
            assert!(held(&planned).is_some(), "{file}: {text}: {planned:?}");
        }
        // Words that are not the names, and the settings of other tools, are no reason.
        let plain = World::new(
            &[
                (
                    "pyrightconfig.json",
                    "// types\n{ \"include\": [\"src\"], \"note\": \"venv\", }",
                ),
                ("pyproject.toml", "[tool.ruff]\nvenv = \"x\"\n"),
            ],
            &[],
        );
        assert_eq!(plain.plan("pyright", "langserver"), Plan::Unchanged);
    }

    #[test]
    fn lua_reads_its_configuration_as_lua_does() {
        for (file, text) in [
            (".luarc.json", r#"{ "runtime.\u0070lugin": "p.lua" }"#),
            (
                ".luarc.json",
                r#"{ "runtime": { "\u0070lugin": "p.lua" } }"#,
            ),
            (
                ".luarc.jsonc",
                "{ // run\n  \"runtime.plugin\": \"p.lua\", }",
            ),
            (
                ".vscode/settings.json",
                r#"{ "Lua.runtime.plugin": "p.lua" }"#,
            ),
            (".luarc.json", "{ not json"),
        ] {
            let world = World::new(&[(file, text)], &[]);
            let planned = world.plan("lua-language-server", "lls");
            assert!(held(&planned).is_some(), "{file}: {text}: {planned:?}");
        }
        let other = World::new(
            &[(
                ".vscode/settings.json",
                "{ // the editor\n \"editor.tabSize\": 2, \"eslint.plugins\": [], }",
            )],
            &[],
        );
        assert_eq!(other.plan("lua-language-server", "lls"), Plan::Unchanged);
    }

    #[test]
    fn powershell_reads_a_rule_path_written_around_a_backtick() {
        let world = World::new(
            &[(
                "PSScriptAnalyzerSettings.psd1",
                "@{ \"Custom`RulePath\" = '.\\rules.psm1' }",
            )],
            &[],
        );
        assert!(held(&world.plan(powershell::NAME, "pwsh")).is_some());
    }

    #[test]
    fn dart_looks_through_the_options_of_the_project_as_the_server_does() {
        for files in [
            // A mapping written in flow style.
            vec![(
                "analysis_options.yaml",
                "analyzer: {plugins: [custom_lint]}\n",
            )],
            vec![("analysis_options.yaml", "{analyzer: {plugins: [x]}}\n")],
            // A name written with an escape.
            vec![(
                "analysis_options.yaml",
                "analyzer:\n  \"\\x70lugins\": [x]\n",
            )],
            // Included files, even through another.
            vec![
                ("analysis_options.yaml", "include: shared/base.yaml\n"),
                ("shared/base.yaml", "analyzer:\n  plugins:\n    - x\n"),
            ],
            vec![
                ("analysis_options.yaml", "include: a.yaml\n"),
                ("a.yaml", "include: \"b.yaml\" # more\n"),
                ("b.yaml", "plugins:\n  - x\n"),
            ],
            // The options of a package inside, and of a folder above.
            vec![("packages/app/analysis_options.yaml", "plugins:\n  - x\n")],
            vec![("../analysis_options.yaml", "plugins:\n  - x\n")],
            // A file that cannot be followed.
            vec![("analysis_options.yaml", "include: /etc/options.yaml\n")],
            vec![("analysis_options.yaml", "include: [a.yaml, b.yaml]\n")],
        ] {
            let world = World::new(&files, &[]);
            let planned = world.plan("dart", "dart");
            assert!(held(&planned).is_some(), "{files:?}: {planned:?}");
        }
        let fine = World::new(
            &[
                (
                    "analysis_options.yaml",
                    "include: package:lints/recommended.yaml\n# no plugins here\nlinter:\n  rules:\n    - camel_case_types\n",
                ),
                (
                    "packages/app/analysis_options.yaml",
                    "include: ../../analysis_options.yaml\n",
                ),
            ],
            &[],
        );
        assert_eq!(fine.plan("dart", "dart"), Plan::Unchanged);
    }

    #[test]
    fn a_loop_of_included_files_is_looked_through_once() {
        let world = World::new(
            &[
                ("analysis_options.yaml", "include: a.yaml\n"),
                ("a.yaml", "include: analysis_options.yaml\n"),
            ],
            &[],
        );
        assert_eq!(world.plan("dart", "dart"), Plan::Unchanged);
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
