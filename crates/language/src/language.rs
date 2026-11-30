//! Language definitions and their lazily compiled queries.

use std::sync::{Arc, OnceLock};

use thiserror::Error;
use tree_sitter::Query;

use crate::{
    highlight::{Role, role_for_capture},
    registry,
};

/// Static description of a bundled language.
pub(crate) struct Def {
    pub name: &'static str,
    /// Lowercase names accepted by [`crate::LanguageRegistry::by_name`], for
    /// Markdown info strings and similar; the lowercase `name` always works.
    pub aliases: &'static [&'static str],
    pub extensions: &'static [&'static str],
    /// Whole file names, each with at most one `*` standing for any run of
    /// characters: `.env.*` takes `.env.local` and `.env.example`. Lookup
    /// goes through the definitions in order, so the first match wins.
    pub file_names: &'static [&'static str],
    /// Interpreter names recognised in a `#!` line, without version suffix.
    pub interpreters: &'static [&'static str],
    pub line_comment: Option<&'static str>,
    pub block_comment: Option<(&'static str, &'static str)>,
    pub grammar: fn() -> tree_sitter::Language,
    /// Query sources, concatenated in order. Later patterns win over earlier
    /// ones for the same text, so overrides go last.
    pub highlights: &'static [&'static str],
    pub injections: Option<&'static str>,
    /// Internal grammars (Markdown's inline half) that are only reachable
    /// through injection.
    pub hidden: bool,
}

/// A query that failed to compile.
///
/// Bundled queries are checked by the test suite, so this only shows up when
/// a grammar and its query drift apart after a dependency update.
#[derive(Debug, Clone, Error)]
#[error("invalid {kind} query for {language}: {message}")]
pub struct QueryCompileError {
    /// Display name of the language.
    pub language: &'static str,
    /// `"highlight"` or `"injection"`.
    pub kind: &'static str,
    /// Message from tree-sitter, with the location of the problem.
    pub message: String,
}

pub(crate) struct HighlightQuery {
    pub query: Query,
    /// Role per capture index of `query`.
    pub roles: Vec<Option<Role>>,
}

pub(crate) struct InjectionQuery {
    pub query: Query,
    pub content: u32,
    /// Capture whose text names the language, when the query has one.
    pub language: Option<u32>,
    /// Language fixed by `#set! injection.language` per pattern.
    pub fixed_language: Vec<Option<Box<str>>>,
}

/// A language the editor can parse and highlight.
///
/// Obtained from a [`crate::LanguageRegistry`]. The grammar is available
/// immediately; queries are compiled on first use.
pub struct Language {
    def: &'static Def,
    grammar: tree_sitter::Language,
    highlights: OnceLock<Result<HighlightQuery, QueryCompileError>>,
    injections: OnceLock<Result<Option<InjectionQuery>, QueryCompileError>>,
}

impl Language {
    pub(crate) fn new(def: &'static Def) -> Self {
        Self {
            def,
            grammar: (def.grammar)(),
            highlights: OnceLock::new(),
            injections: OnceLock::new(),
        }
    }

    /// Display name, such as `"Rust"` or `"TypeScript"`.
    pub fn name(&self) -> &str {
        self.def.name
    }

    /// Prefix that comments out a line, including the separating space.
    pub fn line_comment(&self) -> Option<&str> {
        self.def.line_comment
    }

    /// Opening and closing delimiters of a block comment.
    pub fn block_comment(&self) -> Option<(&str, &str)> {
        self.def.block_comment
    }

    /// Whether files of this language are `KEY=value` lists whose values are
    /// secrets, which [`crate::secrets`] finds so an editor can hide them.
    pub fn holds_secrets(&self) -> bool {
        self.def.name == DOTENV
    }

    /// Compiles the queries now instead of on first use.
    ///
    /// Compilation takes a few milliseconds per language, so callers that
    /// know which language a file needs can do it off the UI thread.
    pub fn warm_up(&self) -> Result<(), QueryCompileError> {
        self.highlight_query()?;
        self.injection_query()?;
        Ok(())
    }

    pub(crate) fn def(&self) -> &'static Def {
        self.def
    }

    pub(crate) fn grammar(&self) -> &tree_sitter::Language {
        &self.grammar
    }

    pub(crate) fn same_language(&self, other: &Language) -> bool {
        std::ptr::eq(self.def, other.def)
    }

    /// Finds the language an injection names.
    pub(crate) fn resolve_injection(name: &str) -> Option<Arc<Language>> {
        registry::global().by_name(name)
    }

    pub(crate) fn highlight_query(&self) -> Result<&HighlightQuery, QueryCompileError> {
        self.highlights
            .get_or_init(|| compile_highlights(self).inspect_err(log_failure))
            .as_ref()
            .map_err(Clone::clone)
    }

    pub(crate) fn injection_query(&self) -> Result<Option<&InjectionQuery>, QueryCompileError> {
        self.injections
            .get_or_init(|| compile_injections(self).inspect_err(log_failure))
            .as_ref()
            .map(Option::as_ref)
            .map_err(Clone::clone)
    }
}

fn log_failure(error: &QueryCompileError) {
    tracing::error!(%error, "bundled query does not compile; the language stays unhighlighted");
}

fn compile_highlights(language: &Language) -> Result<HighlightQuery, QueryCompileError> {
    let source = language.def.highlights.join("\n");
    let query = Query::new(&language.grammar, &source).map_err(|e| QueryCompileError {
        language: language.def.name,
        kind: "highlight",
        message: e.to_string(),
    })?;
    let roles = query
        .capture_names()
        .iter()
        .map(|name| role_for_capture(name))
        .collect();
    Ok(HighlightQuery { query, roles })
}

fn compile_injections(language: &Language) -> Result<Option<InjectionQuery>, QueryCompileError> {
    let Some(source) = language.def.injections else {
        return Ok(None);
    };
    let query = Query::new(&language.grammar, source).map_err(|e| QueryCompileError {
        language: language.def.name,
        kind: "injection",
        message: e.to_string(),
    })?;
    let Some(content) = query.capture_index_for_name("injection.content") else {
        return Ok(None);
    };
    let language_capture = query.capture_index_for_name("injection.language");
    let fixed_language = (0..query.pattern_count())
        .map(|pattern| {
            query
                .property_settings(pattern)
                .iter()
                .find(|p| &*p.key == "injection.language")
                .and_then(|p| p.value.clone())
        })
        .collect();
    Ok(Some(InjectionQuery {
        query,
        content,
        language: language_capture,
        fixed_language,
    }))
}

fn rust() -> tree_sitter::Language {
    tree_sitter_rust::LANGUAGE.into()
}
fn toml() -> tree_sitter::Language {
    tree_sitter_toml_ng::LANGUAGE.into()
}
fn json() -> tree_sitter::Language {
    tree_sitter_json::LANGUAGE.into()
}
fn javascript() -> tree_sitter::Language {
    tree_sitter_javascript::LANGUAGE.into()
}
fn typescript() -> tree_sitter::Language {
    tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()
}
fn tsx() -> tree_sitter::Language {
    tree_sitter_typescript::LANGUAGE_TSX.into()
}
fn python() -> tree_sitter::Language {
    tree_sitter_python::LANGUAGE.into()
}
fn go() -> tree_sitter::Language {
    tree_sitter_go::LANGUAGE.into()
}
fn java() -> tree_sitter::Language {
    tree_sitter_java::LANGUAGE.into()
}
fn kotlin() -> tree_sitter::Language {
    tree_sitter_kotlin_ng::LANGUAGE.into()
}
fn c() -> tree_sitter::Language {
    tree_sitter_c::LANGUAGE.into()
}
fn cpp() -> tree_sitter::Language {
    tree_sitter_cpp::LANGUAGE.into()
}
fn html() -> tree_sitter::Language {
    tree_sitter_html::LANGUAGE.into()
}
fn css() -> tree_sitter::Language {
    tree_sitter_css::LANGUAGE.into()
}
fn bash() -> tree_sitter::Language {
    tree_sitter_bash::LANGUAGE.into()
}
fn yaml() -> tree_sitter::Language {
    tree_sitter_yaml::LANGUAGE.into()
}
fn markdown() -> tree_sitter::Language {
    tree_sitter_md::LANGUAGE.into()
}
fn markdown_inline() -> tree_sitter::Language {
    tree_sitter_md::INLINE_LANGUAGE.into()
}
fn lua() -> tree_sitter::Language {
    tree_sitter_lua::LANGUAGE.into()
}
fn luau() -> tree_sitter::Language {
    tree_sitter_luau::LANGUAGE.into()
}

fn http() -> tree_sitter::Language {
    tree_sitter_http::LANGUAGE.into()
}
fn properties() -> tree_sitter::Language {
    tree_sitter_properties::LANGUAGE.into()
}
fn ini() -> tree_sitter::Language {
    tree_sitter_ini::LANGUAGE.into()
}
fn dockerfile() -> tree_sitter::Language {
    tree_sitter_containerfile::LANGUAGE.into()
}
fn make() -> tree_sitter::Language {
    tree_sitter_make::LANGUAGE.into()
}
fn xml() -> tree_sitter::Language {
    tree_sitter_xml::LANGUAGE_XML.into()
}

/// Name of the language of `.env` files.
const DOTENV: &str = "Dotenv";

const SLASH_LINE: Option<&str> = Some("// ");
const HASH_LINE: Option<&str> = Some("# ");
const C_BLOCK: Option<(&str, &str)> = Some(("/*", "*/"));

/// Every bundled language. Order is the order of [`crate::LanguageRegistry::names`].
pub(crate) static DEFS: &[Def] = &[
    Def {
        name: "Rust",
        aliases: &["rs"],
        extensions: &["rs"],
        file_names: &[],
        interpreters: &[],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: rust,
        highlights: &[
            tree_sitter_rust::HIGHLIGHTS_QUERY,
            include_str!("../queries/rust.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "TOML",
        aliases: &[],
        extensions: &["toml"],
        file_names: &[
            "Cargo.lock",
            "Pipfile",
            "poetry.lock",
            "uv.lock",
            "pdm.lock",
            "Gopkg.lock",
            "rust-toolchain",
        ],
        interpreters: &[],
        line_comment: Some("# "),
        block_comment: None,
        grammar: toml,
        highlights: &[include_str!("../queries/toml.scm")],
        injections: None,
        hidden: false,
    },
    Def {
        name: "JSON",
        aliases: &[],
        extensions: &["json"],
        file_names: &["Pipfile.lock", "composer.lock", "flake.lock", "deno.lock"],
        interpreters: &[],
        line_comment: None,
        block_comment: None,
        grammar: json,
        highlights: &[
            tree_sitter_json::HIGHLIGHTS_QUERY,
            include_str!("../queries/json.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "JavaScript",
        aliases: &["js", "jsx", "node"],
        extensions: &["js", "mjs", "cjs", "jsx"],
        file_names: &[],
        interpreters: &["node", "nodejs", "deno", "bun"],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: javascript,
        highlights: &[
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "TypeScript",
        aliases: &["ts"],
        extensions: &["ts", "mts", "cts"],
        file_names: &[],
        interpreters: &["ts-node", "tsx"],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: typescript,
        highlights: &[
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "TSX",
        aliases: &[],
        extensions: &["tsx"],
        file_names: &[],
        interpreters: &[],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: tsx,
        highlights: &[
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Python",
        aliases: &["py", "python3"],
        extensions: &["py", "pyi", "pyw"],
        file_names: &[],
        interpreters: &["python", "python3", "pypy"],
        line_comment: Some("# "),
        block_comment: None,
        grammar: python,
        highlights: &[
            tree_sitter_python::HIGHLIGHTS_QUERY,
            include_str!("../queries/python.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Go",
        aliases: &["golang"],
        extensions: &["go"],
        file_names: &[],
        interpreters: &[],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: go,
        highlights: &[
            tree_sitter_go::HIGHLIGHTS_QUERY,
            include_str!("../queries/go.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Java",
        aliases: &[],
        extensions: &["java"],
        file_names: &[],
        interpreters: &[],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: java,
        highlights: &[
            tree_sitter_java::HIGHLIGHTS_QUERY,
            include_str!("../queries/java.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Kotlin",
        aliases: &[],
        extensions: &["kt", "kts"],
        file_names: &[],
        interpreters: &[],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: kotlin,
        highlights: &[include_str!("../queries/kotlin.scm")],
        injections: None,
        hidden: false,
    },
    Def {
        name: "C",
        aliases: &[],
        extensions: &["c", "h"],
        file_names: &[],
        interpreters: &[],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: c,
        highlights: &[tree_sitter_c::HIGHLIGHT_QUERY],
        injections: None,
        hidden: false,
    },
    Def {
        name: "C++",
        aliases: &["cpp", "cc", "cxx"],
        extensions: &["cc", "cpp", "cxx", "hpp", "hh", "hxx"],
        file_names: &[],
        interpreters: &[],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: cpp,
        // The C++ query only adds to the C one.
        highlights: &[
            tree_sitter_c::HIGHLIGHT_QUERY,
            tree_sitter_cpp::HIGHLIGHT_QUERY,
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "HTML",
        aliases: &["htm"],
        // Components of Vue and Svelte are HTML with a script and a style in it.
        extensions: &["html", "htm", "vue", "svelte"],
        file_names: &[],
        interpreters: &[],
        line_comment: None,
        block_comment: Some(("<!-- ", " -->")),
        grammar: html,
        highlights: &[tree_sitter_html::HIGHLIGHTS_QUERY],
        injections: Some(tree_sitter_html::INJECTIONS_QUERY),
        hidden: false,
    },
    Def {
        name: "CSS",
        aliases: &[],
        // SCSS and Less are read as CSS, which most of what they hold is.
        extensions: &["css", "scss", "less"],
        file_names: &[],
        interpreters: &[],
        line_comment: None,
        block_comment: Some(("/*", "*/")),
        grammar: css,
        highlights: &[tree_sitter_css::HIGHLIGHTS_QUERY],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Bash",
        aliases: &["sh", "shell", "zsh", "shellscript"],
        extensions: &["sh", "bash", "zsh"],
        file_names: &[
            ".bashrc",
            ".bash_profile",
            ".bash_login",
            ".bash_logout",
            ".bash_aliases",
            ".zshrc",
            ".zshenv",
            ".zprofile",
            ".zlogin",
            ".zlogout",
            ".profile",
            ".envrc",
            "PKGBUILD",
        ],
        interpreters: &["sh", "bash", "zsh", "dash", "ash", "ksh"],
        line_comment: Some("# "),
        block_comment: None,
        grammar: bash,
        highlights: &[tree_sitter_bash::HIGHLIGHT_QUERY],
        injections: None,
        hidden: false,
    },
    Def {
        name: "YAML",
        aliases: &["yml"],
        extensions: &["yml", "yaml"],
        // A Procfile maps process names to commands, and a `.prettierrc`
        // is YAML or JSON, which a YAML grammar reads either way.
        file_names: &[
            "Procfile",
            ".prettierrc",
            ".clang-format",
            ".clang-tidy",
            ".yamllint",
        ],
        interpreters: &[],
        line_comment: Some("# "),
        block_comment: None,
        grammar: yaml,
        highlights: &[tree_sitter_yaml::HIGHLIGHTS_QUERY],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Markdown",
        aliases: &["md"],
        extensions: &["md", "markdown"],
        file_names: &[],
        interpreters: &[],
        line_comment: None,
        block_comment: Some(("<!-- ", " -->")),
        grammar: markdown,
        highlights: &[tree_sitter_md::HIGHLIGHT_QUERY_BLOCK],
        injections: Some(tree_sitter_md::INJECTION_QUERY_BLOCK),
        hidden: false,
    },
    Def {
        name: "Markdown Inline",
        aliases: &["markdown_inline"],
        extensions: &[],
        file_names: &[],
        interpreters: &[],
        line_comment: None,
        block_comment: None,
        grammar: markdown_inline,
        highlights: &[tree_sitter_md::HIGHLIGHT_QUERY_INLINE],
        injections: Some(tree_sitter_md::INJECTION_QUERY_INLINE),
        hidden: true,
    },
    Def {
        name: "Lua",
        aliases: &[],
        extensions: &["lua"],
        file_names: &[],
        interpreters: &["lua", "luajit"],
        line_comment: Some("-- "),
        block_comment: Some(("--[[", "]]")),
        grammar: lua,
        highlights: &[
            tree_sitter_lua::HIGHLIGHTS_QUERY,
            include_str!("../queries/lua.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Luau",
        aliases: &[],
        extensions: &["luau"],
        file_names: &[],
        interpreters: &["luau"],
        line_comment: Some("-- "),
        block_comment: Some(("--[[", "]]")),
        grammar: luau,
        highlights: &[include_str!("../queries/luau.scm")],
        injections: None,
        hidden: false,
    },
    Def {
        name: "JSONC",
        aliases: &["jsonc", "json with comments"],
        extensions: &["jsonc", "code-workspace"],
        // Configuration files that tools read with comments allowed.
        file_names: &[
            "tsconfig*.json",
            "jsconfig*.json",
            ".babelrc",
            ".eslintrc",
            ".swcrc",
            // The configuration of Luau projects.
            ".luaurc",
            ".jshintrc",
            ".stylelintrc",
            ".hintrc",
            "bun.lock",
        ],
        interpreters: &[],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: json,
        highlights: &[
            tree_sitter_json::HIGHLIGHTS_QUERY,
            include_str!("../queries/json.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: DOTENV,
        aliases: &["env", "dotenv"],
        extensions: &[],
        file_names: &[".env", ".env.*", "*.env"],
        interpreters: &[],
        line_comment: HASH_LINE,
        block_comment: None,
        grammar: properties,
        highlights: &[
            tree_sitter_properties::HIGHLIGHTS_QUERY,
            include_str!("../queries/dotenv.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Properties",
        aliases: &["java-properties"],
        extensions: &["properties"],
        file_names: &[".npmrc", ".yarnrc", ".pnpmrc"],
        interpreters: &[],
        line_comment: HASH_LINE,
        block_comment: None,
        grammar: properties,
        highlights: &[tree_sitter_properties::HIGHLIGHTS_QUERY],
        injections: None,
        hidden: false,
    },
    Def {
        name: "INI",
        aliases: &["cfg", "editorconfig"],
        extensions: &["ini", "cfg", "inf", "desktop"],
        file_names: &[
            ".editorconfig",
            ".gitconfig",
            ".gitmodules",
            ".pylintrc",
            ".flake8",
        ],
        interpreters: &[],
        line_comment: HASH_LINE,
        block_comment: None,
        grammar: ini,
        highlights: &[
            tree_sitter_ini::HIGHLIGHTS_QUERY,
            include_str!("../queries/ini.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Ignore",
        aliases: &["gitignore", "ignore file"],
        extensions: &[],
        file_names: &[".*ignore"],
        interpreters: &[],
        line_comment: HASH_LINE,
        block_comment: None,
        grammar: properties,
        highlights: &[include_str!("../queries/ignore.scm")],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Git Attributes",
        aliases: &["gitattributes"],
        extensions: &[],
        file_names: &[".gitattributes", "gitattributes"],
        interpreters: &[],
        line_comment: HASH_LINE,
        block_comment: None,
        grammar: properties,
        highlights: &[include_str!("../queries/gitattributes.scm")],
        injections: None,
        hidden: false,
    },
    Def {
        name: "CODEOWNERS",
        aliases: &["codeowners"],
        extensions: &[],
        file_names: &["CODEOWNERS"],
        interpreters: &[],
        line_comment: HASH_LINE,
        block_comment: None,
        grammar: properties,
        highlights: &[include_str!("../queries/codeowners.scm")],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Dockerfile",
        aliases: &["docker", "containerfile"],
        extensions: &["dockerfile"],
        file_names: &[
            "Dockerfile",
            "Dockerfile.*",
            "Containerfile",
            "Containerfile.*",
        ],
        interpreters: &[],
        line_comment: HASH_LINE,
        block_comment: None,
        grammar: dockerfile,
        highlights: &[tree_sitter_containerfile::HIGHLIGHTS_QUERY],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Makefile",
        aliases: &["make"],
        extensions: &["mk", "mak"],
        file_names: &["Makefile", "Makefile.*", "GNUmakefile", "BSDmakefile"],
        interpreters: &[],
        line_comment: HASH_LINE,
        block_comment: None,
        grammar: make,
        highlights: &[
            tree_sitter_make::HIGHLIGHTS_QUERY,
            include_str!("../queries/make.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "XML",
        aliases: &["svg", "xaml", "plist"],
        // The kinds of file that are XML though no one calls them that:
        // project files, XAML, SVG, property lists and Android layouts. The
        // built-in formatter takes the same ones, which a test keeps true.
        extensions: &[
            "xml",
            "csproj",
            "vbproj",
            "fsproj",
            "vcxproj",
            "props",
            "targets",
            "nuspec",
            "resx",
            "xaml",
            "axaml",
            "svg",
            "plist",
            "xsd",
            "xsl",
            "xslt",
            "wsdl",
            "config",
            "manifest",
            "storyboard",
            "xib",
            "rss",
            "atom",
            "gpx",
            "kml",
            "ui",
            "glade",
            "iml",
            "launch",
            "xliff",
            "ruleset",
            "appxmanifest",
            "pubxml",
            "slnx",
            "csl",
            "mm",
            "rdf",
            "xhtml",
            "fxml",
            "mxml",
        ],
        file_names: &[],
        interpreters: &[],
        line_comment: None,
        block_comment: Some(("<!-- ", " -->")),
        grammar: xml,
        highlights: &[
            tree_sitter_xml::XML_HIGHLIGHT_QUERY,
            include_str!("../queries/xml.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "HTTP",
        aliases: &["http", "rest"],
        extensions: &["http", "rest"],
        file_names: &[],
        interpreters: &[],
        line_comment: Some("# "),
        block_comment: None,
        grammar: http,
        highlights: &[include_str!("../queries/http.scm")],
        injections: Some(include_str!("../queries/http_injections.scm")),
        hidden: false,
    },
];
