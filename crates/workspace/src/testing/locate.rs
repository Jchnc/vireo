//! Finding where a test is declared, with the rules that put a play button
//! beside it in the editor's gutter.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use ropey::Rope;
use vireo_language::{LanguageRegistry, Runnable, RunnableKind, Syntax};

use super::model::Location;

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
        let registry = &self.registry;
        let tests = self
            .files
            .entry(file.to_path_buf())
            .or_insert_with(|| tests_in(registry, language, file))
            .as_ref()?;
        let found = tests.iter().find(|item| item.path == path);
        Some(Location {
            file: file.to_path_buf(),
            line: found.map_or(0, |item| item.line),
            key: found.map(Runnable::key),
        })
    }
}

/// The tests `file` declares, or `None` when it cannot be read.
fn tests_in(registry: &LanguageRegistry, language: &str, file: &Path) -> Option<Vec<Runnable>> {
    let text = std::fs::read_to_string(file).ok()?;
    let language = registry.by_name(language);
    let rope = Rope::from_str(&text);
    let tests = language
        .and_then(|language| Syntax::parse(language, &rope, None, &AtomicBool::new(false)))
        .map(|syntax| syntax.runnables(&rope))
        .unwrap_or_default()
        .into_iter()
        .filter(|item| item.kind == RunnableKind::Test)
        .collect();
    Some(tests)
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
}
