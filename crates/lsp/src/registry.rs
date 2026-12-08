use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::ServerConfig;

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
    name: "typescript-language-server",
    command: "typescript-language-server",
    args: &["--stdio"],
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
const CLANGD: Spec = Spec {
    name: "clangd",
    command: "clangd",
    args: &[],
    language_ids: &["c", "cpp"],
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
    ("TypeScript", "typescript", &[TYPESCRIPT_SERVER]),
    ("TSX", "typescriptreact", &[TYPESCRIPT_SERVER]),
    ("JavaScript", "javascript", &[TYPESCRIPT_SERVER]),
    ("Python", "python", &[BASEDPYRIGHT, PYRIGHT, PYLSP]),
    ("Go", "go", &[single("gopls", "gopls", &[], &["go"])]),
    ("Java", "java", &[single("jdtls", "jdtls", &[], &["java"])]),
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
];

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
        "typescript-language-server" => "npm install -g typescript-language-server typescript",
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
        _ => return None,
    })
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

    /// Like [`find`](Self::find), with `resolve` saying where an executable is, or that it is
    /// nowhere: for servers that run where this machine's `PATH` does not apply. Nothing is
    /// cached.
    pub fn find_with(
        &self,
        language: &str,
        mut resolve: impl FnMut(&Path) -> Option<PathBuf>,
    ) -> Option<ServerConfig> {
        self.entry(language)?.servers.iter().find_map(|server| {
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
        let toml = &registry.entry("TOML").expect("toml").servers[0];
        assert_eq!(toml.args, ["lsp", "stdio"]);
        let luau = &registry.entry("Luau").expect("luau").servers[0];
        assert_eq!(
            (luau.name.as_str(), luau.args.as_slice()),
            ("luau-lsp", ["lsp".to_owned()].as_slice())
        );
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
        assert_eq!(registry.entries().len(), 21);
    }
}
