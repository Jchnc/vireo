//! `cargo test`: the Rust tests of a Cargo project.
//!
//! Tests are listed by building the test binaries (`cargo test --no-run`)
//! and asking each for its tests (`--list --format terse`), so each test is
//! known with the binary and package it belongs to. They run with
//! `cargo test`, and the output is read in libtest's human format, which
//! stable toolchains print: the `test name ... ok` lines, and the
//! `---- name stdout ----` sections that tell why a test failed.

mod list;
mod output;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use super::exec::capture;
use super::locate::Finder;
use super::model::{Group, GroupKind, TestCase};
use super::runner::{Debugger, Error, OutputParser, Selection, TestRunner};
use crate::tasks::detect::{CrateTarget, read_targets};
use crate::tasks::{MatcherKind, Source, Task};

pub(crate) use output::Libtest;

/// The id of the tool.
const ID: &str = "cargo";

/// The longest the test names of a command may be together, which keeps the
/// command line under what the shells and the system accept. A selection
/// with more names runs the packages whole instead.
const NAMES_BUDGET: usize = 16_000;

/// What a person is told when Cargo is not there.
const INSTALL: &str = "Cargo was not found on the PATH.\nInstall Rust from https://rustup.rs.";

/// The Rust tests of a Cargo project.
pub(crate) struct CargoTest;

impl TestRunner for CargoTest {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> &'static str {
        "cargo test"
    }

    fn icon(&self) -> &'static str {
        "Cargo.toml"
    }

    fn detects(&self, root: &Path) -> bool {
        root.join("Cargo.toml").is_file()
    }

    fn discover(&self, root: &Path, stop: &AtomicBool) -> Result<Vec<TestCase>, Error> {
        let targets = read_targets(root);
        if targets.is_empty() {
            return Err("Cargo could not read this project.".to_owned().into());
        }
        let build = capture(
            "cargo",
            &[
                "test",
                "--workspace",
                "--no-run",
                "--message-format=json",
                "--color=never",
            ],
            root,
            stop,
        )
        .map_err(|error| error.hinting(INSTALL))?;
        if !build.success {
            return Err(format!("The tests did not build.\n{}", build.stderr).into());
        }
        let mut finder = Finder::new();
        let mut cases = Vec::new();
        for binary in list::binaries(&build.stdout) {
            if stop.load(Ordering::Relaxed) {
                return Err("Stopped".to_owned().into());
            }
            let Some(target) = targets
                .iter()
                .find(|target| same_file(&target.root_file, &binary.src_path))
            else {
                continue;
            };
            let Some(exe) = binary.exe.to_str() else {
                continue;
            };
            let listed = capture(exe, &["--list", "--format", "terse"], root, stop)?;
            let names = list::terse(&listed.stdout);
            cases.extend(cases_of(&binary, target, &names, &mut finder));
        }
        Ok(cases)
    }

    fn command(&self, _: &Path, selection: &Selection<'_>) -> Task {
        let mut args = vec!["test".to_owned()];
        if selection.everything {
            args.push("--workspace".to_owned());
        } else {
            let mut packages: Vec<&str> = selection
                .cases
                .iter()
                .map(|case| case.unit.as_str())
                .collect();
            packages.sort_unstable();
            packages.dedup();
            for package in packages {
                args.extend(["-p".to_owned(), package.to_owned()]);
            }
        }
        args.push("--no-fail-fast".to_owned());
        if !selection.whole {
            let mut names: Vec<&str> = selection
                .cases
                .iter()
                .map(|case| case.filter.as_str())
                .collect();
            names.sort_unstable();
            names.dedup();
            if names.iter().map(|name| name.len() + 1).sum::<usize>() <= NAMES_BUDGET {
                args.extend(["--".to_owned(), "--exact".to_owned()]);
                args.extend(names.into_iter().map(str::to_owned));
            }
        }
        Task {
            source: Source::Test,
            name: self.label().to_owned(),
            command: "cargo".to_owned(),
            args,
            cwd: None,
            env: Vec::new(),
            group: None,
            default: false,
            matcher: MatcherKind::Rustc,
            scope: None,
        }
    }

    fn parser(&self, _: &Path) -> Box<dyn OutputParser> {
        Box::new(Libtest::default())
    }

    fn debugger(&self) -> Option<Debugger> {
        Some(Debugger::Cargo)
    }
}

/// Whether two paths name the same file, whatever their separators and case.
fn same_file(a: &str, b: &Path) -> bool {
    let normal = |path: &str| path.replace('\\', "/").to_lowercase();
    normal(a) == normal(&b.to_string_lossy())
}

/// The cases of a test binary, which lists `names`.
fn cases_of(
    binary: &list::Binary,
    target: &CrateTarget,
    names: &[String],
    finder: &mut Finder,
) -> Vec<TestCase> {
    let root_file = PathBuf::from(&target.root_file);
    let package_dir = package_dir(&root_file);
    let file_label = package_dir
        .as_ref()
        .and_then(|dir| root_file.strip_prefix(dir).ok())
        .unwrap_or(&root_file)
        .to_string_lossy()
        .replace('\\', "/");
    let scope = binary
        .exe
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned());
    names
        .iter()
        .map(|name| {
            let parts: Vec<&str> = name.split("::").collect();
            let (leaf, modules) = parts
                .split_last()
                .map_or((name.as_str(), &[][..]), |(leaf, modules)| (*leaf, modules));
            let mut groups = vec![
                Group::new(GroupKind::Package, &target.package),
                Group::new(GroupKind::File, &file_label),
            ];
            groups.extend(
                modules
                    .iter()
                    .map(|module| Group::new(GroupKind::Module, *module)),
            );
            let (file, inside) = module_file(&root_file, modules, Path::is_file);
            let path: Vec<String> = modules[inside..]
                .iter()
                .chain(std::iter::once(&leaf))
                .map(|part| (*part).to_owned())
                .collect();
            TestCase {
                runner: ID,
                groups,
                name: leaf.to_owned(),
                project: String::new(),
                unit: target.package.clone(),
                scope: scope.clone(),
                filter: name.clone(),
                location: finder.find("Rust", &file, &path),
            }
        })
        .collect()
}

/// The folder of the package whose crate starts in `root_file`: the closest
/// one around it that has a `Cargo.toml`.
fn package_dir(root_file: &Path) -> Option<PathBuf> {
    root_file
        .ancestors()
        .skip(1)
        .find(|dir| dir.join("Cargo.toml").is_file())
        .map(Path::to_path_buf)
}

/// The file the module path `modules` of a crate that starts in `root_file`
/// leads to, and how many of the modules the file names account for. The
/// rest are modules written inline in that file. `is_file` says whether a
/// path is a file.
fn module_file(
    root_file: &Path,
    modules: &[&str],
    is_file: impl Fn(&Path) -> bool,
) -> (PathBuf, usize) {
    let mut file = root_file.to_path_buf();
    // Where the modules declared in `file` look for their files.
    let mut dir = root_file
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    for (index, module) in modules.iter().enumerate() {
        let flat = dir.join(format!("{module}.rs"));
        let nested = dir.join(module).join("mod.rs");
        if is_file(&flat) {
            file = flat;
        } else if is_file(&nested) {
            file = nested;
        } else {
            return (file, index);
        }
        dir = dir.join(module);
    }
    (file, modules.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection<'a>(cases: &[&'a TestCase], whole: bool, everything: bool) -> Selection<'a> {
        Selection {
            cases: cases.to_vec(),
            whole,
            everything,
        }
    }

    fn case(unit: &str, filter: &str) -> TestCase {
        TestCase {
            runner: ID,
            groups: Vec::new(),
            name: filter.to_owned(),
            project: String::new(),
            unit: unit.to_owned(),
            scope: None,
            filter: filter.to_owned(),
            location: None,
        }
    }

    #[test]
    fn modules_lead_to_files_until_one_is_inline() {
        let files = ["/p/src/lib.rs", "/p/src/util.rs", "/p/src/util/text/mod.rs"];
        let is_file = |path: &Path| files.iter().any(|file| Path::new(file) == path);
        let root = Path::new("/p/src/lib.rs");

        let (file, used) = module_file(root, &["util", "text", "tests"], is_file);

        assert_eq!(file, Path::new("/p/src/util/text/mod.rs"));
        assert_eq!(used, 2);
        let (file, used) = module_file(root, &["tests"], is_file);
        assert_eq!(file, root);
        assert_eq!(used, 0);
        let (file, used) = module_file(root, &[], is_file);
        assert_eq!((file.as_path(), used), (root, 0));
    }

    #[test]
    fn a_command_runs_the_packages_of_the_selection_by_exact_name() {
        let (a, b, c) = (
            case("core", "t::a"),
            case("app", "t::b"),
            case("core", "t::c"),
        );
        let runner = CargoTest;

        let task = runner.command(Path::new("."), &selection(&[&a, &b, &c], false, false));

        assert_eq!(
            task.args,
            [
                "test",
                "-p",
                "app",
                "-p",
                "core",
                "--no-fail-fast",
                "--",
                "--exact",
                "t::a",
                "t::b",
                "t::c"
            ]
        );
        assert_eq!(task.matcher, MatcherKind::Rustc);
        assert_eq!(task.key(), "tests:cargo test");
    }

    #[test]
    fn a_whole_selection_has_no_names_and_everything_is_the_workspace() {
        let a = case("core", "t::a");
        let runner = CargoTest;

        let whole = runner.command(Path::new("."), &selection(&[&a], true, false));
        let all = runner.command(Path::new("."), &selection(&[&a], true, true));

        assert_eq!(whole.args, ["test", "-p", "core", "--no-fail-fast"]);
        assert_eq!(all.args, ["test", "--workspace", "--no-fail-fast"]);
    }

    #[test]
    fn too_many_names_run_the_packages_whole() {
        let cases: Vec<TestCase> = (0..2000)
            .map(|n| case("core", &format!("module::tests::a_rather_long_name_{n}")))
            .collect();
        let refs: Vec<&TestCase> = cases.iter().collect();

        let task = CargoTest.command(Path::new("."), &selection(&refs, false, false));

        assert_eq!(task.args, ["test", "-p", "core", "--no-fail-fast"]);
    }

    #[test]
    #[ignore = "builds a Cargo project, which takes a few seconds"]
    fn a_real_project_is_listed_with_where_its_tests_are() {
        let dir = tempfile::tempdir().expect("a folder");
        let write = |path: &str, text: &str| {
            let file = dir.path().join(path);
            std::fs::create_dir_all(file.parent().expect("a parent")).expect("a folder");
            std::fs::write(file, text).expect("written");
        };
        write(
            "Cargo.toml",
            "[package]
name = \"demo\"
version = \"0.1.0\"
edition = \"2021\"
",
        );
        write(
            "src/lib.rs",
            "pub mod util;
#[cfg(test)]
mod tests {
    #[test]
    fn adds() {}
    mod edge {
        #[test]
        fn zero() {}
    }
}
",
        );
        write(
            "src/util.rs",
            "#[cfg(test)]
mod tests {
    #[test]
    fn helps() {}
}
",
        );
        write(
            "tests/api.rs",
            "#[test]
fn works() {}
",
        );

        let cases = CargoTest
            .discover(dir.path(), &AtomicBool::new(false))
            .expect("the tests are listed");

        let found: Vec<(String, Vec<&str>, Option<usize>)> = cases
            .iter()
            .map(|case| {
                (
                    case.filter.clone(),
                    case.groups
                        .iter()
                        .map(|group| group.label.as_str())
                        .collect(),
                    case.location.as_ref().map(|place| place.line),
                )
            })
            .collect();
        let has = |filter: &str, groups: &[&str], line: usize| {
            found
                .iter()
                .any(|(f, g, l)| f == filter && g == groups && *l == Some(line))
        };
        assert_eq!(cases.len(), 4, "{found:?}");
        assert!(
            has("tests::adds", &["demo", "src/lib.rs", "tests"], 4),
            "{found:?}"
        );
        assert!(
            has(
                "tests::edge::zero",
                &["demo", "src/lib.rs", "tests", "edge"],
                7
            ),
            "{found:?}"
        );
        assert!(
            has(
                "util::tests::helps",
                &["demo", "src/lib.rs", "util", "tests"],
                3
            ),
            "{found:?}"
        );
        assert!(has("works", &["demo", "tests/api.rs"], 1), "{found:?}");
    }
}
