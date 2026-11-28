//! Which class a source file's program is, and which files of a project have one.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::sources::{is_source, package_of_text};

/// A class that starts a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Main {
    /// The class, with its package: `app.Main`, `app.ToolKt`.
    pub class: String,
    /// The file it is in.
    pub file: PathBuf,
}

static JAVA_MAIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[^/\n]*\bstatic\s+void\s+main\s*\(|^[^/\n]*\bvoid\s+main\s*\(\s*\)")
        .expect("a pattern")
});

static KOTLIN_MAIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(?:\s*)(?:suspend\s+)?fun\s+main\s*\(").expect("a pattern"));

static JVM_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"@file:JvmName\(\s*"([\w$]+)"\s*\)"#).expect("a pattern"));

static OBJECT_MAIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?ms)^\s*(?:\w+\s+)*object\s+(\w+)[^{]*\{(?:[^{}]|\{[^{}]*\})*?@JvmStatic\s+fun\s+main\s*\(").expect("a pattern")
});

/// The class a Java file's program is: the file's name with its package, which is what the
/// launcher of a single file runs.
pub fn java_class(file: &Path, text: &str) -> Option<String> {
    let name = file.file_stem()?.to_str()?;
    let package = package_of_text(text);
    Some(if package.is_empty() {
        name.to_owned()
    } else {
        format!("{package}.{name}")
    })
}

/// The class a Kotlin file's program is: for a `main` at the top of the file the class the
/// compiler makes of the file, `FileKt`, or the name `@file:JvmName` gives it; for the `main` of
/// an `object`, that object.
pub fn kotlin_class(file: &Path, text: &str) -> Option<String> {
    let package = package_of_text(text);
    let qualified = |name: &str| {
        if package.is_empty() {
            name.to_owned()
        } else {
            format!("{package}.{name}")
        }
    };
    if let Some(found) = OBJECT_MAIN.captures(text) {
        return Some(qualified(&found[1]));
    }
    let stem = file.file_stem()?.to_str()?;
    let mut chars = stem.chars();
    let capitalized: String = chars
        .next()
        .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())?;
    let name = JVM_NAME
        .captures(text)
        .map_or_else(|| format!("{capitalized}Kt"), |found| found[1].to_owned());
    Some(qualified(&name))
}

/// Whether the text of a file has a `main` that starts a program.
pub fn has_main(file: &Path, text: &str) -> bool {
    if crate::build::is_kotlin(file) {
        KOTLIN_MAIN.is_match(text) || OBJECT_MAIN.is_match(text)
    } else {
        JAVA_MAIN.is_match(text)
    }
}

/// The class of the program of the file at `file`, which holds `text`, when it has one.
pub fn class_of(file: &Path, text: &str) -> Option<String> {
    if !has_main(file, text) {
        return None;
    }
    if crate::build::is_kotlin(file) {
        kotlin_class(file, text)
    } else {
        java_class(file, text)
    }
}

/// How many files are read when a project is looked through.
const FILE_LIMIT: usize = 3000;

/// The files of the project at `root` that start a program, in the sources and not in the tests.
pub fn find_mains(root: &Path) -> Vec<Main> {
    let mut found = Vec::new();
    let mut read = 0;
    look(root, &mut read, &mut found);
    found.sort_by(|a, b| a.class.cmp(&b.class));
    found
}

fn look(dir: &Path, read: &mut usize, found: &mut Vec<Main>) {
    const SKIPPED: &[&str] = &[
        ".git",
        ".gradle",
        ".idea",
        ".mvn",
        "node_modules",
        "target",
        "build",
        "out",
        "bin",
        "test",
        "tests",
    ];
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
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
                .is_some_and(|name| SKIPPED.contains(&name) || name.starts_with('.'));
            if !skipped {
                look(&path, read, found);
            }
        } else if is_source(&path) && *read < FILE_LIMIT {
            *read += 1;
            if let Some(class) = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| class_of(&path, &text))
            {
                found.push(Main { class, file: path });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_java_program_is_the_class_of_its_file() {
        let text =
            "package app;\npublic class Main {\n  public static void main(String[] args) {}\n}\n";
        assert_eq!(
            class_of(Path::new("src/app/Main.java"), text),
            Some("app.Main".to_owned())
        );
        assert_eq!(
            class_of(Path::new("A.java"), "class A { void run() {} }"),
            None
        );
        // The instance `main` of recent Java starts a program too.
        assert_eq!(
            class_of(Path::new("A.java"), "class A { void main() {} }"),
            Some("A".to_owned())
        );
        assert_eq!(
            class_of(
                Path::new("A.java"),
                "// static void main(String[] a)\nclass A {}"
            ),
            None
        );
    }

    #[test]
    fn a_kotlin_main_belongs_to_the_class_the_compiler_makes_of_the_file() {
        let top = "package demo\n\nfun main(args: Array<String>) {\n}\n";
        assert_eq!(
            class_of(Path::new("src/App.kt"), top),
            Some("demo.AppKt".to_owned())
        );
        assert_eq!(
            class_of(Path::new("app.kt"), "fun main() {}"),
            Some("AppKt".to_owned())
        );
        let named = "@file:JvmName(\"Tool\")\npackage t\nfun main() {}";
        assert_eq!(
            class_of(Path::new("x.kt"), named),
            Some("t.Tool".to_owned())
        );
        let suspended = "suspend fun main() {}";
        assert_eq!(
            class_of(Path::new("Co.kt"), suspended),
            Some("CoKt".to_owned())
        );
        assert_eq!(class_of(Path::new("Lib.kt"), "fun helper() {}"), None);
        let object =
            "package o\nobject Cli {\n    @JvmStatic\n    fun main(args: Array<String>) {}\n}";
        assert_eq!(
            class_of(Path::new("Cli.kt"), object),
            Some("o.Cli".to_owned())
        );
    }

    #[test]
    fn the_programs_of_a_project_are_found_outside_its_tests_and_builds() {
        let folder = tempfile::tempdir().expect("folder");
        let make = |at: &str, text: &str| {
            let path = folder.path().join(at);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("folders");
            std::fs::write(path, text).expect("a file");
        };
        make(
            "src/main/java/app/Main.java",
            "package app;\nclass Main { public static void main(String[] a) {} }",
        );
        make("src/main/kotlin/Tool.kt", "fun main() {}");
        make(
            "src/test/java/app/MainTest.java",
            "class MainTest { public static void main(String[] a) {} }",
        );
        make(
            "build/classes/Main.java",
            "class Main { public static void main(String[] a) {} }",
        );
        make("src/main/java/app/Util.java", "package app;\nclass Util {}");
        let classes: Vec<String> = find_mains(folder.path())
            .into_iter()
            .map(|main| main.class)
            .collect();
        assert_eq!(classes, ["ToolKt", "app.Main"]);
    }
}
