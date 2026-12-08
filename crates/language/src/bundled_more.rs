//! More bundled languages: the ones of application, scripting and data work that have a
//! grammar of their own, kept apart from the first table so that each addition is one
//! definition and the queries it needs.

use crate::bundled::{Def, Extras, NONE};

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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/php.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/csharp.scm")),
            ..NONE
        },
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
        extras: Extras {
            indents: Some(include_str!("../queries/indents/ruby.scm")),
            outline: Some(include_str!("../queries/outline/ruby.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/sql.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/powershell.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/dart.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/swift.scm")),
            ..NONE
        },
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
        extras: Extras {
            outline: Some(include_str!("../queries/outline/vue.scm")),
            ..NONE
        },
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
        highlights: &[
            tree_sitter_svelte_next::HIGHLIGHTS_QUERY,
            include_str!("../queries/svelte.scm"),
        ],
        injections: Some(include_str!("../queries/svelte_injections.scm")),
        hidden: false,
        extras: Extras {
            outline: Some(include_str!("../queries/outline/svelte.scm")),
            ..NONE
        },
    },
];
