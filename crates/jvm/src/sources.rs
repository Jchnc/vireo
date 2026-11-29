//! Which source file a class was compiled from, and which classes a source file is: Java and
//! Kotlin files declare the package they belong to, and the machine says the name of the file
//! and the package of each class.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Folders that hold what is built or fetched, not what is written.
const SKIPPED: &[&str] = &[
    ".git",
    ".gradle",
    ".idea",
    ".vireo",
    ".mvn",
    "node_modules",
    "target",
    "build",
    "out",
    "bin",
    "dist",
    ".kotlin",
];

/// How many files an index keeps, so that a folder of something else is not walked for ever.
const LIMIT: usize = 50_000;

/// The package a Java or Kotlin source declares: its first `package` statement, which comes
/// before any code.
pub fn package_of_text(text: &str) -> String {
    let mut in_comment = false;
    for line in text.lines() {
        let mut line = line.trim();
        if in_comment {
            let Some((_, rest)) = line.split_once("*/") else {
                continue;
            };
            in_comment = false;
            line = rest.trim();
        }
        while let Some(rest) = line.strip_prefix("/*") {
            if let Some((_, after)) = rest.split_once("*/") {
                line = after.trim();
            } else {
                in_comment = true;
                line = "";
            }
        }
        if line.is_empty() || line.starts_with("//") || line.starts_with('@') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("package ") {
            let name = rest
                .split(|ch: char| ch == ';' || ch.is_whitespace())
                .next()
                .unwrap_or_default();
            return name.trim_matches('`').replace('`', "");
        }
        // Anything else before a package is a declaration: the file has none.
        if !line.starts_with("import ") {
            return String::new();
        }
    }
    String::new()
}

/// The package of the source file at `path`.
pub fn package_of_file(path: &Path) -> String {
    std::fs::read_to_string(path).map_or_else(|_| String::new(), |text| package_of_text(&text))
}

/// Whether `path` is a source of the languages the machine runs and this debugs.
pub fn is_source(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "java" | "kt" | "kts"))
}

/// The source files of a project, found by their name and package.
#[derive(Debug, Default)]
pub struct Sources {
    roots: Vec<PathBuf>,
    index: Option<HashMap<String, Vec<(String, PathBuf)>>>,
}

impl Sources {
    /// Source files below `roots`, which are the folders of the project and of its sources.
    pub fn new(roots: Vec<PathBuf>) -> Self {
        Self { roots, index: None }
    }

    fn built(&mut self) -> &HashMap<String, Vec<(String, PathBuf)>> {
        let roots = &self.roots;
        self.index.get_or_insert_with(|| {
            let mut index: HashMap<String, Vec<(String, PathBuf)>> = HashMap::new();
            let mut count = 0;
            for root in roots {
                walk(root, &mut |path| {
                    count += 1;
                    if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                        let package = package_of_file(path);
                        index
                            .entry(name.to_owned())
                            .or_default()
                            .push((package, path.to_path_buf()));
                    }
                    count < LIMIT
                });
            }
            index
        })
    }

    /// The file called `name` that declares `package`, or the only one of that name when
    /// none declares it.
    pub fn find(&mut self, package: &str, name: &str) -> Option<PathBuf> {
        let found = self.built().get(name)?;
        found
            .iter()
            .find(|(declared, _)| declared == package)
            .or_else(|| (found.len() == 1).then(|| &found[0]))
            .map(|(_, path)| path.clone())
    }

    /// Forgets what was found, for sources have been added or moved.
    pub fn refresh(&mut self) {
        self.index = None;
    }
}

/// The Java and Kotlin sources below `dir`, in the order of their paths: what a compiler is
/// given together when the project has no build tool to say.
pub fn sources_below(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk(dir, &mut |path| {
        found.push(path.to_path_buf());
        found.len() < LIMIT
    });
    found.sort();
    found
}

/// Calls `visit` with each source file below `dir`, until it says `false`.
fn walk(dir: &Path, visit: &mut impl FnMut(&Path) -> bool) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            let skipped = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| SKIPPED.contains(&name));
            if !skipped && !walk(&path, visit) {
                return false;
            }
        } else if is_source(&path) && !visit(&path) {
            return false;
        }
    }
    true
}

/// Whether two paths name the same file, however the slashes and the case are written.
pub fn same_file(a: &Path, b: &Path) -> bool {
    let plain = |path: &Path| {
        path.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('\\', "/")
            .to_lowercase()
    };
    plain(a) == plain(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_package_is_the_first_statement_before_any_code() {
        assert_eq!(package_of_text("package app.util;\nclass A {}"), "app.util");
        assert_eq!(
            package_of_text("// header\n\n/* a\n b */\npackage a.b\nfun main() {}"),
            "a.b"
        );
        assert_eq!(package_of_text("@file:JvmName(\"X\")\npackage k"), "k");
        assert_eq!(
            package_of_text("import a.B;\nclass A { String package = \"x\"; }"),
            ""
        );
        assert_eq!(package_of_text("class A {}\npackage nope;"), "");
        assert_eq!(package_of_text(""), "");
    }

    #[test]
    fn a_class_is_found_by_its_package_and_the_name_of_its_file() {
        let folder = tempfile::tempdir().expect("folder");
        let make = |at: &str, text: &str| {
            let path = folder.path().join(at);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("folders");
            std::fs::write(&path, text).expect("a file");
            path
        };
        let one = make("src/a/Main.java", "package a;\nclass Main {}");
        let two = make("src/b/Main.java", "package b;\nclass Main {}");
        let kotlin = make("src/main/kotlin/Tool.kt", "package tools\nfun f() {}");
        make("build/classes/Main.java", "package a;\n");
        let mut sources = Sources::new(vec![folder.path().to_path_buf()]);

        assert_eq!(sources.find("a", "Main.java"), Some(one));
        assert_eq!(sources.find("b", "Main.java"), Some(two));
        assert_eq!(sources.find("tools", "Tool.kt"), Some(kotlin.clone()));
        // The only file of the name is the one, whatever package the machine says.
        assert_eq!(sources.find("other", "Tool.kt"), Some(kotlin));
        assert_eq!(sources.find("other", "Main.java"), None);
        assert_eq!(sources.find("a", "Missing.java"), None);
    }

    #[test]
    fn paths_are_the_same_file_however_they_are_written() {
        assert!(same_file(
            Path::new(r"C:\Work\Src\A.java"),
            Path::new("c:/work/src/a.java")
        ));
        assert!(!same_file(Path::new("a/A.java"), Path::new("b/A.java")));
    }
}
