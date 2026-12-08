//! More bundled languages: the ones of application, scripting and data work that have a
//! grammar of their own, kept apart from the first table so that each addition is one
//! definition and the queries it needs.

use crate::{
    bundled::Def,
    spec::{Queries, Source},
};

fn php() -> tree_sitter::Language {
    tree_sitter_php::LANGUAGE_PHP.into()
}
fn csharp() -> tree_sitter::Language {
    tree_sitter_c_sharp::LANGUAGE.into()
}
fn ruby() -> tree_sitter::Language {
    tree_sitter_ruby::LANGUAGE.into()
}
fn sql() -> tree_sitter::Language {
    tree_sitter_sequel::LANGUAGE.into()
}
fn powershell() -> tree_sitter::Language {
    tree_sitter_powershell::LANGUAGE.into()
}
fn dart() -> tree_sitter::Language {
    tree_sitter_dart::LANGUAGE.into()
}
fn swift() -> tree_sitter::Language {
    tree_sitter_swift::LANGUAGE.into()
}
fn vue() -> tree_sitter::Language {
    tree_sitter_vue_next::LANGUAGE.into()
}
fn svelte() -> tree_sitter::Language {
    tree_sitter_svelte_next::LANGUAGE.into()
}

const SLASH_LINE: Option<&str> = Some("// ");
const HASH_LINE: Option<&str> = Some("# ");
const C_BLOCK: Option<(&str, &str)> = Some(("/*", "*/"));
const HTML_BLOCK: Option<(&str, &str)> = Some(("<!-- ", " -->"));

/// The languages of this table, in the order of [`crate::LanguageRegistry::names`], after the
/// first table's.
pub(crate) static DEFS: &[Def] = &[
    Def {
        name: "PHP",
        aliases: &[],
        extensions: &[
            "php", "phtml", "php3", "php4", "php5", "php7", "php8", "phps",
        ],
        file_names: &[],
        interpreters: &["php"],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: php,
        highlights: &[
            tree_sitter_php::HIGHLIGHTS_QUERY,
            include_str!("../queries/php.scm"),
        ],
        injections: Some(include_str!("../queries/php_injections.scm")),
        hidden: false,
    },
    Def {
        name: "C#",
        aliases: &["csharp", "cs"],
        extensions: &["cs", "csx"],
        file_names: &[],
        interpreters: &["dotnet-script", "csi"],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: csharp,
        highlights: &[
            tree_sitter_c_sharp::HIGHLIGHTS_QUERY,
            include_str!("../queries/csharp.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Ruby",
        aliases: &["rb"],
        extensions: &[
            "rb", "rbw", "rake", "gemspec", "ru", "thor", "jbuilder", "podspec", "rbi",
        ],
        file_names: &[
            "Rakefile",
            "Gemfile",
            "Guardfile",
            "Capfile",
            "Vagrantfile",
            "Brewfile",
            "Podfile",
            "Fastfile",
            "Appfile",
            "Berksfile",
            "Thorfile",
            "Dangerfile",
            "Puppetfile",
            "Appraisals",
            "Steepfile",
            ".irbrc",
            ".pryrc",
        ],
        interpreters: &["ruby", "jruby", "rake"],
        line_comment: HASH_LINE,
        // `=begin` and `=end` have to stand at the start of their own lines, which wrapping
        // a selection cannot promise.
        block_comment: None,
        grammar: ruby,
        highlights: &[include_str!("../queries/ruby.scm")],
        injections: None,
        hidden: false,
    },
    Def {
        name: "SQL",
        aliases: &["mysql", "postgres", "postgresql", "pgsql", "sqlite", "tsql"],
        extensions: &["sql", "ddl", "dml", "pgsql", "psql", "mysql", "tsql"],
        file_names: &[],
        interpreters: &[],
        line_comment: Some("-- "),
        block_comment: C_BLOCK,
        grammar: sql,
        highlights: &[
            tree_sitter_sequel::HIGHLIGHTS_QUERY,
            include_str!("../queries/sql.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "PowerShell",
        aliases: &["ps1", "pwsh", "posh"],
        extensions: &["ps1", "psm1", "psd1", "pssc"],
        file_names: &[],
        interpreters: &["pwsh", "powershell"],
        line_comment: HASH_LINE,
        block_comment: Some(("<#", "#>")),
        grammar: powershell,
        highlights: &[
            tree_sitter_powershell::HIGHLIGHTS_QUERY,
            include_str!("../queries/powershell.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Dart",
        aliases: &[],
        extensions: &["dart"],
        file_names: &[],
        interpreters: &["dart"],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: dart,
        highlights: &[
            include_str!("../queries/dart_base.scm"),
            tree_sitter_dart::HIGHLIGHTS_QUERY,
            include_str!("../queries/dart.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Swift",
        aliases: &[],
        extensions: &["swift"],
        file_names: &[],
        interpreters: &["swift"],
        line_comment: SLASH_LINE,
        block_comment: C_BLOCK,
        grammar: swift,
        highlights: &[
            tree_sitter_swift::HIGHLIGHTS_QUERY,
            include_str!("../queries/swift.scm"),
        ],
        injections: None,
        hidden: false,
    },
    Def {
        name: "Vue",
        aliases: &[],
        extensions: &["vue"],
        file_names: &[],
        interpreters: &[],
        line_comment: None,
        block_comment: HTML_BLOCK,
        grammar: vue,
        highlights: &[include_str!("../queries/vue.scm")],
        injections: Some(include_str!("../queries/vue_injections.scm")),
        hidden: false,
    },
    Def {
        name: "Svelte",
        aliases: &[],
        extensions: &["svelte"],
        file_names: &[],
        interpreters: &[],
        line_comment: None,
        block_comment: HTML_BLOCK,
        grammar: svelte,
        highlights: &[tree_sitter_svelte_next::HIGHLIGHTS_QUERY],
        injections: Some(tree_sitter_svelte_next::INJECTIONS_QUERY),
        hidden: false,
    },
];

/// The queries other than highlights and injections that the language called `name` has: what
/// its outline lists and how deep its lines are indented. They are kept apart from the
/// definitions so that a language of either table can have them.
pub(crate) fn extra(name: &str) -> Queries {
    let one = |text: &'static str| vec![Source::Static(text)];
    let outline = |text: &'static str| Queries {
        outline: one(text),
        ..Queries::default()
    };
    match name {
        "PHP" => outline(include_str!("../queries/outline/php.scm")),
        "C#" => outline(include_str!("../queries/outline/csharp.scm")),
        "Ruby" => Queries {
            outline: one(include_str!("../queries/outline/ruby.scm")),
            indents: one(include_str!("../queries/indents/ruby.scm")),
            ..Queries::default()
        },
        "SQL" => outline(include_str!("../queries/outline/sql.scm")),
        "PowerShell" => outline(include_str!("../queries/outline/powershell.scm")),
        "Dart" => outline(include_str!("../queries/outline/dart.scm")),
        "Swift" => outline(include_str!("../queries/outline/swift.scm")),
        "Vue" => outline(include_str!("../queries/outline/vue.scm")),
        "Svelte" => outline(include_str!("../queries/outline/svelte.scm")),
        "Rust" => outline(include_str!("../queries/outline/rust.scm")),
        "Python" => outline(include_str!("../queries/outline/python.scm")),
        "Go" => outline(include_str!("../queries/outline/go.scm")),
        "JavaScript" => outline(include_str!("../queries/outline/javascript.scm")),
        "TypeScript" | "TSX" => outline(include_str!("../queries/outline/typescript.scm")),
        "Java" => outline(include_str!("../queries/outline/java.scm")),
        "Kotlin" => outline(include_str!("../queries/outline/kotlin.scm")),
        "C" => outline(include_str!("../queries/outline/c.scm")),
        "C++" => outline(include_str!("../queries/outline/cpp.scm")),
        "Lua" | "Luau" => outline(include_str!("../queries/outline/lua.scm")),
        "Bash" => outline(include_str!("../queries/outline/bash.scm")),
        "Makefile" => outline(include_str!("../queries/outline/make.scm")),
        "INI" => outline(include_str!("../queries/outline/ini.scm")),
        "TOML" => outline(include_str!("../queries/outline/toml.scm")),
        "Markdown" => outline(include_str!("../queries/outline/markdown.scm")),
        _ => Queries::default(),
    }
}
