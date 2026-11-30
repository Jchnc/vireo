//! What an extension contributes as a language: the rules that pick it for a
//! file, how it is edited, and its grammar and queries.

use std::borrow::Cow;
use std::path::{Component, Path};

use regex::Regex;
use schemars::JsonSchema;
use serde::Deserialize;
use vireo_editor_core::Typing;
use vireo_language::{Grammar, LanguageSpec, Queries, QueryKind, Source};

use crate::manifest::{ServerContribution, has_extension};

/// A language: a new one, or more for one Vireo or another extension already has.
///
/// With the name of an existing language (or one of its aliases) the contribution
/// extends it: its extensions, file names and queries are added, and its comment
/// markers and typing rules replace the ones the language has. Any other name is a
/// language of its own. A language without a `grammar` is only named: files get the
/// language, with comments and a language server, but no colors.
///
/// ```toml
/// [[languages]]
/// name = "KDL"
/// extensions = ["kdl"]
/// line_comment = "// "
/// block_comment = ["/*", "*/"]
/// brackets = [["{", "}"], ["(", ")"]]
///
/// [languages.grammar]
/// wasm = "grammar/kdl.wasm"
///
/// [languages.queries]
/// highlights = "queries/highlights.scm"
/// folds = "queries/folds.scm"
/// outline = "queries/outline.scm"
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LanguageContribution {
    /// Language name as Vireo shows it, and as code fences, injections and `onLanguage:`
    /// events name it, ignoring case.
    pub name: String,
    /// Other names the language answers to, such as the word after a Markdown code fence.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// File extensions without the leading dot, such as `kdl`. Compared ignoring case.
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Exact file names, such as `Justfile`. One `*` stands for any run of characters:
    /// `Dockerfile.*`. Compared ignoring case, and tried before the extensions.
    #[serde(default)]
    pub file_names: Vec<String>,
    /// Programs a `#!` line names for files of this language, without directory or version:
    /// `node` for `#!/usr/bin/env node`.
    #[serde(default)]
    pub interpreters: Vec<String>,
    /// A regular expression the first line of a file matches when it is of this language,
    /// for files that neither their name nor a `#!` line gives away: `^//\s*kdl-version`.
    #[serde(default)]
    pub first_line: Option<String>,
    /// Prefix that comments out a line, with the space that follows it: `"// "`.
    #[serde(default)]
    pub line_comment: Option<String>,
    /// Opening and closing delimiters of a block comment: `["/*", "*/"]`.
    #[serde(default)]
    pub block_comment: Option<[String; 2]>,
    /// Pairs of brackets as `[opening, closing]`, one ASCII character each. Typing the opening
    /// one writes both, the bracket next to the cursor is shown with its partner, and a new
    /// line after the opening one is indented. When unset, `()`, `[]` and `{}`.
    #[serde(default)]
    pub brackets: Option<Vec<[String; 2]>>,
    /// Characters that close themselves when typed, such as `"`. When unset, `"`, `'` and `` ` ``.
    #[serde(default)]
    pub quotes: Option<Vec<String>>,
    /// Characters other than the opening brackets after which a new line is indented, such as
    /// the `:` of Python. When unset, `:`.
    #[serde(default)]
    pub indent_after: Option<Vec<String>>,
    /// Characters that are part of a word besides letters, digits and `_`, one character each:
    /// with `["-"]`, moving by words, deleting a word and double-clicking take
    /// `requests-per-minute` whole. When unset, none.
    #[serde(default)]
    pub word_chars: Option<Vec<String>>,
    /// The parser of the language.
    #[serde(default)]
    pub grammar: Option<GrammarContribution>,
    /// The queries of the language, written against its grammar.
    #[serde(default)]
    pub queries: Option<QueriesContribution>,
    /// The `name` of the `[[language_servers]]` entry of this extension that serves the language,
    /// whose `language` must be this one: it makes the pair a statement, and a mismatch an error.
    #[serde(default)]
    pub language_server: Option<String>,
}

/// A grammar built to WebAssembly, so nothing is compiled on the machine of whoever uses it.
///
/// Build one with the tree-sitter CLI, in the folder of the grammar:
/// `tree-sitter build --wasm -o kdl.wasm`. It is read and compiled the first time a file of
/// the language is opened, off the thread that draws, and compiled once however many files use it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrammarContribution {
    /// Path of the `.wasm` file, relative to the extension folder.
    pub wasm: String,
    /// The name the grammar was generated under: the part after `tree_sitter_` in the function
    /// the module exports. Read from the module when it holds one grammar, so it is only needed
    /// for a module that holds several.
    #[serde(default)]
    pub symbol: Option<String>,
}

/// The tree-sitter queries of a language: files of patterns, each a path relative to the
/// extension folder. For a language that already exists, they are added after its own, and where
/// two patterns match the same text the later wins.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueriesContribution {
    /// Colors. Captures name what the text is: `@keyword`, `@string`, `@comment`, `@function`,
    /// `@type`, `@constant`, `@number`, `@variable`, `@property`, `@operator`, `@punctuation`,
    /// `@attribute` and `@tag`, or a more specific name such as `@string.escape`, which the
    /// themes color like the class before the dot. `vireo ext check` lists the names no
    /// class takes.
    #[serde(default)]
    pub highlights: Option<String>,
    /// Regions written in another language: `@injection.content` marks the text and
    /// `@injection.language` the node that names its language, or `(#set! injection.language
    /// "name")` fixes it.
    #[serde(default)]
    pub injections: Option<String>,
    /// What folds: `@fold` marks a node that spans lines, `@fold.comment`, `@fold.imports` and
    /// `@fold.region` say what the folded lines are, and one-line captures of comments or imports
    /// on consecutive lines fold together. Without this, nodes that span lines fold.
    #[serde(default)]
    pub folds: Option<String>,
    /// How lines are indented: the lines inside a node captured as `@indent` are one level
    /// deeper than the line it starts on, and a node captured as `@outdent`, such as a closing
    /// brace, takes its line back to that level. Used for new lines.
    #[serde(default)]
    pub indents: Option<String>,
    /// The items breadcrumbs and the symbol picker list for a file a language server does not
    /// serve: `@item` marks a whole item (`@item.function`, `@item.class` and the other symbol
    /// kinds give it an icon) and `@name` its name. Several `@name` captures are joined with
    /// spaces, and when the pattern also captures `@body` the name is the text from `@name` up
    /// to `@body`, so a signature or a header names the item. Items nest by where they are in
    /// the file.
    #[serde(default)]
    pub outline: Option<String>,
}

impl QueriesContribution {
    /// The path given for a kind of query.
    pub fn path(&self, kind: QueryKind) -> Option<&str> {
        match kind {
            QueryKind::Highlights => self.highlights.as_deref(),
            QueryKind::Injections => self.injections.as_deref(),
            QueryKind::Folds => self.folds.as_deref(),
            QueryKind::Indents => self.indents.as_deref(),
            QueryKind::Outline => self.outline.as_deref(),
        }
    }
}

impl LanguageContribution {
    /// Whether the contribution says anything besides its name.
    fn declares_something(&self) -> bool {
        !(self.aliases.is_empty()
            && self.extensions.is_empty()
            && self.file_names.is_empty()
            && self.interpreters.is_empty()
            && self.first_line.is_none()
            && self.line_comment.is_none()
            && self.block_comment.is_none()
            && self.brackets.is_none()
            && self.quotes.is_none()
            && self.indent_after.is_none()
            && self.word_chars.is_none()
            && self.grammar.is_none()
            && self.queries.is_none()
            && self.language_server.is_none())
    }

    /// The error in the contribution, in a sentence, if there is one. Checks what can be told
    /// without reading a file; the files are checked by `vireo ext check`.
    pub(crate) fn validate(&self, servers: &[ServerContribution]) -> Result<(), String> {
        let name = &self.name;
        if name.trim().is_empty() {
            return Err("language `name` must not be empty".into());
        }
        if !self.declares_something() {
            return Err(format!(
                "language `{name}` declares nothing but its name: add `extensions`, \
                 `file_names`, a `grammar`, `queries` or another key"
            ));
        }
        self.validate_rules()?;
        self.validate_typing()?;
        if let Some(grammar) = &self.grammar {
            check_path(&grammar.wasm, "wasm", "wasm", name)?;
            if let Some(symbol) = &grammar.symbol
                && (symbol.is_empty()
                    || !symbol
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_'))
            {
                return Err(format!(
                    "grammar `symbol` `{symbol}` of language `{name}` must be letters, digits and `_`"
                ));
            }
        }
        if let Some(queries) = &self.queries {
            for kind in QueryKind::ALL {
                if let Some(path) = queries.path(kind) {
                    check_path(path, kind.name(), "scm", name)?;
                }
            }
        }
        if let Some(server) = &self.language_server {
            let Some(declared) = servers.iter().find(|declared| &declared.name == server) else {
                return Err(format!(
                    "`language_server` of language `{name}` names `{server}`, which is not a \
                     declared `[[language_servers]]` entry"
                ));
            };
            if !declared.language.eq_ignore_ascii_case(name) {
                return Err(format!(
                    "`language_server` of language `{name}` names `{server}`, which is a server \
                     for `{}`; its `language` must be `{name}`",
                    declared.language
                ));
            }
        }
        Ok(())
    }

    /// Names, file rules and comment markers.
    fn validate_rules(&self) -> Result<(), String> {
        let name = &self.name;
        for alias in &self.aliases {
            if alias.trim().is_empty() {
                return Err(format!("an alias of language `{name}` must not be empty"));
            }
        }
        for extension in &self.extensions {
            if extension.is_empty() || extension.starts_with('.') || extension.contains(['/', '\\'])
            {
                return Err(format!(
                    "extension `{extension}` of language `{name}` must be non-empty, without a leading dot"
                ));
            }
        }
        for file_name in &self.file_names {
            if file_name.is_empty()
                || file_name.contains(['/', '\\'])
                || file_name.matches('*').count() > 1
            {
                return Err(format!(
                    "file name `{file_name}` of language `{name}` must be a plain, non-empty name \
                     with at most one `*`"
                ));
            }
        }
        for interpreter in &self.interpreters {
            if interpreter.is_empty() || interpreter.contains(['/', '\\', ' ']) {
                return Err(format!(
                    "interpreter `{interpreter}` of language `{name}` must be a program name \
                     without directory or arguments"
                ));
            }
        }
        if let Some(pattern) = &self.first_line {
            Regex::new(pattern).map_err(|error| {
                format!(
                    "`first_line` of language `{name}` is not a regular expression: {}",
                    error.to_string().lines().last().unwrap_or_default().trim()
                )
            })?;
        }
        if self.line_comment.as_deref().is_some_and(str::is_empty) {
            return Err(format!(
                "`line_comment` of language `{name}` must not be empty"
            ));
        }
        if let Some([open, close]) = &self.block_comment
            && (open.is_empty() || close.is_empty())
        {
            return Err(format!(
                "`block_comment` of language `{name}` needs an opening and a closing delimiter"
            ));
        }
        Ok(())
    }

    /// Brackets, quotes and the characters that indent.
    fn validate_typing(&self) -> Result<(), String> {
        let name = &self.name;
        for pair in self.brackets.iter().flatten() {
            let [open, close] = pair.each_ref().map(|c| one_char(c));
            let (Some(open), Some(close)) = (open, close) else {
                return Err(format!(
                    "a bracket pair of language `{name}` is `[opening, closing]`, one character each"
                ));
            };
            if !open.is_ascii() || !close.is_ascii() || open == close {
                return Err(format!(
                    "the brackets `{open}` and `{close}` of language `{name}` must be two \
                     different ASCII characters; a character that closes itself is a quote"
                ));
            }
        }
        for (key, list) in [
            ("quotes", &self.quotes),
            ("indent_after", &self.indent_after),
            ("word_chars", &self.word_chars),
        ] {
            for item in list.iter().flatten() {
                if one_char(item).is_none() {
                    return Err(format!(
                        "`{key}` of language `{name}` lists single characters, not `{item}`"
                    ));
                }
            }
        }
        Ok(())
    }

    /// The description the language registry takes, with the paths resolved against `dir`,
    /// the folder of the extension.
    pub fn spec(&self, dir: &Path) -> LanguageSpec {
        let owned = |items: &[String]| items.iter().cloned().map(Cow::Owned).collect();
        let typing = (self.brackets.is_some()
            || self.quotes.is_some()
            || self.indent_after.is_some()
            || self.word_chars.is_some())
        .then(|| {
            let defaults = Typing::default();
            let chars = |items: &Option<Vec<String>>, fallback: Vec<char>| {
                items.as_ref().map_or(fallback, |items| {
                    items.iter().filter_map(|item| one_char(item)).collect()
                })
            };
            Typing {
                brackets: self.brackets.as_ref().map_or(defaults.brackets, |pairs| {
                    pairs
                        .iter()
                        .filter_map(|[open, close]| Some((one_char(open)?, one_char(close)?)))
                        .collect()
                }),
                quotes: chars(&self.quotes, defaults.quotes),
                indent_after: chars(&self.indent_after, defaults.indent_after),
                word_chars: chars(&self.word_chars, defaults.word_chars),
            }
        });
        let mut queries = Queries::default();
        if let Some(files) = &self.queries {
            for kind in QueryKind::ALL {
                if let Some(path) = files.path(kind) {
                    queries.of_mut(kind).push(Source::File(dir.join(path)));
                }
            }
        }
        LanguageSpec {
            name: Cow::Owned(self.name.clone()),
            aliases: owned(&self.aliases),
            extensions: owned(&self.extensions),
            file_names: owned(&self.file_names),
            interpreters: owned(&self.interpreters),
            first_line: self.first_line.clone().map(Cow::Owned),
            line_comment: self.line_comment.clone().map(Cow::Owned),
            block_comment: self
                .block_comment
                .clone()
                .map(|[open, close]| (Cow::Owned(open), Cow::Owned(close))),
            grammar: self.grammar.as_ref().map(|grammar| Grammar::Wasm {
                path: dir.join(&grammar.wasm),
                symbol: grammar.symbol.clone(),
            }),
            queries,
            typing,
            hidden: false,
        }
    }
}

/// The only character of `text`, if it has exactly one.
fn one_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

/// A relative path with `/` separators that stays inside the folder and has the extension
/// `extension`.
fn check_path(path: &str, what: &str, extension: &str, language: &str) -> Result<(), String> {
    let escapes = path.is_empty()
        || path.starts_with('/')
        || path.contains(['\\', ':'])
        || Path::new(path)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)));
    if escapes {
        return Err(format!(
            "`{what}` of language `{language}` is `{path}`, which must be a relative path with \
             `/` separators that stays inside the extension folder"
        ));
    }
    if !has_extension(path, extension) {
        return Err(format!(
            "`{what}` of language `{language}` is `{path}`, which must be a `.{extension}` file"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a manifest holds of languages.
    #[derive(Deserialize)]
    struct Wrapper {
        languages: Vec<LanguageContribution>,
    }

    fn parse(toml: &str) -> LanguageContribution {
        toml::from_str::<Wrapper>(toml)
            .expect("parses")
            .languages
            .remove(0)
    }

    fn error_of(toml: &str) -> String {
        parse(toml).validate(&[]).expect_err("is rejected")
    }

    const FULL: &str = r#"
        [[languages]]
        name = "KDL"
        aliases = ["kdl2"]
        extensions = ["kdl"]
        file_names = ["niri.cfg"]
        interpreters = ["kdl"]
        first_line = '^//\s*kdl'
        line_comment = "// "
        block_comment = ["/*", "*/"]
        brackets = [["{", "}"], ["(", ")"]]
        quotes = ["\""]
        indent_after = [":"]
        word_chars = ["-"]

        [languages.grammar]
        wasm = "grammar/kdl.wasm"
        symbol = "kdl"

        [languages.queries]
        highlights = "queries/highlights.scm"
        folds = "queries/folds.scm"
        outline = "queries/outline.scm"
    "#;

    #[test]
    fn a_full_contribution_validates_and_becomes_a_spec() {
        let language = parse(FULL);
        language.validate(&[]).expect("valid");
        let spec = language.spec(Path::new("ext"));
        assert_eq!(spec.name, "KDL");
        assert_eq!(spec.extensions, ["kdl"]);
        assert_eq!(spec.first_line.as_deref(), Some(r"^//\s*kdl"));
        assert_eq!(
            spec.block_comment,
            Some((Cow::Borrowed("/*"), Cow::Borrowed("*/")))
        );
        assert_eq!(
            spec.grammar,
            Some(Grammar::Wasm {
                path: Path::new("ext").join("grammar/kdl.wasm"),
                symbol: Some("kdl".to_owned()),
            })
        );
        assert_eq!(
            spec.queries.of(QueryKind::Folds),
            [Source::File(Path::new("ext").join("queries/folds.scm"))]
        );
        assert_eq!(spec.queries.of(QueryKind::Indents), []);
        let typing = spec.typing.expect("typing set");
        assert_eq!(typing.brackets, [('{', '}'), ('(', ')')]);
        assert_eq!(typing.quotes, ['"']);
        assert_eq!(typing.indent_after, [':']);
        assert_eq!(typing.word_chars, ['-']);
    }

    #[test]
    fn typing_keys_left_out_keep_the_defaults() {
        let language = parse(
            r#"
            [[languages]]
            name = "X"
            indent_after = ["="]
            "#,
        );
        let typing = language.spec(Path::new(".")).typing.expect("set");
        assert_eq!(typing.brackets, Typing::default().brackets);
        assert_eq!(typing.indent_after, ['=']);
        let plain = parse("[[languages]]\nname = \"X\"\nextensions = [\"x\"]");
        assert!(plain.spec(Path::new(".")).typing.is_none());
    }

    #[test]
    fn a_name_alone_declares_nothing() {
        assert!(error_of("[[languages]]\nname = \"X\"").contains("declares nothing"));
    }

    #[test]
    fn rules_are_checked() {
        let cases = [
            ("name = \" \"\nextensions=[\"x\"]", "must not be empty"),
            ("name = \"X\"\nextensions = [\".x\"]", "leading dot"),
            ("name = \"X\"\nfile_names = [\"a/b\"]", "plain, non-empty"),
            ("name = \"X\"\nfile_names = [\"a*b*\"]", "at most one"),
            ("name = \"X\"\ninterpreters = [\"/bin/sh\"]", "program name"),
            ("name = \"X\"\nfirst_line = \"(\"", "regular expression"),
            ("name = \"X\"\nline_comment = \"\"", "line_comment"),
            (
                "name = \"X\"\nblock_comment = [\"/*\", \"\"]",
                "closing delimiter",
            ),
            (
                "name = \"X\"\nbrackets = [[\"<<\", \">\"]]",
                "one character each",
            ),
            (
                "name = \"X\"\nbrackets = [[\"\\\"\", \"\\\"\"]]",
                "two different",
            ),
            ("name = \"X\"\nbrackets = [[\"é\", \"è\"]]", "ASCII"),
            ("name = \"X\"\nquotes = [\"ab\"]", "single characters"),
            (
                "name = \"X\"\n[languages.grammar]\nwasm = \"../k.wasm\"",
                "inside the extension folder",
            ),
            (
                "name = \"X\"\n[languages.grammar]\nwasm = \"k.so\"",
                "`.wasm` file",
            ),
            (
                "name = \"X\"\n[languages.grammar]\nwasm = \"k.wasm\"\nsymbol = \"a-b\"",
                "symbol",
            ),
            (
                "name = \"X\"\n[languages.queries]\nfolds = \"q.txt\"",
                "`.scm` file",
            ),
            ("name = \"X\"\nlanguage_server = \"ls\"", "not a declared"),
        ];
        for (body, expected) in cases {
            let message = error_of(&format!("[[languages]]\n{body}"));
            assert!(message.contains(expected), "{body}: {message}");
        }
    }

    #[test]
    fn a_language_server_must_be_declared() {
        let language = parse("[[languages]]\nname = \"X\"\nlanguage_server = \"ls\"");
        let servers = [ServerContribution {
            language: "X".into(),
            name: "ls".into(),
            command: "x-ls".into(),
            args: Vec::new(),
        }];
        assert!(language.validate(&servers).is_ok());
        // A server of another language is not this language's.
        let other = [ServerContribution {
            language: "Y".into(),
            ..servers[0].clone()
        }];
        let message = language.validate(&other).expect_err("wrong language");
        assert!(message.contains("a server for `Y`"), "{message}");
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let wrapped =
            |keys: &str| toml::from_str::<Wrapper>(&format!("[[languages]]\nname = \"X\"\n{keys}"));
        assert!(wrapped("").is_ok());
        assert!(wrapped("syntax = \"y\"").is_err());
        assert!(wrapped("[languages.grammar]\nwasm = \"a.wasm\"\nkind = \"y\"").is_err());
    }
}
