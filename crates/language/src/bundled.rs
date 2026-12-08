//! The languages Vireo ships: their grammars, queries and the rules that pick them.

use std::borrow::Cow;

use vireo_editor_core::Typing;

use crate::{
    bundled_more as more,
    language::DOTENV,
    spec::{Grammar, LanguageSpec, Queries, Source},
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
    pub extras: Extras,
}

/// What a bundled language has besides colors and injections: queries for folds, indentation
/// and the outline, and the way it is typed.
pub(crate) struct Extras {
    pub folds: Option<&'static str>,
    pub indents: Option<&'static str>,
    pub outline: Option<&'static str>,
    pub typing: Option<fn() -> Typing>,
}

/// A language that has none of them: its folds come from the nodes of its tree and its
/// outline from the language server.
pub(crate) const NONE: Extras = Extras {
    folds: None,
    indents: None,
    outline: None,
    typing: None,
};

impl Def {
    /// The description the registry works with.
    fn spec(&'static self) -> LanguageSpec {
        let list = |items: &'static [&'static str]| items.iter().copied().map(Cow::Borrowed);
        LanguageSpec {
            name: Cow::Borrowed(self.name),
            aliases: list(self.aliases).collect(),
            extensions: list(self.extensions).collect(),
            file_names: list(self.file_names).collect(),
            interpreters: list(self.interpreters).collect(),
            first_line: None,
            line_comment: self.line_comment.map(Cow::Borrowed),
            block_comment: self
                .block_comment
                .map(|(open, close)| (Cow::Borrowed(open), Cow::Borrowed(close))),
            grammar: Some(Grammar::Native(self.grammar)),
            queries: Queries {
                highlights: self
                    .highlights
                    .iter()
                    .copied()
                    .map(Source::Static)
                    .collect(),
                injections: self.injections.map(Source::Static).into_iter().collect(),
                folds: self.extras.folds.map(Source::Static).into_iter().collect(),
                indents: self
                    .extras
                    .indents
                    .map(Source::Static)
                    .into_iter()
                    .collect(),
                outline: self
                    .extras
                    .outline
                    .map(Source::Static)
                    .into_iter()
                    .collect(),
            },
            typing: self.extras.typing.map(|typing| typing()),
            hidden: self.hidden,
        }
    }
}

/// The description of every bundled language, in the order of
/// [`crate::LanguageRegistry::names`].
pub(crate) fn specs() -> Vec<LanguageSpec> {
    all().map(Def::spec).collect()
}

/// Every definition, the first table's and the further ones, in the order of names.
fn all() -> impl Iterator<Item = &'static Def> {
    DEFS.iter().chain(more::DEFS)
}

/// The name of the bundled language that `name` is the name or an alias of, ignoring case.
pub(crate) fn find(name: &str) -> Option<&'static str> {
    all()
        .find(|def| {
            def.name.eq_ignore_ascii_case(name)
                || def
                    .aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(name))
        })
        .map(|def| def.name)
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
fn scss() -> tree_sitter::Language {
    tree_sitter_scss::LANGUAGE.into()
}
fn less() -> tree_sitter::Language {
    tree_sitter_less::LANGUAGE.into()
}
fn sass() -> tree_sitter::Language {
    tree_sitter_sass::LANGUAGE.into()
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

/// How the stylesheet languages are typed: names hold hyphens, a quote is `"` or `'`, and a
/// line that ends with `:` is not the start of a block.
fn style_typing(word_chars: &[char]) -> Typing {
    Typing {
        quotes: vec!['"', '\''],
        indent_after: Vec::new(),
        word_chars: word_chars.to_vec(),
        ..Typing::default()
    }
}
fn css_typing() -> Typing {
    style_typing(&['-'])
}
fn scss_typing() -> Typing {
    style_typing(&['-', '$'])
}
fn less_typing() -> Typing {
    style_typing(&['-', '@'])
}
fn sass_typing() -> Typing {
    style_typing(&['-', '$', '%'])
}
fn html_typing() -> Typing {
    Typing {
        indent_after: Vec::new(),
        word_chars: vec!['-'],
        ..Typing::default()
    }
}

const SLASH_LINE: Option<&str> = Some("// ");
const HASH_LINE: Option<&str> = Some("# ");
const C_BLOCK: Option<(&str, &str)> = Some(("/*", "*/"));

/// Every bundled language. Order is the order of [`crate::LanguageRegistry::names`].
static DEFS: &[Def] = &[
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/rust.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/toml.scm")),
            ..NONE
        },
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
        extras: NONE,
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
            include_str!("../queries/javascript.scm"),
        ],
        injections: None,
        hidden: false,
        extras: Extras {
            outline: Some(include_str!("../queries/outline/javascript.scm")),
            ..NONE
        },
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
            include_str!("../queries/javascript.scm"),
        ],
        injections: None,
        hidden: false,
        extras: Extras {
            outline: Some(include_str!("../queries/outline/typescript.scm")),
            ..NONE
        },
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
            include_str!("../queries/javascript.scm"),
        ],
        injections: None,
        hidden: false,
        extras: Extras {
            outline: Some(include_str!("../queries/outline/typescript.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/python.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/go.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/java.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/kotlin.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/c.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/cpp.scm")),
            ..NONE
        },
    },
    Def {
        name: "HTML",
        aliases: &["htm"],
        extensions: &["html", "htm"],
        file_names: &[],
        interpreters: &[],
        line_comment: None,
        block_comment: Some(("<!-- ", " -->")),
        grammar: html,
        highlights: &[
            tree_sitter_html::HIGHLIGHTS_QUERY,
            include_str!("../queries/html.scm"),
        ],
        injections: Some(tree_sitter_html::INJECTIONS_QUERY),
        hidden: false,
        extras: Extras {
            folds: Some(include_str!("../queries/html_folds.scm")),
            indents: Some(include_str!("../queries/html_indents.scm")),
            outline: Some(include_str!("../queries/html_outline.scm")),
            typing: Some(html_typing),
        },
    },
    Def {
        name: "CSS",
        aliases: &[],
        extensions: &["css"],
        file_names: &[],
        interpreters: &[],
        line_comment: None,
        block_comment: C_BLOCK,
        grammar: css,
        highlights: &[
            include_str!("../queries/style.scm"),
            include_str!("../queries/css.scm"),
        ],
        injections: None,
        hidden: false,
        extras: Extras {
            outline: Some(include_str!("../queries/css_outline.scm")),
            typing: Some(css_typing),
            ..NONE
        },
    },
    Def {
        name: "SCSS",
        aliases: &[],
        extensions: &["scss"],
        file_names: &[],
        interpreters: &[],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: scss,
        highlights: &[
            include_str!("../queries/style.scm"),
            include_str!("../queries/scss.scm"),
        ],
        injections: None,
        hidden: false,
        extras: Extras {
            outline: Some(include_str!("../queries/scss_outline.scm")),
            typing: Some(scss_typing),
            ..NONE
        },
    },
    Def {
        name: "Sass",
        aliases: &[],
        extensions: &["sass"],
        file_names: &[],
        interpreters: &[],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: sass,
        highlights: &[include_str!("../queries/sass.scm")],
        injections: None,
        hidden: false,
        extras: Extras {
            indents: Some(include_str!("../queries/sass_indents.scm")),
            outline: Some(include_str!("../queries/sass_outline.scm")),
            typing: Some(sass_typing),
            ..NONE
        },
    },
    Def {
        name: "Less",
        aliases: &[],
        extensions: &["less"],
        file_names: &[],
        interpreters: &[],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: less,
        highlights: &[
            include_str!("../queries/style.scm"),
            include_str!("../queries/less.scm"),
        ],
        injections: None,
        hidden: false,
        extras: Extras {
            outline: Some(include_str!("../queries/less_outline.scm")),
            typing: Some(less_typing),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/bash.scm")),
            ..NONE
        },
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
        extras: NONE,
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
        highlights: &[
            tree_sitter_md::HIGHLIGHT_QUERY_BLOCK,
            include_str!("../queries/markdown.scm"),
        ],
        injections: Some(tree_sitter_md::INJECTION_QUERY_BLOCK),
        hidden: false,
        extras: Extras {
            outline: Some(include_str!("../queries/outline/markdown.scm")),
            ..NONE
        },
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
        extras: NONE,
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/lua.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/lua.scm")),
            ..NONE
        },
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
        extras: NONE,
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
        extras: NONE,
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
        extras: NONE,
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/ini.scm")),
            ..NONE
        },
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
        extras: NONE,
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
        extras: NONE,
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
        extras: NONE,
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
        extras: NONE,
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/make.scm")),
            ..NONE
        },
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
        extras: NONE,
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
        extras: NONE,
    },
];
