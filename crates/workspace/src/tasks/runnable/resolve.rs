//! What a file's items need to be run: the Cargo package and target it
//! belongs to, the test runner its `package.json` names, the folder of its
//! `go.mod`.
//!
//! [`resolve`] reads the project and belongs on a background thread; the
//! rules it applies are plain functions of paths and text.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{JavaBuild, JsRunner, Select, Setup};
use crate::tasks::detect::{CrateTarget, TargetKind, read_targets};
use crate::testing::java::Build;

/// What was worked out for a file.
pub(crate) struct Resolved {
    /// The setup, or what is missing for one.
    pub setup: Result<Setup, String>,
    /// The Cargo targets of the project, for the next file.
    pub targets: Option<Arc<Vec<CrateTarget>>>,
}

/// Works out how to run the items of `file`, written in `language`, in the
/// project at `root`. `known` is what an earlier call found of the Cargo
/// project.
pub(crate) fn resolve(
    language: &str,
    file: &Path,
    root: &Path,
    known: Option<Arc<Vec<CrateTarget>>>,
) -> Resolved {
    let (file, root) = (slashed(file), slashed(root));
    let mut targets = None;
    let setup = match language {
        "Rust" => {
            let all = known.unwrap_or_else(|| Arc::new(read_targets(Path::new(&root))));
            targets = Some(Arc::clone(&all));
            rust(&file, &all)
        }
        "JavaScript" | "TypeScript" | "TSX" => Ok(javascript(&file, &root, |path| {
            std::fs::read_to_string(path).ok()
        })),
        "Python" => Ok(Setup::Python {
            file: relative(&file, &root).to_owned(),
        }),
        "Go" => Ok(go(&file, &root, |path| Path::new(path).is_file())),
        "Java" | "Kotlin" => Ok(java(
            &file,
            &root,
            |path| Path::new(path).is_file(),
            |path| std::fs::read_to_string(path).ok(),
        )),
        other => Err(format!("{other} files have nothing to run here.")),
    };
    Resolved { setup, targets }
}

/// `path` with `/` separators and without the prefix of verbatim paths.
pub(crate) fn slashed(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    text.strip_prefix("//?/")
        .map_or(text.clone(), str::to_owned)
}

/// `path` below `dir`, when it is, compared without regard to case.
fn below<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let rest = path.get(dir.len()..)?;
    let head = path.get(..dir.len())?;
    (head.eq_ignore_ascii_case(dir) && rest.starts_with('/')).then(|| &rest[1..])
}

/// `file` relative to `root`; as it is when it lies elsewhere.
fn relative<'a>(file: &'a str, root: &str) -> &'a str {
    below(file, root).unwrap_or(file)
}

/// The folder of `path`.
fn parent(path: &str) -> Option<&str> {
    path.rsplit_once('/').map(|(dir, _)| dir)
}

/// The folders from the one holding `file` up to `root`, innermost first.
fn folders<'a>(file: &'a str, root: &'a str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut dir = parent(file);
    while let Some(current) = dir {
        if below(current, root).is_none() && !current.eq_ignore_ascii_case(root) {
            break;
        }
        out.push(current);
        if current.eq_ignore_ascii_case(root) {
            break;
        }
        dir = parent(current);
    }
    out
}

/// Where `file`, a Rust source, sits among the `targets`: the package and
/// target whose crate it is in, and the modules that lead to it.
pub(super) fn rust(file: &str, targets: &[CrateTarget]) -> Result<Setup, String> {
    let select_of = |target: &CrateTarget| match target.kind {
        TargetKind::Lib => Select::Lib,
        TargetKind::Bin => Select::Bin(target.name.clone()),
        TargetKind::Example => Select::Example(target.name.clone()),
        TargetKind::Test => Select::Test(target.name.clone()),
        TargetKind::Other => Select::Any,
    };
    if let Some(root) = targets
        .iter()
        .find(|target| target.root_file.eq_ignore_ascii_case(file))
    {
        return Ok(Setup::Rust {
            package: root.package.clone(),
            select: select_of(root),
            module: Vec::new(),
        });
    }
    // The crate whose folder is the closest around the file.
    let mut around: Vec<(&CrateTarget, &str)> = targets
        .iter()
        .filter(|target| target.kind != TargetKind::Other)
        .filter_map(|target| {
            let dir = parent(&target.root_file)?;
            Some((target, below(file, dir)?))
        })
        .collect();
    let closest = around
        .iter()
        .map(|(_, inside)| inside.matches('/').count())
        .min()
        .ok_or("This file is not part of a Cargo package.")?;
    around.retain(|(_, inside)| inside.matches('/').count() == closest);
    let (first, inside) = around[0];
    // A library and a binary that share a folder share its modules, and
    // which of them holds the file is not known.
    Ok(Setup::Rust {
        package: first.package.clone(),
        select: if around.len() == 1 {
            select_of(first)
        } else {
            Select::Any
        },
        module: modules(inside),
    })
}

/// The modules a source file `inside` its crate's folder stands for:
/// `a/b.rs` is `a::b`, `a/mod.rs` is `a`.
fn modules(inside: &str) -> Vec<String> {
    let path = inside.strip_suffix(".rs").unwrap_or(inside);
    let mut names: Vec<String> = path.split('/').map(str::to_owned).collect();
    if names.last().is_some_and(|name| name == "mod") {
        names.pop();
    }
    names
}

/// The test runner and folder of the `package.json` closest around
/// `file`, below `root`.
pub(super) fn javascript(file: &str, root: &str, read: impl Fn(&str) -> Option<String>) -> Setup {
    let found = folders(file, root).into_iter().find_map(|dir| {
        let text = read(&format!("{dir}/package.json"))?;
        Some((dir, text))
    });
    let (dir, text) = found.unwrap_or((root, String::new()));
    Setup::JavaScript {
        runner: runner(&text),
        cwd: PathBuf::from(dir),
        file: relative(file, dir).to_owned(),
    }
}

/// How to run the Java or Kotlin program of `file`: by the build tool of the closest
/// Maven or Gradle project around it, when that tool can start the class. A
/// Gradle project can when its `application` plugin names the class, as `run`
/// starts what the build file says; Maven's exec plugin starts any class of a project that
/// stands alone, but not one that is built with its siblings. What the tool does not run, and
/// Kotlin that no tool builds, Vireo runs itself. `has` tells whether a file exists and `read`
/// gives its text.
pub(super) fn java(
    file: &str,
    root: &str,
    has: impl Fn(&str) -> bool,
    read: impl Fn(&str) -> Option<String>,
) -> Setup {
    let class = read(file).map_or_else(String::new, |text| class_of(file, &text));
    // The closest build file is the project's: the ones above it belong to what contains it.
    let project = folders(file, root).into_iter().find_map(|dir| {
        let tool = Build::in_files(|name| has(&format!("{dir}/{name}")))?;
        Some((dir, tool))
    });
    let build = project.and_then(|(dir, tool)| {
        let runs = match tool {
            Build::Maven => {
                let text = |path: &Path| read(&slashed(path));
                vireo_jvm::build::maven_reactor(Path::new(dir), Path::new(root), &text).is_none()
            }
            Build::Gradle => ["build.gradle", "build.gradle.kts"]
                .iter()
                .filter_map(|name| read(&format!("{dir}/{name}")))
                .any(|text| text.contains("application") && text.contains(&class)),
        };
        (runs && !class.is_empty()).then(|| JavaBuild {
            tool,
            program: tool.program(Path::new(dir)),
            dir: PathBuf::from(dir),
            class: class.clone(),
        })
    });
    let launcher =
        build.is_none() && (project.is_some() || vireo_jvm::build::is_kotlin(Path::new(file)));
    Setup::Java {
        file: relative(file, root).to_owned(),
        build,
        launcher,
    }
}

/// The class that starts the program of the Java or Kotlin source `file`, which holds `text`,
/// with the package it declares.
fn class_of(file: &str, text: &str) -> String {
    let file = Path::new(file);
    let class = if vireo_jvm::build::is_kotlin(file) {
        vireo_jvm::mains::kotlin_class(file, text)
    } else {
        vireo_jvm::mains::java_class(file, text)
    };
    class.unwrap_or_default()
}

/// The runner a `package.json` depends on, or runs in its `test` script.
fn runner(package_json: &str) -> Option<JsRunner> {
    let json: serde_json::Value = serde_json::from_str(package_json).ok()?;
    let depends = |name: &str| {
        ["dependencies", "devDependencies"]
            .iter()
            .any(|section| json.get(section).and_then(|deps| deps.get(name)).is_some())
    };
    let script = json
        .get("scripts")
        .and_then(|scripts| scripts.get("test"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let names = |name: &str| depends(name) || script.contains(name);
    if names("vitest") {
        Some(JsRunner::Vitest)
    } else if names("jest") {
        Some(JsRunner::Jest)
    } else if names("@playwright/test") || script.contains("playwright test") {
        Some(JsRunner::Playwright)
    } else if names("mocha") {
        Some(JsRunner::Mocha)
    } else if script.contains("node --test") || script.contains("node:test") {
        Some(JsRunner::NodeTest)
    } else if script.contains("bun test") || depends("@types/bun") || depends("bun-types") {
        Some(JsRunner::Bun)
    } else {
        None
    }
}

/// The module folder and package of a Go `file`: the closest folder around
/// it with a `go.mod`, or `root`.
pub(super) fn go(file: &str, root: &str, is_file: impl Fn(&str) -> bool) -> Setup {
    let module = folders(file, root)
        .into_iter()
        .find(|dir| is_file(&format!("{dir}/go.mod")))
        .unwrap_or(root);
    let package = parent(file)
        .and_then(|dir| below(dir, module))
        .map_or_else(|| ".".to_owned(), |inside| format!("./{inside}"));
    Setup::Go {
        cwd: PathBuf::from(module),
        package,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(package: &str, name: &str, kind: TargetKind, root_file: &str) -> CrateTarget {
        CrateTarget {
            package: package.to_owned(),
            name: name.to_owned(),
            kind,
            root_file: root_file.to_owned(),
        }
    }

    fn workspace() -> Vec<CrateTarget> {
        vec![
            target(
                "core",
                "core",
                TargetKind::Lib,
                "C:/p/crates/core/src/lib.rs",
            ),
            target("app", "app", TargetKind::Bin, "C:/p/crates/app/src/main.rs"),
            target(
                "app",
                "tool",
                TargetKind::Bin,
                "C:/p/crates/app/src/bin/tool.rs",
            ),
            target(
                "app",
                "api",
                TargetKind::Test,
                "C:/p/crates/app/tests/api.rs",
            ),
            target(
                "app",
                "tour",
                TargetKind::Example,
                "C:/p/crates/app/examples/tour.rs",
            ),
            target(
                "core",
                "speed",
                TargetKind::Other,
                "C:/p/crates/core/benches/speed.rs",
            ),
        ]
    }

    fn rust_of(file: &str) -> Setup {
        rust(file, &workspace()).expect("part of a package")
    }

    fn rust_setup(package: &str, select: Select, module: &[&str]) -> Setup {
        Setup::Rust {
            package: package.to_owned(),
            select,
            module: module.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    #[test]
    fn the_root_file_of_a_crate_is_its_target() {
        assert_eq!(
            rust_of("C:/p/crates/core/src/lib.rs"),
            rust_setup("core", Select::Lib, &[])
        );
        assert_eq!(
            rust_of("C:/p/crates/app/src/bin/tool.rs"),
            rust_setup("app", Select::Bin("tool".to_owned()), &[])
        );
        assert_eq!(
            rust_of("c:/P/crates/app/tests/api.rs"),
            rust_setup("app", Select::Test("api".to_owned()), &[]),
            "case does not matter"
        );
        assert_eq!(
            rust_of("C:/p/crates/app/examples/tour.rs"),
            rust_setup("app", Select::Example("tour".to_owned()), &[])
        );
    }

    #[test]
    fn a_module_file_is_in_the_crate_whose_folder_holds_it() {
        assert_eq!(
            rust_of("C:/p/crates/core/src/syntax/folds.rs"),
            rust_setup("core", Select::Lib, &["syntax", "folds"])
        );
        assert_eq!(
            rust_of("C:/p/crates/core/src/syntax/mod.rs"),
            rust_setup("core", Select::Lib, &["syntax"])
        );
    }

    #[test]
    fn a_library_and_a_binary_in_one_folder_share_their_modules() {
        let targets = vec![
            target("both", "both", TargetKind::Lib, "C:/p/src/lib.rs"),
            target("both", "both", TargetKind::Bin, "C:/p/src/main.rs"),
        ];

        assert_eq!(
            rust("C:/p/src/util.rs", &targets),
            Ok(rust_setup("both", Select::Any, &["util"]))
        );
    }

    #[test]
    fn the_closest_crate_folder_wins() {
        let targets = vec![
            target("big", "big", TargetKind::Lib, "C:/p/src/lib.rs"),
            target("big", "tool", TargetKind::Bin, "C:/p/src/bin/tool/main.rs"),
        ];

        assert_eq!(
            rust("C:/p/src/bin/tool/args.rs", &targets),
            Ok(rust_setup("big", Select::Bin("tool".to_owned()), &["args"]))
        );
    }

    #[test]
    fn a_file_outside_every_package_cannot_be_run() {
        assert!(rust("C:/p/scripts/gen.rs", &workspace()).is_err());
        assert!(rust("C:/p/crates/core/src/x.rs", &[]).is_err());
    }

    #[test]
    fn the_closest_package_json_names_the_runner() {
        let read = |path: &str| match path {
            "C:/p/web/package.json" => {
                Some(r#"{ "devDependencies": { "vitest": "^2" } }"#.to_owned())
            }
            "C:/p/package.json" => Some(r#"{ "devDependencies": { "jest": "^29" } }"#.to_owned()),
            _ => None,
        };

        let inner = javascript("C:/p/web/src/a.test.ts", "C:/p", read);
        assert_eq!(
            inner,
            Setup::JavaScript {
                runner: Some(JsRunner::Vitest),
                cwd: PathBuf::from("C:/p/web"),
                file: "src/a.test.ts".to_owned(),
            }
        );
        let outer = javascript("C:/p/lib/b.test.js", "C:/p", read);
        assert_eq!(
            outer,
            Setup::JavaScript {
                runner: Some(JsRunner::Jest),
                cwd: PathBuf::from("C:/p"),
                file: "lib/b.test.js".to_owned(),
            }
        );
    }

    #[test]
    fn the_test_script_names_a_runner_too() {
        assert_eq!(
            runner(r#"{ "scripts": { "test": "jest --ci" } }"#),
            Some(JsRunner::Jest)
        );
        assert_eq!(
            runner(r#"{ "scripts": { "test": "vitest run" } }"#),
            Some(JsRunner::Vitest)
        );
        assert_eq!(
            runner(r#"{ "scripts": { "test": "mocha" } }"#),
            Some(JsRunner::Mocha)
        );
        assert_eq!(
            runner(r#"{ "devDependencies": { "@playwright/test": "1" } }"#),
            Some(JsRunner::Playwright)
        );
        assert_eq!(
            runner(r#"{ "scripts": { "test": "node --test" } }"#),
            Some(JsRunner::NodeTest)
        );
        assert_eq!(
            runner(r#"{ "scripts": { "test": "bun test" } }"#),
            Some(JsRunner::Bun)
        );
        assert_eq!(runner(r#"{ "scripts": { "test": "tap" } }"#), None);
        assert_eq!(runner("not json"), None);
    }

    #[test]
    fn go_runs_a_package_from_the_folder_of_its_module() {
        let is_file = |path: &str| path == "C:/p/svc/go.mod";

        assert_eq!(
            go("C:/p/svc/internal/math/add_test.go", "C:/p", is_file),
            Setup::Go {
                cwd: PathBuf::from("C:/p/svc"),
                package: "./internal/math".to_owned(),
            }
        );
        assert_eq!(
            go("C:/p/svc/main.go", "C:/p", is_file),
            Setup::Go {
                cwd: PathBuf::from("C:/p/svc"),
                package: ".".to_owned(),
            }
        );
    }

    #[test]
    fn without_a_go_mod_the_project_is_the_module() {
        assert_eq!(
            go("C:/p/cmd/x/main.go", "C:/p", |_| false),
            Setup::Go {
                cwd: PathBuf::from("C:/p"),
                package: "./cmd/x".to_owned(),
            }
        );
    }

    #[test]
    fn a_file_of_this_crate_is_found_through_cargo_metadata() {
        // This crate is a Cargo project, and `cargo metadata` needs no
        // network for it.
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let file = root.join("src").join("tasks").join("runnable.rs");

        let resolved = resolve("Rust", &file, root, None);

        assert_eq!(
            resolved.setup,
            Ok(rust_setup(
                "vireo-workspace",
                Select::Lib,
                &["tasks", "runnable"]
            ))
        );
        assert!(resolved.targets.is_some_and(|targets| !targets.is_empty()));
    }

    /// `file` among `files`, the first of each pair being a path and the second its text.
    fn java_in(files: &[(&str, &str)], file: &str) -> Setup {
        let has = |path: &str| files.iter().any(|(name, _)| *name == path);
        let read = |path: &str| {
            files
                .iter()
                .find(|(name, _)| *name == path)
                .map(|(_, text)| (*text).to_owned())
        };
        java(file, "C:/p", has, read)
    }

    const APP: &str = "C:/p/app/src/main/java/demo/App.java";
    const APP_TEXT: &str = "package demo;\nclass App {}\n";

    #[test]
    fn a_java_file_of_a_maven_project_runs_by_maven_from_its_module() {
        let files = [(APP, APP_TEXT), ("C:/p/app/pom.xml", "")];

        let Setup::Java { file, build, .. } = java_in(&files, APP) else {
            panic!("a Java setup");
        };

        assert_eq!(file, "app/src/main/java/demo/App.java");
        let build = build.expect("Maven runs it");
        assert_eq!(build.tool, Build::Maven);
        assert_eq!(build.class, "demo.App");
        assert_eq!(build.dir, PathBuf::from("C:/p/app"));
    }

    #[test]
    fn a_gradle_project_runs_only_the_class_its_application_names() {
        let build = |gradle: &str| {
            let files = [(APP, APP_TEXT), ("C:/p/build.gradle", gradle)];
            match java_in(&files, APP) {
                Setup::Java { build, .. } => build,
                _ => None,
            }
        };

        let named = build("plugins { id 'application' }\napplication { mainClass = 'demo.App' }");
        let other = build("plugins { id 'application' }\napplication { mainClass = 'demo.Other' }");
        let plain = build("plugins { id 'java' }");

        assert_eq!(named.map(|build| build.tool), Some(Build::Gradle));
        assert_eq!(other, None);
        assert_eq!(plain, None);
    }

    #[test]
    fn a_java_file_outside_any_build_is_run_from_its_source() {
        let files = [(APP, APP_TEXT), ("C:/other/pom.xml", "")];

        let Setup::Java { build, .. } = java_in(&files, APP) else {
            panic!("a Java setup");
        };

        assert_eq!(build, None);
    }

    /// Whether Vireo runs the Java or Kotlin `file` of `files` itself.
    fn runs_itself(files: &[(&str, &str)], file: &str) -> bool {
        match java_in(files, file) {
            Setup::Java {
                build, launcher, ..
            } => {
                assert!(!(launcher && build.is_some()));
                launcher
            }
            other => panic!("a Java setup, not {other:?}"),
        }
    }

    #[test]
    fn what_no_build_tool_runs_is_run_by_vireo() {
        const TOOL: &str = "C:/p/src/Tool.kt";
        // Kotlin that no build file knows.
        assert!(runs_itself(&[(TOOL, "fun main() {}")], TOOL));
        // Java that none knows is run from its source.
        assert!(!runs_itself(&[(APP, APP_TEXT)], APP));
        // A Gradle project whose build file does not name the class.
        let files = [
            (APP, APP_TEXT),
            ("C:/p/build.gradle", "plugins { id 'java' }"),
        ];
        assert!(runs_itself(&files, APP));
        // A Maven project that stands alone is run by Maven, and one built with its siblings by
        // Vireo, which builds them as well.
        let alone = [(APP, APP_TEXT), ("C:/p/app/pom.xml", "")];
        assert!(!runs_itself(&alone, APP));
        let parts = [
            (APP, APP_TEXT),
            ("C:/p/app/pom.xml", ""),
            ("C:/p/pom.xml", "<modules><module>app</module></modules>"),
        ];
        assert!(runs_itself(&parts, APP));
    }

    #[test]
    fn languages_without_rules_say_so() {
        let resolved = resolve("Lua", Path::new("a.lua"), Path::new("."), None);

        assert!(resolved.setup.is_err());
        assert!(resolved.targets.is_none());
    }

    #[test]
    fn paths_are_compared_by_folders_not_by_text() {
        assert_eq!(below("C:/p/src/a.rs", "C:/p"), Some("src/a.rs"));
        assert_eq!(below("C:/pp/src/a.rs", "C:/p"), None);
        assert_eq!(slashed(Path::new(r"\\?\C:\p\a.rs")), "C:/p/a.rs");
    }
}
