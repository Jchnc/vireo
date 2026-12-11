//! Runnable items of a file: the programs, tests and groups of tests that a
//! tool can run on their own, found in the syntax tree.
//!
//! What a language calls a test is a convention, not syntax, so each
//! language has its own rules. They only look at the items a file declares
//! at its top and in the groups it nests, never at the bodies of functions,
//! so the cost follows the number of items rather than the size of the file.

mod go;
mod http;
mod java;
mod javascript;
mod jvm;
mod kotlin;
mod python;
mod rust;
pub mod scan;

use ropey::Rope;
use tree_sitter as ts;

/// What a [`Runnable`] runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunnableKind {
    /// The program the file starts: `fn main`, `func main`, the
    /// `__main__` block of a script.
    Main,
    /// A single test.
    Test,
    /// Tests that share a name and run together: a module, a class, a
    /// `describe` block.
    Group,
    /// A request of a `.http` file, which is sent rather than run.
    Request,
}

/// An item that can be run, and where its button goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runnable {
    /// What it runs.
    pub kind: RunnableKind,
    /// The line its declaration starts on, counted from 0.
    pub line: usize,
    /// The names of the groups around it, outermost first, and its own
    /// last: `["tests", "adds"]` for a test in `mod tests`, or the titles
    /// of the blocks a JavaScript test is in. A program has the one name
    /// the language gives it.
    pub path: Vec<String>,
}

impl Runnable {
    /// What names the item across the edits that move it: its kind and its
    /// path.
    pub fn key(&self) -> String {
        let kind = match self.kind {
            RunnableKind::Main => "main",
            RunnableKind::Test => "test",
            RunnableKind::Group => "group",
            RunnableKind::Request => "request",
        };
        format!("{kind}:{}", self.path.join("::"))
    }
}

/// How many levels of modules, groups or types the walk of a tree goes down. Each level is a call
/// of the walk, and what a file nests further than this is not a place to run tests from.
const MAX_NESTING: usize = 64;

/// The most text whose lines are read for the tests of a language that has no rules for its tree.
const SCAN_LIMIT_BYTES: usize = 1024 * 1024;

/// The runnable items of `rope`, a file of `language`, which are not found in its tree but by
/// reading its lines, when that is how the tests of the language are found, as for the languages
/// of `scan`: they have a grammar for their colors and no rules for their tests.
pub(crate) fn scanned(language: &str, rope: &Rope) -> Option<Vec<Runnable>> {
    if !matches!(language, "C#" | "PHP" | "Ruby" | "Dart" | "Swift") {
        return None;
    }
    Some(if rope.len_bytes() > SCAN_LIMIT_BYTES {
        Vec::new()
    } else {
        scan::find(language, &rope.to_string())
    })
}

/// The runnable items of the tree `root` of `rope`, in the order of the
/// file, when `language` has rules for them.
pub(crate) fn find(language: &str, root: ts::Node<'_>, rope: &Rope) -> Vec<Runnable> {
    match language {
        "Rust" => rust::find(root, rope),
        "JavaScript" | "TypeScript" | "TSX" => javascript::find(root, rope),
        "Python" => python::find(root, rope),
        "Go" => go::find(root, rope),
        "Java" => java::find(root, rope),
        "Kotlin" => kotlin::find(root, rope),
        "HTTP" => http::find(root, rope),
        _ => Vec::new(),
    }
}

/// Whether the programs and tests of `language` are followed by one of Vireo's debug adapters,
/// so that the run buttons of its items have a Debug command: Rust (LLDB), Python (debugpy),
/// JavaScript and TypeScript (js-debug), Go (Delve), and Java and Kotlin (the debugger of the Java
/// machine).
pub fn is_debuggable(language: &str) -> bool {
    matches!(
        language,
        "Rust" | "Python" | "JavaScript" | "TypeScript" | "TSX" | "Go" | "Java" | "Kotlin"
    )
}

/// The text of `node`.
fn text(rope: &Rope, node: ts::Node<'_>) -> String {
    rope.byte_slice(node.byte_range()).to_string()
}

/// The text of the child `field` of `node`.
fn field_text(rope: &Rope, node: ts::Node<'_>, field: &str) -> Option<String> {
    node.child_by_field_name(field).map(|name| text(rope, name))
}

/// The line `node` starts on.
fn line_of(node: ts::Node<'_>) -> usize {
    node.start_position().row
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::{LanguageRegistry, Syntax};

    /// The runnables of `source`, written in `language`, as
    /// `(kind, line, path joined by "/")`.
    pub(super) fn found(language: &str, source: &str) -> Vec<(RunnableKind, usize, String)> {
        let language = LanguageRegistry::new()
            .by_name(language)
            .expect("a bundled language");
        let rope = Rope::from_str(source);
        let syntax = Syntax::parse(language, &rope, None, &AtomicBool::new(false)).expect("parses");
        syntax
            .runnables(&rope)
            .into_iter()
            .map(|item| (item.kind, item.line, item.path.join("/")))
            .collect()
    }

    #[test]
    fn the_languages_a_debug_adapter_follows_are_told() {
        for language in ["Rust", "Python", "TypeScript", "Go", "Java", "Kotlin"] {
            assert!(is_debuggable(language), "{language}");
        }
        for language in ["C#", "PHP", "Ruby", "HTTP", "Swift"] {
            assert!(!is_debuggable(language), "{language}");
        }
    }

    #[test]
    fn keys_tell_kind_and_path_but_not_line() {
        let test = Runnable {
            kind: RunnableKind::Test,
            line: 4,
            path: vec!["tests".to_owned(), "adds".to_owned()],
        };
        let moved = Runnable {
            line: 9,
            ..test.clone()
        };
        let group = Runnable {
            kind: RunnableKind::Group,
            ..test.clone()
        };
        assert_eq!(test.key(), "test:tests::adds");
        assert_eq!(test.key(), moved.key());
        assert_ne!(test.key(), group.key());
    }

    #[test]
    fn languages_without_rules_have_nothing_to_run() {
        assert_eq!(found("JSON", "{ \"test\": 1 }"), []);
        assert_eq!(found("Lua", "function main() end"), []);
    }
}
