//! Finding where a test is declared, with the rules that put a play button
//! beside it in the editor's gutter.
//!
//! The languages the editor parses use the same rules as its gutter. The
//! others, which have no grammar bundled, are read by [`scan`], which finds
//! the declarations a test tool of the language looks for.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use ropey::Rope;
use vireo_language::{LanguageRegistry, Runnable, RunnableKind, Syntax};

use super::model::Location;
use super::scan;

/// Reads files for the tests they declare, each file once.
pub(crate) struct Finder {
    registry: LanguageRegistry,
    /// The tests of the files read, `None` for a file that is not there.
    files: HashMap<PathBuf, Option<Vec<Runnable>>>,
}

impl Finder {
    pub fn new() -> Self {
        Self {
            registry: LanguageRegistry::new(),
            files: HashMap::new(),
        }
    }

    /// Where the test `path` (the names of the groups around it, then its
    /// own) is declared in `file`, written in `language`. A test the file
    /// does not show, such as one a macro makes, is placed at the file's
    /// top; a file that is not there gives `None`.
    pub fn find(&mut self, language: &str, file: &Path, path: &[String]) -> Option<Location> {
        let tests = self.tests(language, file)?;
        let found = tests.iter().find(|item| item.path == path);
        Some(Location {
            file: file.to_path_buf(),
            line: found.map_or(0, |item| item.line),
            key: found.map(Runnable::key),
        })
    }

    /// The tests `file` declares, written in `language`, in the order of
    /// the file; none when the file is not there.
    pub fn declared(&mut self, language: &str, file: &Path) -> Vec<(Vec<String>, Location)> {
        self.tests(language, file)
            .map(|tests| {
                tests
                    .iter()
                    .map(|item| {
                        let place = Location {
                            file: file.to_path_buf(),
                            line: item.line,
                            key: Some(item.key()),
                        };
                        (item.path.clone(), place)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn tests(&mut self, language: &str, file: &Path) -> Option<&Vec<Runnable>> {
        let registry = &self.registry;
        self.files
            .entry(file.to_path_buf())
            .or_insert_with(|| tests_in(registry, language, file))
            .as_ref()
    }
}

/// The tests `file` declares, or `None` when it cannot be read.
fn tests_in(registry: &LanguageRegistry, language: &str, file: &Path) -> Option<Vec<Runnable>> {
    let text = std::fs::read_to_string(file).ok()?;
    let tests = match registry.by_name(language) {
        Some(bundled) => {
            let rope = Rope::from_str(&text);
            Syntax::parse(bundled, &rope, None, &AtomicBool::new(false))
                .map(|syntax| syntax.runnables(&rope))
                .unwrap_or_default()
        }
        None => scan::find(language, &text),
    };
    Some(
        tests
            .into_iter()
            .filter(|item| item.kind == RunnableKind::Test)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(path: &[&str]) -> Vec<String> {
        path.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_test_is_found_by_its_path_in_the_file() {
        let dir = tempfile::tempdir().expect("a folder");
        let file = dir.path().join("lib.rs");
        std::fs::write(
            &file,
            "fn helper() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n\n    #[test]\n    fn subtracts() {}\n}\n",
        )
        .expect("written");
        let mut finder = Finder::new();

        let adds = finder
            .find("Rust", &file, &names(&["tests", "adds"]))
            .expect("a place");
        let subtracts = finder
            .find("Rust", &file, &names(&["tests", "subtracts"]))
            .expect("a place");

        assert_eq!(adds.line, 5);
        assert_eq!(adds.key.as_deref(), Some("test:tests::adds"));
        assert_eq!(subtracts.line, 8);
    }

    #[test]
    fn a_test_the_file_does_not_show_is_at_its_top() {
        let dir = tempfile::tempdir().expect("a folder");
        let file = dir.path().join("lib.rs");
        std::fs::write(&file, "fn helper() {}\n").expect("written");

        let place = Finder::new()
            .find("Rust", &file, &names(&["generated"]))
            .expect("a place");

        assert_eq!((place.line, place.key), (0, None));
    }

    #[test]
    fn a_file_that_is_not_there_has_no_place() {
        let missing = Path::new("vireo-no-such-folder").join("lib.rs");

        assert_eq!(Finder::new().find("Rust", &missing, &names(&["x"])), None);
    }

    #[test]
    fn every_test_of_a_file_is_listed_in_its_order() {
        let dir = tempfile::tempdir().expect("a folder");
        let file = dir.path().join("math.test.ts");
        std::fs::write(
            &file,
            "describe('math', () => {\n  it('adds', () => {});\n  it('subtracts', () => {});\n});\ntest('top', () => {});\n",
        )
        .expect("written");

        let tests = Finder::new().declared("TypeScript", &file);

        let found: Vec<(String, usize)> = tests
            .iter()
            .map(|(path, place)| (path.join(" > "), place.line))
            .collect();
        assert_eq!(
            found,
            [
                ("math > adds".to_owned(), 1),
                ("math > subtracts".to_owned(), 2),
                ("top".to_owned(), 4),
            ]
        );
    }

    #[test]
    fn languages_without_a_grammar_are_read_by_their_declarations() {
        let dir = tempfile::tempdir().expect("a folder");
        let file = dir.path().join("MathTests.cs");
        std::fs::write(
            &file,
            "public class MathTests\n{\n    [Fact]\n    public void Adds() {}\n}\n",
        )
        .expect("written");

        let place = Finder::new()
            .find("C#", &file, &names(&["MathTests", "Adds"]))
            .expect("a place");

        assert_eq!(place.line, 3);
    }
}
