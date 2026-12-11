use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::ServerConfig;
use crate::powershell;
use crate::typescript::{self, Pick, Shortfall};

/// How the editor refers to a language, its LSP id and the servers that can handle it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageEntry {
    /// Language name as shown in the status bar, such as `TypeScript`.
    pub language: String,
    /// Language id sent in `textDocument/didOpen`, such as `typescript`.
    pub language_id: String,
    /// Candidate servers, best first. `command` is a bare name until resolved by `find`.
    pub servers: Vec<ServerConfig>,
}

struct Spec {
    name: &'static str,
    command: &'static str,
    args: &'static [&'static str],
    language_ids: &'static [&'static str],
}

const TYPESCRIPT_SERVER: Spec = Spec {
    name: typescript::CLASSIC,
    command: "typescript-language-server",
    args: &["--stdio"],
    language_ids: &["typescript", "typescriptreact", "javascript"],
};
const TYPESCRIPT_NATIVE: Spec = Spec {
    name: typescript::NATIVE,
    command: "tsgo",
    args: &typescript::NATIVE_ARGS,
    language_ids: &["typescript", "typescriptreact", "javascript"],
};
const BASEDPYRIGHT: Spec = Spec {
    name: "basedpyright",
    command: "basedpyright-langserver",
    args: &["--stdio"],
    language_ids: &["python"],
};
const PYRIGHT: Spec = Spec {
    name: "pyright",
    command: "pyright-langserver",
    args: &["--stdio"],
    language_ids: &["python"],
};
const PYLSP: Spec = Spec {
    name: "pylsp",
    command: "pylsp",
    args: &[],
    language_ids: &["python"],
};
// The program is the PowerShell that runs the server; the arguments are made when it is found,
// as they name where the server was installed.
const POWERSHELL_SERVER: Spec = Spec {
    name: powershell::NAME,
    command: "pwsh",
    args: &[],
    language_ids: &[powershell::LANGUAGE_ID],
};
const CLANGD: Spec = Spec {
    name: "clangd",
    command: "clangd",
    args: &[],
    language_ids: &["c", "cpp"],
};

const INTELEPHENSE: Spec = Spec {
    name: "intelephense",
    command: "intelephense",
    args: &["--stdio"],
    language_ids: &["php"],
};
const PHPACTOR: Spec = Spec {
    name: "phpactor",
    command: "phpactor",
    args: &["language-server"],
    language_ids: &["php"],
};
const CSHARP_LS: Spec = Spec {
    name: "csharp-ls",
    command: "csharp-ls",
    args: &[],
    language_ids: &["csharp"],
};
const OMNISHARP: Spec = Spec {
    name: "OmniSharp",
    command: "OmniSharp",
    args: &["-lsp"],
    language_ids: &["csharp"],
};
const RUBY_LSP: Spec = Spec {
    name: "ruby-lsp",
    command: "ruby-lsp",
    args: &[],
    language_ids: &["ruby"],
};
const SOLARGRAPH: Spec = Spec {
    name: "solargraph",
    command: "solargraph",
    args: &["stdio"],
    language_ids: &["ruby"],
};
const KOTLIN_LSP: Spec = Spec {
    name: "kotlin-lsp",
    command: "kotlin-lsp",
    args: &["--stdio"],
    language_ids: &["kotlin"],
};
const KOTLIN_LANGUAGE_SERVER: Spec = Spec {
    name: "kotlin-language-server",
    command: "kotlin-language-server",
    args: &[],
    language_ids: &["kotlin"],
};

const fn single(
    name: &'static str,
    command: &'static str,
    args: &'static [&'static str],
    language_ids: &'static [&'static str],
) -> Spec {
    Spec {
        name,
        command,
        args,
        language_ids,
    }
}

// (language, language id, servers by priority)
const BUILTIN: &[(&str, &str, &[Spec])] = &[
    (
        "Rust",
        "rust",
        &[single("rust-analyzer", "rust-analyzer", &[], &["rust"])],
    ),
    (
        "TypeScript",
        "typescript",
        &[TYPESCRIPT_NATIVE, TYPESCRIPT_SERVER],
    ),
    (
        "TSX",
        "typescriptreact",
        &[TYPESCRIPT_NATIVE, TYPESCRIPT_SERVER],
    ),
    (
        "JavaScript",
        "javascript",
        &[TYPESCRIPT_NATIVE, TYPESCRIPT_SERVER],
    ),
    ("Python", "python", &[BASEDPYRIGHT, PYRIGHT, PYLSP]),
    ("Go", "go", &[single("gopls", "gopls", &[], &["go"])]),
    ("Java", "java", &[single("jdtls", "jdtls", &[], &["java"])]),
    ("Kotlin", "kotlin", &[KOTLIN_LSP, KOTLIN_LANGUAGE_SERVER]),
    ("C", "c", &[CLANGD]),
    ("C++", "cpp", &[CLANGD]),
    (
        "Lua",
        "lua",
        &[single(
            "lua-language-server",
            "lua-language-server",
            &[],
            &["lua"],
        )],
    ),
    (
        "Luau",
        "luau",
        &[single("luau-lsp", "luau-lsp", &["lsp"], &["luau"])],
    ),
    (
        "Bash",
        "shellscript",
        &[single(
            "bash-language-server",
            "bash-language-server",
            &["start"],
            &["shellscript"],
        )],
    ),
    (
        "JSON",
        "json",
        &[single(
            "vscode-json-language-server",
            "vscode-json-language-server",
            &["--stdio"],
            &["json"],
        )],
    ),
    (
        "JSONC",
        "jsonc",
        &[single(
            "vscode-json-language-server",
            "vscode-json-language-server",
            &["--stdio"],
            &["jsonc"],
        )],
    ),
    (
        "CSS",
        "css",
        &[single(
            "vscode-css-language-server",
            "vscode-css-language-server",
            &["--stdio"],
            &["css"],
        )],
    ),
    (
        "SCSS",
        "scss",
        &[single(
            "vscode-css-language-server",
            "vscode-css-language-server",
            &["--stdio"],
            &["scss"],
        )],
    ),
    (
        "Less",
        "less",
        &[single(
            "vscode-css-language-server",
            "vscode-css-language-server",
            &["--stdio"],
            &["less"],
        )],
    ),
    (
        "HTML",
        "html",
        &[single(
            "vscode-html-language-server",
            "vscode-html-language-server",
            &["--stdio"],
            &["html"],
        )],
    ),
    (
        "YAML",
        "yaml",
        &[single(
            "yaml-language-server",
            "yaml-language-server",
            &["--stdio"],
            &["yaml"],
        )],
    ),
    (
        "TOML",
        "toml",
        &[single("taplo", "taplo", &["lsp", "stdio"], &["toml"])],
    ),
    (
        "Markdown",
        "markdown",
        &[single("marksman", "marksman", &["server"], &["markdown"])],
    ),
    ("PHP", "php", &[INTELEPHENSE, PHPACTOR]),
    ("PowerShell", powershell::LANGUAGE_ID, &[POWERSHELL_SERVER]),
    ("C#", "csharp", &[CSHARP_LS, OMNISHARP]),
    ("Ruby", "ruby", &[RUBY_LSP, SOLARGRAPH]),
    ("SQL", "sql", &[single("sqls", "sqls", &[], &["sql"])]),
    (
        "Dart",
        "dart",
        &[single("dart", "dart", &["language-server"], &["dart"])],
    ),
    (
        "Swift",
        "swift",
        &[single("sourcekit-lsp", "sourcekit-lsp", &[], &["swift"])],
    ),
    (
        "Vue",
        "vue",
        &[single(
            "vue-language-server",
            "vue-language-server",
            &["--stdio"],
            &["vue"],
        )],
    ),
    (
        "Svelte",
        "svelte",
        &[single(
            "svelteserver",
            "svelteserver",
            &["--stdio"],
            &["svelte"],
        )],
    ),
    (
        "Dockerfile",
        "dockerfile",
        &[single(
            "docker-langserver",
            "docker-langserver",
            &["--stdio"],
            &["dockerfile"],
        )],
    ),
    ("XML", "xml", &[single("lemminx", "lemminx", &[], &["xml"])]),
];

/// Whether `server` starts only from what is installed on this machine, as one that is run by a
/// script of its own installation is: another machine has no way to say how.
fn is_local_only(server: &ServerConfig) -> bool {
    server.name == powershell::NAME
}

/// Whether `server` is one of the two that serve TypeScript and JavaScript.
fn is_typescript(server: &ServerConfig) -> bool {
    server.name == typescript::CLASSIC || server.name == typescript::NATIVE
}

impl Spec {
    fn config(&self) -> ServerConfig {
        ServerConfig {
            name: self.name.to_owned(),
            command: PathBuf::from(self.command),
            args: self.args.iter().map(|arg| (*arg).to_owned()).collect(),
            language_ids: self
                .language_ids
                .iter()
                .map(|id| (*id).to_owned())
                .collect(),
        }
    }
}

/// How to install the server called `name`, as a command or a place to read about it; `None` for
/// a server that is not one of the built-in ones.
pub fn install_hint(name: &str) -> Option<&'static str> {
    Some(match name {
        "rust-analyzer" => "rustup component add rust-analyzer",
        "typescript-language-server" => "npm install -g typescript-language-server typescript@6",
        "tsgo" => "npm install -g @typescript/native-preview",
        powershell::NAME => {
            "the PowerShellEditorServices.zip of the latest release from github.com/PowerShell/PowerShellEditorServices, unpacked to a folder called PowerShellEditorServices in your home folder, or anywhere the editor.powershell_editor_services setting names"
        }
        "basedpyright" => "pip install basedpyright",
        "pyright" => "npm install -g pyright",
        "pylsp" => "pip install python-lsp-server",
        "gopls" => "go install golang.org/x/tools/gopls@latest",
        "clangd" => "your package manager's clangd package, such as apt install clangd",
        "lua-language-server" => "the release for the host from luals.github.io",
        "luau-lsp" => "the release for the host from github.com/JohnnyMorganz/luau-lsp",
        "bash-language-server" => "npm install -g bash-language-server",
        "vscode-json-language-server"
        | "vscode-css-language-server"
        | "vscode-html-language-server" => "npm install -g vscode-langservers-extracted",
        "yaml-language-server" => "npm install -g yaml-language-server",
        "taplo" => "cargo install taplo-cli --locked",
        "marksman" => "the release for the host from github.com/artempyanykh/marksman",
        "jdtls" => "the release from download.eclipse.org/jdtls, with its bin folder on the PATH",
        "kotlin-lsp" => {
            "the release from github.com/Kotlin/kotlin-lsp, with its folder on the PATH"
        }
        "kotlin-language-server" => {
            "the release from github.com/fwcd/kotlin-language-server, with its bin folder on the PATH"
        }
        "intelephense" => "npm install -g intelephense",
        "phpactor" => "the phar from phpactor.com, or composer global require phpactor/phpactor",
        "csharp-ls" => "dotnet tool install --global csharp-ls",
        "OmniSharp" => "the release for the host from github.com/OmniSharp/omnisharp-roslyn",
        "ruby-lsp" => "gem install ruby-lsp",
        "solargraph" => "gem install solargraph",
        "sqls" => "go install github.com/sqls-server/sqls@latest",
        "dart" => "the Dart SDK from dart.dev, which has the language server in it",
        "sourcekit-lsp" => {
            "the Swift toolchain from swift.org/install, which has it in its bin folder"
        }
        "vue-language-server" => "npm install -g @vue/language-server",
        "svelteserver" => "npm install -g svelte-language-server",
        "docker-langserver" => "npm install -g dockerfile-language-server-nodejs",
        "lemminx" => "the release for the host from github.com/eclipse/lemminx",
        _ => return None,
    })
}

/// The folder a server is wanted for.
#[derive(Debug, Clone, Copy)]
pub struct Folder<'a> {
    /// The root of the project.
    pub root: &'a Path,
    /// Whether the folder is one the user trusts to run its own programs, which a server that
    /// the project keeps in its `node_modules` is.
    pub trusted: bool,
    /// Where the user says PowerShell Editor Services was unpacked to, when they do.
    pub editor_services: Option<&'a Path>,
}

/// Which language servers exist for each language, and which of them are installed.
///
/// The table is plain data so user settings can replace entries with [`set`](Self::set).
pub struct ServerRegistry {
    entries: Vec<LanguageEntry>,
    search_path: Option<OsString>,
    // Looking an executable up scans `PATH`, which is slow enough to avoid repeating.
    resolved: Mutex<HashMap<PathBuf, Option<PathBuf>>>,
}

impl Default for ServerRegistry {
    fn default() -> Self {
        Self::builtin()
    }
}

impl ServerRegistry {
    /// The servers Vireo knows about out of the box.
    pub fn builtin() -> Self {
        let mut registry = Self::empty();
        registry.entries = BUILTIN
            .iter()
            .map(|(language, language_id, specs)| LanguageEntry {
                language: (*language).to_owned(),
                language_id: (*language_id).to_owned(),
                servers: specs.iter().map(Spec::config).collect(),
            })
            .collect();
        registry
    }

    /// A registry with no languages.
    pub fn empty() -> Self {
        Self {
            entries: Vec::new(),
            search_path: None,
            resolved: Mutex::new(HashMap::new()),
        }
    }

    /// Looks executables up in `path` (a `PATH`-style list) instead of the environment's.
    #[must_use]
    pub fn with_search_path(mut self, path: impl Into<OsString>) -> Self {
        self.search_path = Some(path.into());
        self.clear_cache();
        self
    }

    /// Adds a language or replaces its servers and language id.
    pub fn set(&mut self, entry: LanguageEntry) {
        match self
            .entries
            .iter_mut()
            .find(|e| e.language == entry.language)
        {
            Some(existing) => *existing = entry,
            None => self.entries.push(entry),
        }
    }

    /// Every known language with its servers.
    pub fn entries(&self) -> &[LanguageEntry] {
        &self.entries
    }

    /// The LSP language id for a language name.
    pub fn language_id(&self, language: &str) -> Option<&str> {
        self.entry(language).map(|entry| entry.language_id.as_str())
    }

    /// The first candidate for `language` whose executable exists, with `command` set to
    /// the resolved path. Results are cached; call [`clear_cache`](Self::clear_cache) after
    /// the user installs a server.
    pub fn find(&self, language: &str) -> Option<ServerConfig> {
        self.find_with(language, |command| self.resolve(command))
    }

    /// The server for `language` in `folder`: like [`find`](Self::find), except that the
    /// servers of TypeScript and JavaScript are chosen by the TypeScript the project and the
    /// machine have, see [`typescript`](crate::typescript).
    ///
    /// # Errors
    /// Fails with what is missing when no candidate can be started.
    pub fn find_in(&self, language: &str, folder: &Folder<'_>) -> Result<ServerConfig, Shortfall> {
        let entry = self.entry(language).ok_or(Shortfall::NoServer)?;
        let mut shortfall = Shortfall::NoServer;
        let mut asked = false;
        for server in &entry.servers {
            if is_typescript(server) {
                // Both of its servers are one candidate, chosen once.
                if std::mem::replace(&mut asked, true) {
                    continue;
                }
                match self.typescript_server(folder) {
                    Ok(found) => return Ok(found),
                    Err(missing) => shortfall = missing,
                }
            } else if server.name == powershell::NAME {
                if let Some(found) = self.powershell_server(folder) {
                    return Ok(found);
                }
            } else if let Some(command) = self.resolve(&server.command) {
                return Ok(ServerConfig {
                    command,
                    ..server.clone()
                });
            }
        }
        Err(shortfall)
    }

    /// PowerShell Editor Services, started from the bundle the folder's settings name or the
    /// one in a usual place, by the PowerShell this machine has.
    fn powershell_server(&self, folder: &Folder<'_>) -> Option<ServerConfig> {
        let exists = |path: &Path| path.exists();
        let which = |name: &str| self.resolve(Path::new(name));
        let bundle = powershell::locate(
            folder.editor_services,
            &powershell::usual_folders(),
            &exists,
        )?;
        let host = powershell::host(&which)?;
        Some(powershell::config(
            host,
            &bundle,
            &powershell::scratch_folder()?,
        ))
    }

    fn typescript_server(&self, folder: &Folder<'_>) -> Result<ServerConfig, Shortfall> {
        let read = |path: &Path| std::fs::read_to_string(path).ok();
        let exists = |path: &Path| path.exists();
        let which = |name: &str| self.resolve(Path::new(name));
        let pick = typescript::choose(&typescript::Surroundings {
            root: folder.root,
            trusted: folder.trusted,
            platform: typescript::host_platform(),
            read: &read,
            exists: &exists,
            which: &which,
        })?;
        Ok(match pick {
            Pick::Classic(command) => ServerConfig {
                command,
                ..TYPESCRIPT_SERVER.config()
            },
            Pick::Native(command) => ServerConfig {
                command,
                ..TYPESCRIPT_NATIVE.config()
            },
        })
    }

    /// Like [`find`](Self::find), with `resolve` saying where an executable is, or that it is
    /// nowhere: for servers that run where this machine's `PATH` does not apply. Nothing is
    /// cached.
    pub fn find_with(
        &self,
        language: &str,
        mut resolve: impl FnMut(&Path) -> Option<PathBuf>,
    ) -> Option<ServerConfig> {
        self.entry(language)?.servers.iter().find_map(|server| {
            if is_local_only(server) {
                return None;
            }
            let command = resolve(&server.command)?;
            Some(ServerConfig {
                command,
                ..server.clone()
            })
        })
    }

    /// The servers that can handle `language`, best first, whether or not they are
    /// installed. Their `command` is the name to look up.
    pub fn candidates(&self, language: &str) -> &[ServerConfig] {
        self.entry(language)
            .map_or(&[], |entry| entry.servers.as_slice())
    }

    /// The servers that can handle `language` on another machine, best first: the ones that
    /// start from their own name, which is all that is known there.
    pub fn remote_candidates(&self, language: &str) -> Vec<ServerConfig> {
        self.candidates(language)
            .iter()
            .filter(|server| !is_local_only(server))
            .cloned()
            .collect()
    }

    /// Forgets which executables were found or missing.
    pub fn clear_cache(&self) {
        self.resolved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn entry(&self, language: &str) -> Option<&LanguageEntry> {
        self.entries.iter().find(|entry| entry.language == language)
    }

    fn resolve(&self, command: &Path) -> Option<PathBuf> {
        let mut resolved = self.resolved.lock().unwrap_or_else(PoisonError::into_inner);
        resolved
            .entry(command.to_path_buf())
            .or_insert_with(|| {
                match &self.search_path {
                    Some(path) => {
                        let cwd = std::env::current_dir().unwrap_or_default();
                        which::which_in(command, Some(path), cwd)
                    }
                    None => which::which(command),
                }
                .ok()
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;

    fn install(dir: &Path, name: &str) -> PathBuf {
        let file = if cfg!(windows) {
            dir.join(format!("{name}.exe"))
        } else {
            dir.join(name)
        };
        fs::write(&file, b"").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        file
    }

    fn registry_with(dir: &Path) -> ServerRegistry {
        let path = std::env::join_paths([dir]).expect("path");
        ServerRegistry::builtin().with_search_path(path)
    }

    #[test]
    fn builtin_covers_every_status_bar_language() {
        let registry = ServerRegistry::builtin();
        let expected = [
            ("Rust", "rust"),
            ("TypeScript", "typescript"),
            ("TSX", "typescriptreact"),
            ("JavaScript", "javascript"),
            ("Python", "python"),
            ("Go", "go"),
            ("Java", "java"),
            ("C", "c"),
            ("C++", "cpp"),
            ("Lua", "lua"),
            ("Luau", "luau"),
            ("Bash", "shellscript"),
            ("JSON", "json"),
            ("JSONC", "jsonc"),
            ("CSS", "css"),
            ("SCSS", "scss"),
            ("Less", "less"),
            ("HTML", "html"),
            ("YAML", "yaml"),
            ("TOML", "toml"),
            ("Markdown", "markdown"),
            ("Kotlin", "kotlin"),
            ("PHP", "php"),
            ("PowerShell", "powershell"),
            ("C#", "csharp"),
            ("Ruby", "ruby"),
            ("SQL", "sql"),
            ("Dart", "dart"),
            ("Swift", "swift"),
            ("Vue", "vue"),
            ("Svelte", "svelte"),
            ("Dockerfile", "dockerfile"),
            ("XML", "xml"),
        ];
        assert_eq!(registry.entries().len(), expected.len());
        for (language, id) in expected {
            assert_eq!(registry.language_id(language), Some(id), "{language}");
        }
        assert_eq!(registry.language_id("Brainfuck"), None);
    }

    #[test]
    fn every_builtin_server_says_how_to_install_it() {
        for entry in ServerRegistry::builtin().entries() {
            for server in &entry.servers {
                assert!(install_hint(&server.name).is_some(), "{}", server.name);
            }
        }
        assert_eq!(install_hint("my-own-server"), None);
    }

    #[test]
    fn candidates_are_in_priority_order() {
        let registry = ServerRegistry::builtin();
        let python: Vec<&str> = registry
            .entry("Python")
            .expect("python")
            .servers
            .iter()
            .map(|server| server.name.as_str())
            .collect();
        assert_eq!(python, ["basedpyright", "pyright", "pylsp"]);
        // On a host, where the project cannot be looked at, the native TypeScript is the better
        // of the two: the TypeScript a fresh install brings is the native one.
        let typescript: Vec<&str> = registry
            .candidates("TypeScript")
            .iter()
            .map(|server| server.name.as_str())
            .collect();
        assert_eq!(typescript, ["tsgo", "typescript-language-server"]);
        let toml = &registry.entry("TOML").expect("toml").servers[0];
        assert_eq!(toml.args, ["lsp", "stdio"]);
        let luau = &registry.entry("Luau").expect("luau").servers[0];
        assert_eq!(
            (luau.name.as_str(), luau.args.as_slice()),
            ("luau-lsp", ["lsp".to_owned()].as_slice())
        );
    }

    #[test]
    fn the_servers_of_the_languages_added_later_start_the_way_they_are_told_to() {
        let registry = ServerRegistry::builtin();
        let first = |language: &str| {
            let server = &registry.candidates(language)[0];
            (server.command.clone(), server.args.clone())
        };
        assert_eq!(
            first("Dart"),
            (PathBuf::from("dart"), vec!["language-server".to_owned()])
        );
        assert_eq!(
            first("PHP"),
            (PathBuf::from("intelephense"), vec!["--stdio".to_owned()])
        );
        assert_eq!(first("Swift"), (PathBuf::from("sourcekit-lsp"), Vec::new()));
        let ruby: Vec<&str> = registry
            .candidates("Ruby")
            .iter()
            .map(|server| server.name.as_str())
            .collect();
        assert_eq!(ruby, ["ruby-lsp", "solargraph"]);
        // Each server is told the language id of the languages it serves.
        for entry in registry.entries() {
            for server in &entry.servers {
                assert!(
                    server.language_ids.contains(&entry.language_id),
                    "{} does not serve {}",
                    server.name,
                    entry.language
                );
            }
        }
    }

    /// A project with TypeScript `version` in its `node_modules`, with the executable of the
    /// native one when it is version 7.
    fn project_with_typescript(version: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let package = dir.path().join("node_modules").join("typescript");
        fs::create_dir_all(&package).expect("mkdir");
        fs::write(
            package.join("package.json"),
            format!(r#"{{ "version": "{version}" }}"#),
        )
        .expect("write");
        if version.starts_with("7.") {
            let platform = typescript::host_platform().expect("a platform with a native build");
            let lib = dir
                .path()
                .join("node_modules/@typescript")
                .join(format!("typescript-{platform}"))
                .join("lib");
            fs::create_dir_all(&lib).expect("mkdir");
            fs::write(lib.join(if cfg!(windows) { "tsc.exe" } else { "tsc" }), b"").expect("write");
        } else {
            fs::create_dir_all(package.join("lib")).expect("mkdir");
            fs::write(package.join("lib/tsserver.js"), b"").expect("write");
        }
        dir
    }

    #[test]
    fn typescript_of_a_project_picks_the_server_that_fits_it() {
        if typescript::host_platform().is_none() {
            return;
        }
        let tools = tempfile::tempdir().expect("tempdir");
        install(tools.path(), "typescript-language-server");
        let registry = registry_with(tools.path());
        let native = project_with_typescript("7.0.2");
        let found = registry
            .find_in(
                "TypeScript",
                &Folder {
                    root: native.path(),
                    trusted: true,
                    editor_services: None,
                },
            )
            .expect("a server");
        assert_eq!(
            (found.name.as_str(), found.args.as_slice()),
            ("tsgo", ["--lsp", "--stdio"].map(String::from).as_slice())
        );
        assert!(
            found.command.starts_with(native.path()),
            "{:?}",
            found.command
        );
        let classic = project_with_typescript("5.9.3");
        let found = registry
            .find_in(
                "JavaScript",
                &Folder {
                    root: classic.path(),
                    trusted: true,
                    editor_services: None,
                },
            )
            .expect("a server");
        assert_eq!(found.name, "typescript-language-server");
        assert_eq!(found.args, ["--stdio"]);
        assert_eq!(
            found.language_ids,
            ["typescript", "typescriptreact", "javascript"]
        );
    }

    #[test]
    fn the_executable_of_a_project_that_is_not_trusted_is_not_run() {
        if typescript::host_platform().is_none() {
            return;
        }
        let tools = tempfile::tempdir().expect("tempdir");
        let project = project_with_typescript("7.0.2");
        let registry = registry_with(tools.path());
        let restricted = Folder {
            root: project.path(),
            trusted: false,
            editor_services: None,
        };
        assert_eq!(
            registry.find_in("TypeScript", &restricted),
            Err(Shortfall::NoServer)
        );
        // The server of the machine is, once there is a TypeScript beside it to drive.
        install(tools.path(), "typescript-language-server");
        registry.clear_cache();
        assert_eq!(
            registry.find_in("TypeScript", &restricted),
            Err(Shortfall::NoTypeScript)
        );
        let lib = tools.path().join("node_modules/typescript/lib");
        fs::create_dir_all(&lib).expect("mkdir");
        fs::write(lib.join("tsserver.js"), b"").expect("write");
        let found = registry.find_in("TypeScript", &restricted).expect("server");
        assert_eq!(found.name, "typescript-language-server");
    }

    #[test]
    fn languages_without_a_choice_of_their_own_are_found_as_ever() {
        let tools = tempfile::tempdir().expect("tempdir");
        install(tools.path(), "pylsp");
        let registry = registry_with(tools.path());
        let folder = Folder {
            root: tools.path(),
            trusted: true,
            editor_services: None,
        };
        assert_eq!(
            registry.find_in("Python", &folder).expect("pylsp").name,
            "pylsp"
        );
        assert_eq!(registry.find_in("Go", &folder), Err(Shortfall::NoServer));
        assert_eq!(
            registry.find_in("Brainfuck", &folder),
            Err(Shortfall::NoServer)
        );
    }

    #[test]
    fn a_server_an_extension_puts_first_is_the_one_found() {
        let tools = tempfile::tempdir().expect("tempdir");
        install(tools.path(), "own-ts");
        let mut registry = registry_with(tools.path());
        let mut entry = registry.entry("TypeScript").expect("entry").clone();
        entry.servers.insert(
            0,
            ServerConfig {
                name: "own".to_owned(),
                command: PathBuf::from("own-ts"),
                args: Vec::new(),
                language_ids: vec!["typescript".to_owned()],
            },
        );
        registry.set(entry);
        let found = registry
            .find_in(
                "TypeScript",
                &Folder {
                    root: tools.path(),
                    trusted: true,
                    editor_services: None,
                },
            )
            .expect("a server");
        assert_eq!(found.name, "own");
    }

    #[test]
    fn find_returns_the_first_installed_candidate() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pyright = install(dir.path(), "pyright-langserver");
        install(dir.path(), "pylsp");
        let registry = registry_with(dir.path());
        let found = registry.find("Python").expect("a python server");
        assert_eq!(found.name, "pyright");
        assert_eq!(found.args, ["--stdio"]);
        assert_eq!(
            fs::canonicalize(&found.command).expect("canonical"),
            fs::canonicalize(pyright).expect("canonical")
        );
    }

    #[test]
    fn find_is_none_when_nothing_is_installed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let registry = registry_with(dir.path());
        assert_eq!(registry.find("Rust"), None);
        assert_eq!(registry.find("Unknown"), None);
    }

    #[test]
    fn a_resolver_of_ones_own_decides_what_is_installed() {
        let registry = ServerRegistry::builtin();
        let found = registry
            .find_with("Python", |command| {
                (command == Path::new("pylsp")).then(|| PathBuf::from("/usr/bin/pylsp"))
            })
            .expect("pylsp");
        assert_eq!(found.name, "pylsp");
        assert_eq!(found.command, Path::new("/usr/bin/pylsp"));
        assert_eq!(registry.find_with("Python", |_| None), None);
        let names: Vec<&str> = registry
            .candidates("Python")
            .iter()
            .map(|server| server.name.as_str())
            .collect();
        assert_eq!(names, ["basedpyright", "pyright", "pylsp"]);
        assert_eq!(registry.candidates("Brainfuck"), []);
    }

    #[test]
    fn lookups_are_cached_until_cleared() {
        let dir = tempfile::tempdir().expect("tempdir");
        let registry = registry_with(dir.path());
        assert_eq!(registry.find("Go"), None);
        install(dir.path(), "gopls");
        assert_eq!(registry.find("Go"), None);
        registry.clear_cache();
        assert!(registry.find("Go").is_some());
    }

    #[test]
    fn entries_can_be_overridden() {
        let dir = tempfile::tempdir().expect("tempdir");
        install(dir.path(), "my-ra");
        let mut registry = registry_with(dir.path());
        registry.set(LanguageEntry {
            language: "Rust".to_owned(),
            language_id: "rust".to_owned(),
            servers: vec![ServerConfig {
                name: "mine".to_owned(),
                command: PathBuf::from("my-ra"),
                args: vec!["--flag".to_owned()],
                language_ids: vec!["rust".to_owned()],
            }],
        });
        let found = registry.find("Rust").expect("override");
        assert_eq!(found.name, "mine");
        assert_eq!(found.args, ["--flag"]);
        assert_eq!(registry.entries().len(), 33);
    }
}
