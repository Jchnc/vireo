//! Debugging Go with Delve: the programs of a module that F5 offers, and what a run button or the
//! Test Explorer starts for a program or for tests.
//!
//! Delve builds the package itself, so a launch is a configuration for the adapter: the folder
//! of the package as `program`, and for tests the flags that the test binary reads.

use std::path::Path;

use serde_json::json;
use vireo_dap::{AdapterKind, LaunchConfig};

use super::launch::Launch;
use crate::testing::walk;

/// The most a source file is read for, to tell whether it starts a program.
const READ_LIMIT: u64 = 256 * 1024;

/// What the test binary is told so that the tests wait at a breakpoint as long as they are
/// looked at (Go stops a test run after ten minutes), and print what `go test -v` does.
const TEST_FLAGS: [&str; 2] = ["-test.v", "-test.timeout=0"];

/// The programs of the Go module at `root`, one for each package that has a `main` function.
/// Reads the sources, so it belongs in the background.
pub(super) fn programs_of(root: &Path) -> Vec<Launch> {
    if !(root.join("go.mod").is_file() || root.join("go.work").is_file()) {
        return Vec::new();
    }
    let mut folders: Vec<_> = walk::files(root, |path| {
        walk::extension(path) == "go" && !is_test_file(path)
    })
    .into_iter()
    .filter(|file| starts_a_program(file))
    .filter_map(|file| file.parent().map(Path::to_path_buf))
    .collect();
    folders.sort();
    folders.dedup();
    folders
        .into_iter()
        .map(|folder| {
            let relative = walk::relative(root, &folder);
            let label = if relative.is_empty() {
                root.file_name().map_or_else(
                    || "module".to_owned(),
                    |name| name.to_string_lossy().into_owned(),
                )
            } else {
                relative
            };
            Launch::Go(Box::new(program(format!("Debug {label}"), &folder)))
        })
        .collect()
}

/// The program of the package in `folder`, which Delve builds and runs.
pub(super) fn program(name: String, folder: &Path) -> LaunchConfig {
    LaunchConfig {
        name,
        adapter: Some(AdapterKind::Delve.id().to_owned()),
        program: Some(folder.display().to_string()),
        ..LaunchConfig::default()
    }
}

/// The tests of the package in `folder`: those whose names match `pattern`, a regular
/// expression as `go test -run` reads it, or all of them. They run in the folder, as `go test`
/// runs them.
pub(super) fn tests(name: String, folder: &Path, pattern: Option<&str>) -> LaunchConfig {
    let mut args: Vec<String> = TEST_FLAGS.map(str::to_owned).to_vec();
    if let Some(pattern) = pattern {
        args.extend(["-test.run".to_owned(), pattern.to_owned()]);
    }
    let mut config = program(name, folder);
    config.args = args;
    config.cwd = Some(folder.display().to_string());
    config.extra.insert("mode".to_owned(), json!("test"));
    config
}

/// The expression `go test -run` matches exactly the tests called `names`.
pub(super) fn exact(names: &[&str]) -> String {
    format!("^({})$", names.join("|"))
}

/// Whether `path` holds tests, which no program is made of.
fn is_test_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with("_test.go"))
}

/// Whether the Go file starts a program: it is in package `main` and declares `func main()`.
fn starts_a_program(file: &Path) -> bool {
    use std::io::Read as _;

    let mut text = String::new();
    let read = std::fs::File::open(file)
        .and_then(|file| file.take(READ_LIMIT).read_to_string(&mut text))
        .is_ok();
    read && declares_main(&text)
}

/// Whether the source `text` is of package `main` and has the function `main`.
fn declares_main(text: &str) -> bool {
    let in_main = text
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("package "))
        .is_some_and(|line| line.split_whitespace().nth(1) == Some("main"));
    in_main
        && text
            .lines()
            .any(|line| line.starts_with("func main()") || line.starts_with("func main ()"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, path: &str, text: &str) {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().expect("a parent")).expect("folders");
        std::fs::write(file, text).expect("a file");
    }

    #[test]
    fn a_main_function_of_package_main_starts_a_program() {
        assert!(declares_main(
            "// Serve.\npackage main\n\nfunc main() {\n}\n"
        ));
        assert!(declares_main("package  main // the tool\nfunc main () {}"));
        assert!(!declares_main("package util\n\nfunc main() {}\n"));
        assert!(!declares_main(
            "package main\n\nfunc Main() {}\nfunc (s *S) main() {}\n"
        ));
    }

    #[test]
    fn the_packages_with_a_main_function_are_offered_as_programs() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "go.mod", "module example.com/demo\n\ngo 1.21\n");
        write(root, "main.go", "package main\n\nfunc main() {}\n");
        write(root, "cmd/tool/main.go", "package main\n\nfunc main() {}\n");
        write(
            root,
            "cmd/tool/main_test.go",
            "package main\n\nfunc main() {}\n",
        );
        write(root, "internal/util/util.go", "package util\n");
        write(
            root,
            "vendor/dep/main.go",
            "package main\n\nfunc main() {}\n",
        );

        let names: Vec<String> = programs_of(root).iter().map(Launch::name).collect();

        let root_name = root
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            names,
            [format!("Debug {root_name}"), "Debug cmd/tool".to_owned()]
        );
        // A folder that is no module has none.
        std::fs::remove_file(root.join("go.mod")).expect("removed");
        assert!(programs_of(root).is_empty());
    }

    #[test]
    fn tests_run_in_their_folder_with_what_keeps_them_waiting_at_a_breakpoint() {
        let config = tests(
            "Debug TestAdd".to_owned(),
            Path::new("/p/math"),
            Some(&exact(&["TestAdd", "TestSub"])),
        );

        assert_eq!(config.adapter.as_deref(), Some("delve"));
        assert_eq!(config.extra["mode"], "test");
        assert_eq!(config.program.as_deref(), Some("/p/math"));
        assert_eq!(config.cwd.as_deref(), Some("/p/math"));
        assert_eq!(
            config.args,
            [
                "-test.v",
                "-test.timeout=0",
                "-test.run",
                "^(TestAdd|TestSub)$"
            ]
        );
        // Every test of the package takes no filter.
        assert_eq!(
            tests(String::new(), Path::new("/p"), None).args,
            ["-test.v", "-test.timeout=0"]
        );
    }
}
