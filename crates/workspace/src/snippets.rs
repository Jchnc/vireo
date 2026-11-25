//! User snippets: the files of the `snippets` folder of the configuration
//! directory, in the format of Visual Studio Code's snippet files so that
//! snippets can be pasted from there.
//!
//! `<language>.json` holds the snippets of one language, named as the
//! language is, such as `rust.json`, `typescript.json` or `plaintext.json`;
//! `global.json` and any `*.code-snippets` hold snippets that may be for
//! several, or all, languages. A file is JSON that may have comments and
//! trailing commas:
//!
//! ```json
//! {
//!   "Print a value": {
//!     "prefix": "log",
//!     "body": ["println!(\"${1:value} = {}\", $1);", "$0"],
//!     "description": "Print a value and its name"
//!   }
//! }
//! ```
//!
//! `prefix` is what is typed to get the snippet (one text or a list; none
//! leaves the snippet to Insert Snippet), `body` the text, as a string or a
//! list of lines, and `description` what it is for. A snippet of a global
//! file may have a `scope`, the languages it is for as a list separated by
//! commas. The body is written as snippets are everywhere: `$1`,
//! `${1:text}`, `${1|a,b|}`, `$0`, and variables such as `$TM_FILENAME`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

use crate::config_problems::{Located, Problem, Severity, syntax_error};
use crate::json_tree::{self, Field};
use crate::jsonc::lenient_json;

/// The folder of the snippet files, in the configuration directory.
const FOLDER: &str = "snippets";

/// The folder the snippet files are in, when there is a configuration
/// directory.
pub(crate) fn snippets_dir() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join(FOLDER))
}

/// A snippet a user wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UserSnippet {
    /// The name the file gives it.
    pub name: String,
    /// What is typed to get it; empty when it is only to be inserted by name.
    pub prefixes: Vec<String>,
    /// The snippet itself, lines joined with line breaks.
    pub body: String,
    /// What it is for.
    pub description: String,
    /// The languages a snippet of a global file is for; empty is all of them.
    pub scope: Vec<String>,
}

impl UserSnippet {
    /// Whether the body writes what is on the clipboard.
    pub fn uses_clipboard(&self) -> bool {
        self.body.contains("CLIPBOARD")
    }
}

/// Which languages a file is for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Scope {
    /// One language, by its lowercase name.
    Language(String),
    /// Any, as far as each snippet's `scope` says.
    Global,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct File {
    scope: Scope,
    snippets: Vec<UserSnippet>,
}

/// The snippets of all the files, and what was wrong in them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Library {
    files: Vec<File>,
    /// Mistakes in the files, each saying which file and where.
    pub problems: Vec<String>,
}

/// Other names snippet files know a language by, as Visual Studio Code
/// calls them, for the names of the bundled languages in lowercase.
const KNOWN_AS: &[(&str, &[&str])] = &[
    ("c++", &["cpp"]),
    ("tsx", &["typescriptreact"]),
    ("javascript", &["javascriptreact"]),
    ("bash", &["shellscript", "shell", "sh"]),
    ("json", &["jsonc"]),
    ("markdown inline", &["markdown"]),
];

/// The names under which a language is known to snippet files: its own,
/// lowercase, and the identifiers Visual Studio Code uses for it. Text with
/// no language is `plaintext`.
pub(crate) fn language_ids(language: Option<&str>) -> Vec<String> {
    let Some(name) = language else {
        return vec!["plaintext".to_owned()];
    };
    let name = name.to_lowercase();
    let also = KNOWN_AS
        .iter()
        .filter(|(known, _)| *known == name)
        .flat_map(|(_, ids)| ids.iter().map(|id| (*id).to_owned()))
        .collect::<Vec<_>>();
    std::iter::once(name).chain(also).collect()
}

/// The name of the file of `language` in the snippets folder, without its
/// extension, as Visual Studio Code names it: `cpp` for C++.
pub(crate) fn file_stem(language: Option<&str>) -> String {
    let name = language.map_or_else(|| "plaintext".to_owned(), str::to_lowercase);
    match name.as_str() {
        "c++" => "cpp",
        "tsx" => "typescriptreact",
        "bash" => "shellscript",
        "markdown inline" => "markdown",
        other => other,
    }
    .to_owned()
}

impl Library {
    /// Reads the snippet files of `dir`; a folder that is not there has none.
    pub fn load(dir: &Path) -> Self {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Self::default();
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| scope_of(name).is_some())
            .collect();
        names.sort();
        let texts = names.into_iter().filter_map(|name| {
            let text = std::fs::read_to_string(dir.join(&name)).ok()?;
            Some((name, text))
        });
        Self::from_files(texts)
    }

    /// The library of files given by name and text, in the order wanted.
    /// Names that are not snippet files are left out.
    pub fn from_files(files: impl IntoIterator<Item = (String, String)>) -> Self {
        let mut library = Self::default();
        for (name, text) in files {
            let Some(scope) = scope_of(&name) else {
                continue;
            };
            let read = read_file(&text);
            library.problems.extend(
                read.problems
                    .iter()
                    .map(|problem| format!("{name}: {}", problem.located())),
            );
            if !read.unreadable() {
                library.files.push(File {
                    scope,
                    snippets: read.snippets,
                });
            }
        }
        library
    }

    /// The snippets for a language known by `ids`: those of its own file
    /// first, then those of the global files that are for it, except one a
    /// file of the language replaces by giving another snippet its name.
    pub fn for_language(&self, ids: &[String]) -> Vec<&UserSnippet> {
        let mut own: Vec<&UserSnippet> = Vec::new();
        for file in &self.files {
            if matches!(&file.scope, Scope::Language(id) if ids.contains(id)) {
                own.extend(&file.snippets);
            }
        }
        let replaced: HashSet<&str> = own.iter().map(|snippet| snippet.name.as_str()).collect();
        let global = self
            .files
            .iter()
            .filter(|file| file.scope == Scope::Global)
            .flat_map(|file| &file.snippets)
            .filter(|snippet| {
                !replaced.contains(snippet.name.as_str())
                    && (snippet.scope.is_empty() || snippet.scope.iter().any(|id| ids.contains(id)))
            });
        own.into_iter().chain(global).collect()
    }
}

/// Which languages the file `name` is for, when it is a snippet file.
fn scope_of(name: &str) -> Option<Scope> {
    let lower = name.to_lowercase();
    if lower.ends_with(".code-snippets") || lower == "global.json" {
        return Some(Scope::Global);
    }
    let stem = lower.strip_suffix(".json")?;
    (!stem.is_empty()).then(|| Scope::Language(stem.to_owned()))
}

/// What a snippet file's text holds: its snippets, and what is wrong with it.
#[derive(Debug, Default)]
struct Read {
    snippets: Vec<UserSnippet>,
    /// A [`Severity::Warning`] for each snippet left out, or one
    /// [`Severity::Error`] when the file as a whole cannot be read.
    problems: Vec<Problem>,
}

impl Read {
    /// Whether the file as a whole cannot be read.
    fn unreadable(&self) -> bool {
        self.problems
            .iter()
            .any(|problem| problem.severity == Severity::Error)
    }
}

/// The snippets of a file's text, and the mistakes in single snippets, which
/// are left out. Each mistake says where it is in `text`.
fn read_file(text: &str) -> Read {
    let clean = lenient_json(text);
    let mut read = Read::default();
    if clean.trim().is_empty() {
        return read;
    }
    match serde_json::from_str::<Value>(&clean) {
        Ok(Value::Object(_)) => {}
        Ok(_) => {
            let start = clean.len() - clean.trim_start().len();
            let message = "the file must hold an object of snippets".to_owned();
            let range = start..start + 1;
            read.problems
                .push(Problem::new(text, range, Severity::Error, message));
            return read;
        }
        Err(err) => {
            read.problems.push(syntax_error(text, &clean, &err));
            return read;
        }
    }
    let file = json_tree::parse(&clean);
    for (index, field) in file.fields().iter().enumerate() {
        // A name written twice is the later snippet.
        if file.fields()[index + 1..]
            .iter()
            .any(|later| later.name == field.name)
        {
            continue;
        }
        let value = serde_json::from_str(&clean[field.value.span.clone()]).unwrap_or_default();
        match snippet(field, &value) {
            Ok(snippet) => read.snippets.push(snippet),
            Err(mistake) => read.problems.push(mistake.warning(text)),
        }
    }
    read
}

/// What is wrong with the snippet file `text`, for marking it where it is
/// written.
pub(crate) fn problems_in(text: &str) -> Vec<Problem> {
    read_file(text).problems
}

/// A string, or a list of them, as a list of strings.
fn strings(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::String(text) => Some(vec![text.clone()]),
        Value::Array(items) => items
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect(),
        _ => None,
    }
}

/// The snippet that the member `field` of a file writes, with `value` as its
/// JSON. A mistake about the snippet is pointed at its name, one about a part
/// of it at that part.
fn snippet(field: &Field, value: &Value) -> Result<UserSnippet, Located> {
    let Value::Object(fields) = value else {
        return Err(Located::new(field.key.clone(), "a snippet is an object"));
    };
    let node = &field.value;
    let body = fields
        .get("body")
        .ok_or_else(|| Located::new(field.key.clone(), "it has no body"))
        .and_then(|body| {
            strings(body).ok_or_else(|| {
                Located::new(node.place("body"), "the body is text or a list of lines")
            })
        })?
        .join("\n");
    let optional = |key: &str, wrong: &str| {
        fields.get(key).map_or_else(
            || Ok(Vec::new()),
            |value| strings(value).ok_or_else(|| Located::new(node.place(key), wrong)),
        )
    };
    let prefixes = optional("prefix", "the prefix is text or a list of them")?;
    let description = optional("description", "the description is text")?.join("\n");
    let scope = optional("scope", "the scope is text")?
        .iter()
        .flat_map(|scope| scope.split(','))
        .map(|id| id.trim().to_lowercase())
        .filter(|id| !id.is_empty())
        .collect();
    Ok(UserSnippet {
        name: field.name.clone(),
        prefixes,
        body,
        description,
        scope,
    })
}

/// What a new snippet file for `language` starts with: how snippets are
/// written, and one as a comment to uncomment and change. `None` is a file
/// of snippets for all languages.
pub(crate) fn template(language: Option<&str>, global: bool) -> String {
    let whose = if global {
        "any language, or those a snippet names in its scope".to_owned()
    } else {
        language.map_or_else(|| "text without a language".to_owned(), str::to_owned)
    };
    let scope = if global {
        "\n  //   \"scope\": \"rust,toml\","
    } else {
        ""
    };
    format!(
        "{{\n  // Snippets for {whose}, in the format of Visual Studio Code's snippet files.\n  // A snippet has a name, a prefix that is typed to get it, a body, as text or\n  // a list of lines, and a description. In the body $1, $2 and so on are the\n  // places Tab goes to, ${{1:text}} is one with text in it, ${{1|a,b|}} offers\n  // a choice, $0 is where the cursor ends, and a variable such as\n  // $TM_FILENAME, $TM_SELECTED_TEXT, $CLIPBOARD, $CURRENT_YEAR or $UUID is\n  // replaced by its value. Uncomment the example and change it:\n  //\n  // \"Print a value\": {{\n  //   \"prefix\": \"log\",{scope}\n  //   \"body\": [\"println!(\\\"${{1:value}} = {{}}\\\", $1);\", \"$0\"],\n  //   \"description\": \"Print a value and its name\"\n  // }}\n}}\n"
    )
}

/// What tells that the files changed: each snippet file with its size and
/// the time it was written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stamp(Vec<(String, u64, Option<SystemTime>)>);

impl Stamp {
    /// The stamp of the snippet files in `dir`.
    pub fn of(dir: &Path) -> Self {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Self::default();
        };
        let mut files: Vec<(String, u64, Option<SystemTime>)> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                scope_of(&name)?;
                let meta = entry.metadata().ok()?;
                meta.is_file()
                    .then(|| (name, meta.len(), meta.modified().ok()))
            })
            .collect();
        files.sort();
        Self(files)
    }
}

/// Whether `path` is a snippet file of `dir`.
pub(crate) fn is_snippet_file(path: &Path, dir: &Path) -> bool {
    path.parent() == Some(dir)
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| scope_of(name).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(files: &[(&str, &str)]) -> Library {
        Library::from_files(
            files
                .iter()
                .map(|(name, text)| ((*name).to_owned(), (*text).to_owned())),
        )
    }

    fn names(snippets: &[&UserSnippet]) -> Vec<String> {
        snippets
            .iter()
            .map(|snippet| snippet.name.clone())
            .collect()
    }

    fn ids(language: &str) -> Vec<String> {
        language_ids(Some(language))
    }

    #[test]
    fn a_snippet_is_read_as_visual_studio_code_writes_it() {
        let library = library(&[(
            "rust.json",
            r#"{
                // comments and trailing commas are fine
                "Print a value": {
                    "prefix": ["log", "pr"],
                    "body": ["println!(\"{}\", $1);", "$0"],
                    "description": "Print",
                },
            }"#,
        )]);
        assert_eq!(library.problems, Vec::<String>::new());
        let found = library.for_language(&ids("Rust"));
        assert_eq!(
            found,
            [&UserSnippet {
                name: "Print a value".to_owned(),
                prefixes: vec!["log".to_owned(), "pr".to_owned()],
                body: "println!(\"{}\", $1);\n$0".to_owned(),
                description: "Print".to_owned(),
                scope: Vec::new(),
            }]
        );
    }

    #[test]
    fn body_and_prefix_are_text_or_lists_and_only_the_body_is_needed() {
        let library = library(&[(
            "rust.json",
            r#"{
                "a": { "prefix": "x", "body": "one\ntwo" },
                "b": { "body": ["line"] },
                "c": { "prefix": [], "body": "" }
            }"#,
        )]);
        let found = library.for_language(&ids("rust"));
        assert_eq!(names(&found), ["a", "b", "c"]);
        assert_eq!(found[0].body, "one\ntwo");
        assert_eq!(found[1].prefixes, Vec::<String>::new());
        assert_eq!(found[1].body, "line");
        assert_eq!(found[2].body, "");
        assert!(!found[1].uses_clipboard());
    }

    #[test]
    fn a_byte_order_mark_and_an_empty_file_are_fine() {
        let library = library(&[
            ("rust.json", "\u{feff}{ \"a\": { \"body\": \"x\" } }"),
            ("go.json", "  \n"),
            ("c.json", "// only a comment\n"),
        ]);
        assert_eq!(library.problems, Vec::<String>::new());
        assert_eq!(library.for_language(&ids("rust")).len(), 1);
        assert_eq!(library.for_language(&ids("go")).len(), 0);
    }

    #[test]
    fn mistakes_are_reported_with_their_file_and_the_rest_still_loads() {
        let library = library(&[
            (
                "rust.json",
                r#"{
                    "good": { "prefix": "g", "body": "ok" },
                    "no body": { "prefix": "n" },
                    "bad body": { "body": 7 },
                    "bad prefix": { "prefix": 1, "body": "x" },
                    "not an object": 5
                }"#,
            ),
            ("go.json", "{ \"a\": "),
            ("toml.json", "[1]"),
            ("notes.txt", "{ ignored"),
        ]);
        assert_eq!(names(&library.for_language(&ids("rust"))), ["good"]);
        assert_eq!(library.problems.len(), 6, "{:?}", library.problems);
        let all = library.problems.join("\n");
        assert_eq!(
            library.problems,
            [
                "rust.json: it has no body at line 3 column 21",
                "rust.json: the body is text or a list of lines at line 4 column 43",
                "rust.json: the prefix is text or a list of them at line 5 column 47",
                "rust.json: a snippet is an object at line 6 column 21",
                "go.json: unexpected end of file at line 1 column 7",
                "toml.json: the file must hold an object of snippets at line 1 column 1",
            ]
        );
        assert!(!all.contains("notes.txt"));
    }

    #[test]
    fn a_snippet_mistake_is_pointed_at_the_name_or_the_part_that_is_wrong() {
        let text = r#"{
            "no body": { "prefix": "n" },
            "bad body": { "body": 7 },
            "bad prefix": { "prefix": 1, "body": "x" },
            "bad scope": { "body": "x", "scope": 5 },
            "not an object": 5,
            "good": { "body": "ok" }
        }"#;
        let problems = problems_in(text);
        let found: Vec<(&str, &str)> = problems
            .iter()
            .map(|problem| (&text[problem.range.clone()], problem.message.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("\"no body\"", "it has no body"),
                ("7", "the body is text or a list of lines"),
                ("1", "the prefix is text or a list of them"),
                ("5", "the scope is text"),
                ("\"not an object\"", "a snippet is an object"),
            ]
        );
        assert!(
            problems
                .iter()
                .all(|problem| problem.severity == Severity::Warning)
        );
    }

    #[test]
    fn a_file_that_is_not_json_is_one_error_and_loads_nothing() {
        let problems = problems_in("{ \"a\": ");
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].severity, Severity::Error);
        assert!(problems_in("  \n").is_empty(), "blank");
        let library = library(&[("rust.json", "{ \"a\": ")]);
        assert_eq!(library.for_language(&ids("rust")).len(), 0);
    }

    #[test]
    fn a_snippet_written_twice_is_the_later_one() {
        let library = library(&[(
            "rust.json",
            r#"{ "a": { "body": "first" }, "b": { "body": "b" }, "a": { "body": "second" } }"#,
        )]);
        let found = library.for_language(&ids("rust"));
        assert_eq!(names(&found), ["b", "a"]);
        assert_eq!(found[1].body, "second");
    }

    #[test]
    fn language_files_hold_a_languages_snippets_global_ones_follow() {
        let library = library(&[
            ("global.json", r#"{ "g": { "prefix": "g", "body": "g" } }"#),
            ("rust.json", r#"{ "r": { "prefix": "r", "body": "r" } }"#),
            ("go.json", r#"{ "o": { "prefix": "o", "body": "o" } }"#),
        ]);
        // Its own first, then the global ones, and nothing of other languages.
        assert_eq!(names(&library.for_language(&ids("Rust"))), ["r", "g"]);
        assert_eq!(names(&library.for_language(&ids("Go"))), ["o", "g"]);
        assert_eq!(names(&library.for_language(&ids("Lua"))), ["g"]);
    }

    #[test]
    fn a_scope_limits_a_global_snippet_to_its_languages() {
        let library = library(&[
            (
                "global.json",
                r#"{
                    "web": { "prefix": "w", "body": "w", "scope": "javascript, TypeScript" },
                    "all": { "prefix": "a", "body": "a" }
                }"#,
            ),
            (
                "extra.code-snippets",
                r#"{ "rs": { "prefix": "e", "body": "e", "scope": "rust" } }"#,
            ),
        ]);
        assert_eq!(
            names(&library.for_language(&ids("TypeScript"))),
            ["web", "all"]
        );
        assert_eq!(names(&library.for_language(&ids("Rust"))), ["all", "rs"]);
        assert_eq!(names(&library.for_language(&ids("Lua"))), ["all"]);
    }

    #[test]
    fn a_language_snippet_replaces_the_global_one_of_its_name() {
        let library = library(&[
            (
                "global.json",
                r#"{ "log": { "prefix": "log", "body": "global" }, "other": { "prefix": "o", "body": "x" } }"#,
            ),
            (
                "rust.json",
                r#"{ "log": { "prefix": "log", "body": "rust" } }"#,
            ),
        ]);
        let rust = library.for_language(&ids("rust"));
        assert_eq!(names(&rust), ["log", "other"]);
        assert_eq!(rust[0].body, "rust");
        // Other languages still get the global one.
        let go = library.for_language(&ids("go"));
        assert_eq!(go[0].body, "global");
    }

    #[test]
    fn languages_are_known_by_their_other_names_too() {
        let library = library(&[
            ("cpp.json", r#"{ "a": { "prefix": "a", "body": "a" } }"#),
            (
                "shellscript.json",
                r#"{ "b": { "prefix": "b", "body": "b" } }"#,
            ),
            (
                "plaintext.json",
                r#"{ "p": { "prefix": "p", "body": "p" } }"#,
            ),
            (
                "typescriptreact.json",
                r#"{ "t": { "prefix": "t", "body": "t" } }"#,
            ),
        ]);
        assert_eq!(names(&library.for_language(&ids("C++"))), ["a"]);
        assert_eq!(names(&library.for_language(&ids("Bash"))), ["b"]);
        assert_eq!(names(&library.for_language(&ids("TSX"))), ["t"]);
        assert_eq!(names(&library.for_language(&language_ids(None))), ["p"]);
        assert_eq!(file_stem(Some("C++")), "cpp");
        assert_eq!(file_stem(Some("Rust")), "rust");
        assert_eq!(file_stem(None), "plaintext");
    }

    #[test]
    fn files_are_told_from_their_names() {
        assert_eq!(
            scope_of("rust.json"),
            Some(Scope::Language("rust".to_owned()))
        );
        assert_eq!(
            scope_of("Rust.JSON"),
            Some(Scope::Language("rust".to_owned()))
        );
        assert_eq!(scope_of("global.json"), Some(Scope::Global));
        assert_eq!(scope_of("mine.code-snippets"), Some(Scope::Global));
        assert_eq!(scope_of("notes.txt"), None);
        assert_eq!(scope_of(".json"), None);
        let dir = Path::new("config").join("snippets");
        assert!(is_snippet_file(&dir.join("rust.json"), &dir));
        assert!(!is_snippet_file(&dir.join("rust.txt"), &dir));
        assert!(!is_snippet_file(
            &Path::new("config").join("rust.json"),
            &dir
        ));
    }

    #[test]
    fn the_folder_is_read_in_the_order_of_the_file_names() {
        let dir = tempfile::tempdir().expect("a directory");
        std::fs::write(dir.path().join("rust.json"), r#"{ "r": { "body": "r" } }"#)
            .expect("written");
        std::fs::write(
            dir.path().join("a.code-snippets"),
            r#"{ "a": { "body": "a" } }"#,
        )
        .expect("written");
        std::fs::write(dir.path().join("readme.txt"), "not snippets").expect("written");
        std::fs::create_dir(dir.path().join("sub.json")).expect("a folder named like a file");
        let library = Library::load(dir.path());
        assert_eq!(library.problems, Vec::<String>::new());
        assert_eq!(names(&library.for_language(&ids("rust"))), ["r", "a"]);
        // No folder, no snippets.
        assert_eq!(
            Library::load(&dir.path().join("missing")),
            Library::default()
        );
    }

    #[test]
    fn the_stamp_changes_when_a_file_does() {
        let dir = tempfile::tempdir().expect("a directory");
        let empty = Stamp::of(dir.path());
        assert_eq!(empty, Stamp::of(&dir.path().join("missing")));
        let file = dir.path().join("rust.json");
        std::fs::write(&file, "{}").expect("written");
        let one = Stamp::of(dir.path());
        assert_ne!(one, empty);
        assert_eq!(one, Stamp::of(dir.path()));
        // A different size is a change, whatever the clock says.
        std::fs::write(&file, "{ }").expect("written");
        assert_ne!(Stamp::of(dir.path()), one);
        // Other files are not watched.
        std::fs::write(dir.path().join("notes.txt"), "x").expect("written");
        assert_eq!(Stamp::of(dir.path()), Stamp::of(dir.path()));
        let before = Stamp::of(dir.path());
        std::fs::write(dir.path().join("notes.txt"), "xy").expect("written");
        assert_eq!(Stamp::of(dir.path()), before);
    }

    #[test]
    fn a_new_file_starts_with_an_example_that_can_be_uncommented() {
        for (language, global) in [(Some("Rust"), false), (None, false), (None, true)] {
            let text = template(language, global);
            // As it is, it is an empty set of snippets.
            let library = Library::from_files([("rust.json".to_owned(), text.clone())]);
            assert_eq!(library.problems, Vec::<String>::new(), "{text}");
            assert_eq!(library.for_language(&ids("rust")).len(), 0);
            // Uncommented, the example is a snippet.
            let uncommented: String = text
                .lines()
                .map(|line| line.strip_prefix("  // ").unwrap_or(line))
                .skip_while(|line| !line.starts_with("\"Print a value\""))
                .collect::<Vec<_>>()
                .join("\n");
            let file = format!("{{\n  {uncommented}");
            let library = Library::from_files([("global.json".to_owned(), file.clone())]);
            assert_eq!(library.problems, Vec::<String>::new(), "{file}");
            let found = library.for_language(&ids("rust"));
            assert_eq!(names(&found), ["Print a value"], "{file}");
            assert_eq!(found[0].prefixes, ["log"]);
            assert_eq!(found[0].body, "println!(\"${1:value} = {}\", $1);\n$0");
        }
        assert!(template(Some("Rust"), false).contains("Snippets for Rust"));
    }
}
