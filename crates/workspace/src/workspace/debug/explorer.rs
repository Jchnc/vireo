//! Debugging the tests that the Test Explorer lists: which debug adapter follows the tests of
//! each tool, and how the command that runs them becomes what the debugger starts.
//!
//! The explorer's own command for a selection is the starting point, so the debugger runs what
//! the explorer would, with the same names and filters: only the program that starts it changes,
//! from the tool's launcher in a terminal to the script or module that a debug adapter can start.

use std::path::Path;

use serde_json::json;
use vireo_dap::{AdapterKind, LaunchConfig};
use vireo_editor_view::{Runnable, RunnableKind};

use super::go as debug_go;
use super::jvm::{Jvm, Target};
use super::launch::{Cargo, Launch};
use crate::debug::cargo_build::Build;
use crate::tasks::runnable::{JsRunner, Select, Setup, task_for};
use crate::testing::model::TestCase;
use crate::testing::runner::{self, Debugger, Selection, TestRunner};
use crate::testing::{go, js};

/// What debugs `cases`, which are all of one tool and project, as `runner` runs them: `whole`
/// when they are the tests of units that are run whole, and `everything` when they are all of
/// the tool's tests. `root` is the folder the tests were listed for.
pub(in crate::workspace) fn launch_for_cases(
    runner: &dyn TestRunner,
    root: &Path,
    cases: &[TestCase],
    whole: bool,
    everything: bool,
) -> Result<Launch, String> {
    let Some(debugger) = runner.debugger() else {
        return Err(format!("{} tests cannot be debugged.", runner.label()));
    };
    if !debugger.follows(cases) {
        return Err(debugger.one_at_a_time().to_owned());
    }
    let first = &cases[0];
    let dir = if first.project.is_empty() {
        root.to_path_buf()
    } else {
        root.join(&first.project)
    };
    let task = runner.command(
        &dir,
        &Selection {
            cases: cases.iter().collect(),
            whole,
            everything,
        },
    );
    let name = match cases {
        [only] => only.name.clone(),
        many => format!("{} tests", many.len()),
    };
    let name = format!("Debug {name}");
    match debugger {
        Debugger::Jvm => Ok(Launch::Jvm(Box::new(Jvm {
            name,
            target: Target::Tests { task, dir },
        }))),
        Debugger::Cargo => cargo(name, first, &task.args, &dir, root),
        Debugger::Delve => Ok(delve(name, cases, whole, &dir)),
        Debugger::PythonModule(module) => Ok(python(name, module, &task.args, &dir)),
        Debugger::NodePackage {
            package,
            bin,
            in_process,
        } => node(name, (package, bin, in_process), &task.args, &dir),
    }
}

/// The test executable of the crate `first` is in, which is built and started by the debugger,
/// with what the explorer passes the executable after the `--` of its command, and the output
/// of the tests kept.
fn cargo(
    name: String,
    first: &TestCase,
    command: &[String],
    dir: &Path,
    root: &Path,
) -> Result<Launch, String> {
    let file = runner::crate_of(first)
        .ok_or_else(|| "The crate of this test is not known.".to_owned())?
        .to_owned();
    let mut args: Vec<String> = command
        .iter()
        .skip_while(|arg| *arg != "--")
        .skip(1)
        .cloned()
        .collect();
    args.push("--nocapture".to_owned());
    Ok(Launch::Cargo(Box::new(Cargo {
        build: Build {
            package: first.unit.clone(),
            select: Select::Crate(file),
            tests: true,
        },
        name,
        args,
        dir: (dir != root).then(|| dir.to_path_buf()),
    })))
}

/// The tests of one Go package, which Delve builds and runs in the package's folder: all of them
/// when `whole`, or those the explorer names, as the exact names `go test -run` is told.
fn delve(name: String, cases: &[TestCase], whole: bool, dir: &Path) -> Launch {
    let folder = go::package_folder(dir, &cases[0].unit);
    let names: Vec<&str> = cases
        .iter()
        .filter_map(|case| case.filter.rsplit_once("::").map(|(_, name)| name))
        .collect();
    let pattern = (!whole && !names.is_empty()).then(|| debug_go::exact(&names));
    Launch::Config(Box::new(debug_go::tests(name, &folder, pattern.as_deref())))
}

/// `python -m <module>` with the explorer's arguments, under debugpy.
pub(super) fn python(name: String, module: &str, command: &[String], dir: &Path) -> Launch {
    // The unittest command is the interpreter's, and says the module itself.
    let args = match command {
        [flag, named, rest @ ..] if flag == "-m" && named == module => rest.to_vec(),
        all => all.to_vec(),
    };
    let mut config = LaunchConfig {
        name,
        adapter: Some(AdapterKind::DebugPy.id().to_owned()),
        args,
        cwd: Some(dir.display().to_string()),
        ..LaunchConfig::default()
    };
    config.extra.insert("module".to_owned(), json!(module));
    Launch::Config(Box::new(config))
}

/// The script of a Node package of the project, which `tool` says by the package, the program
/// and the arguments that keep the tests in the process of the debugger, with `command` the
/// arguments of the tool, under js-debug.
pub(super) fn node(
    name: String,
    tool: (&str, &str, &[&str]),
    command: &[String],
    dir: &Path,
) -> Result<Launch, String> {
    let (package, bin, in_process) = tool;
    let script = js::package_script(dir, package, bin).map_err(|error| error.to_string())?;
    let mut args = command.to_vec();
    args.extend(in_process.iter().map(|arg| (*arg).to_owned()));
    let mut config = LaunchConfig {
        name,
        adapter: Some(AdapterKind::JsDebug.id().to_owned()),
        program: Some(script.display().to_string()),
        args,
        cwd: Some(dir.display().to_string()),
        ..LaunchConfig::default()
    };
    // The tools report on the streams of the process, which js-debug leaves out unless it is
    // told to read them: it reads what `console` prints otherwise.
    config
        .extra
        .insert("outputCapture".to_owned(), json!("std"));
    Ok(Launch::Config(Box::new(config)))
}

/// A test of a Python file that a run button stands for, by pytest, which names it by the file
/// and the classes and functions it is in.
pub(super) fn python_test(runnable: &Runnable, file: &str, name: &str, root: &Path) -> Launch {
    let id = std::iter::once(file)
        .chain(runnable.path.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join("::");
    let args = ["-v", "-s", &id].map(str::to_owned);
    let what = runnable.path.join("::");
    python(format!("{what} ({name})"), "pytest", &args, root)
}

/// What a run button of a JavaScript or TypeScript file debugs: the program is the file, and a
/// test is run by the tool of the project, when one of the adapter's tools is.
pub(super) fn javascript(runnable: &Runnable, setup: &Setup, name: &str) -> Result<Launch, String> {
    let Setup::JavaScript { runner, cwd, file } = setup else {
        return Err("This is not a JavaScript file.".to_owned());
    };
    if runnable.kind == RunnableKind::Main {
        return Ok(Launch::Config(Box::new(LaunchConfig {
            name: name.to_owned(),
            adapter: Some(AdapterKind::JsDebug.id().to_owned()),
            program: Some(cwd.join(file).display().to_string()),
            cwd: Some(cwd.display().to_string()),
            ..LaunchConfig::default()
        })));
    }
    let id = match runner {
        Some(JsRunner::Vitest) => "vitest",
        Some(JsRunner::Jest) => "jest",
        Some(JsRunner::Mocha) => "mocha",
        _ => return Err("Only Vitest, Jest and Mocha tests are debugged.".to_owned()),
    };
    let Some(Debugger::NodePackage {
        package,
        bin,
        in_process,
    }) = runner::by_id(id).and_then(TestRunner::debugger)
    else {
        return Err(format!("{id} tests cannot be debugged."));
    };
    // The command is `npx <tool> ...`: the arguments are those of the tool.
    let task = task_for(runnable, setup, name)?;
    let args: Vec<String> = task.args.iter().skip(1).cloned().collect();
    let what = runnable.path.join("::");
    node(
        format!("{what} ({name})"),
        (package, bin, in_process),
        &args,
        cwd,
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::testing::model::{Group, GroupKind};

    fn case(runner: &'static str, unit: &str, file: &str, filter: &str) -> TestCase {
        TestCase {
            runner,
            groups: vec![
                Group::new(GroupKind::Package, unit),
                Group::new(GroupKind::File, file),
            ],
            name: filter.rsplit("::").next().unwrap_or(filter).to_owned(),
            project: String::new(),
            unit: unit.to_owned(),
            scope: None,
            filter: filter.to_owned(),
            location: None,
        }
    }

    fn launch(runner: &str, root: &Path, cases: &[TestCase]) -> Result<Launch, String> {
        let runner = runner::by_id(runner).expect("a runner");
        launch_for_cases(runner, root, cases, false, false)
    }

    fn config(launch: Result<Launch, String>) -> LaunchConfig {
        match launch {
            Ok(Launch::Config(config)) => *config,
            _ => panic!("a configuration"),
        }
    }

    #[test]
    fn pytest_runs_as_a_module_with_the_ids_of_the_tests_chosen() {
        let cases = [
            case(
                "pytest",
                "pytest",
                "tests/test_a.py",
                "tests/test_a.py::test_one",
            ),
            case(
                "pytest",
                "pytest",
                "tests/test_a.py",
                "tests/test_a.py::test_two",
            ),
        ];

        let config = config(launch("pytest", Path::new("/p"), &cases));

        assert_eq!(config.name, "Debug 2 tests");
        assert_eq!(config.adapter.as_deref(), Some("debugpy"));
        assert_eq!(config.extra["module"], "pytest");
        assert!(
            config
                .args
                .contains(&"tests/test_a.py::test_one".to_owned())
        );
        assert!(
            config
                .args
                .contains(&"tests/test_a.py::test_two".to_owned())
        );
        assert_eq!(config.cwd.as_deref(), Some("/p"));
        // What is not a program of a file has none to name.
        assert!(config.program.is_none());
    }

    #[test]
    fn unittest_is_told_by_its_module_and_not_by_the_interpreter_that_runs_it() {
        let cases = [case(
            "unittest",
            "unittest",
            "tests/math.py",
            "tests.math.Math.test_adds",
        )];

        let config = config(launch("unittest", Path::new("/p"), &cases));

        assert_eq!(config.extra["module"], "unittest");
        assert_eq!(config.args, ["-v", "tests.math.Math.test_adds"]);
    }

    #[test]
    fn rust_tests_run_by_the_executable_of_their_crate_with_the_names_the_explorer_gives() {
        let cases = [
            case("cargo", "demo", "src/lib.rs", "util::tests::adds"),
            case("cargo", "demo", "src/lib.rs", "util::tests::subtracts"),
        ];

        let Ok(Launch::Cargo(cargo)) = launch("cargo", Path::new("/p"), &cases) else {
            panic!("a cargo launch");
        };

        assert!(cargo.build.tests);
        assert_eq!(cargo.build.package, "demo");
        assert_eq!(cargo.build.select, Select::Crate("src/lib.rs".to_owned()));
        assert_eq!(
            cargo.args,
            [
                "--exact",
                "util::tests::adds",
                "util::tests::subtracts",
                "--nocapture"
            ]
        );
        assert_eq!(cargo.dir, None);
        // A project below the folder that is open is built where it is.
        let mut below = cases.to_vec();
        for case in &mut below {
            case.project = "tools/demo".to_owned();
        }
        let Ok(Launch::Cargo(cargo)) = launch("cargo", Path::new("/p"), &below) else {
            panic!("a cargo launch");
        };
        assert_eq!(cargo.dir, Some(PathBuf::from("/p/tools/demo")));
    }

    #[test]
    fn the_tests_of_two_executables_are_not_one_session() {
        let cases = [
            case("cargo", "demo", "src/lib.rs", "a"),
            case("cargo", "demo", "tests/api.rs", "b"),
        ];

        let error = launch("cargo", Path::new("/p"), &cases)
            .err()
            .expect("an error");

        assert!(error.contains("one test executable"), "{error}");
        // The tests of a tool no adapter follows have no session at all.
        let dotnet = [case("dotnet", "demo", "ATests.cs", "ATests.Adds")];
        assert!(launch("dotnet", Path::new("/p"), &dotnet).is_err());
    }

    #[test]
    fn go_tests_run_by_delve_in_the_folder_of_their_package_with_their_exact_names() {
        let cases = [
            case(
                "go",
                "example.com/demo/math",
                "math_test.go",
                "example.com/demo/math::TestAdd",
            ),
            case(
                "go",
                "example.com/demo/math",
                "math_test.go",
                "example.com/demo/math::TestSub",
            ),
        ];
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::write(folder.path().join("go.mod"), "module example.com/demo\n").expect("go.mod");

        let config = config(launch("go", folder.path(), &cases));

        assert_eq!(config.adapter.as_deref(), Some("delve"));
        assert_eq!(config.extra["mode"], "test");
        assert_eq!(config.name, "Debug 2 tests");
        assert_eq!(
            Path::new(config.program.as_deref().unwrap_or_default()),
            folder.path().join("math")
        );
        assert_eq!(config.args[2..], ["-test.run", "^(TestAdd|TestSub)$"]);
        // The tests of two packages are two sessions.
        let mut two = cases.to_vec();
        two[1].unit = "example.com/demo/other".to_owned();
        let error = launch("go", folder.path(), &two).err().expect("an error");
        assert!(error.contains("one Go package"), "{error}");
        // A whole package runs every test of it.
        let runner = runner::by_id("go").expect("a runner");
        let Ok(Launch::Config(all)) = launch_for_cases(runner, folder.path(), &cases, true, false)
        else {
            panic!("a configuration");
        };
        assert_eq!(all.args, ["-test.v", "-test.timeout=0"]);
    }

    #[test]
    fn a_node_tool_runs_by_the_script_of_its_package_with_what_keeps_the_tests_in_process() {
        let dir = tempfile::tempdir().expect("a folder");
        let package = dir.path().join("node_modules/vitest");
        std::fs::create_dir_all(&package).expect("folders");
        std::fs::write(
            package.join("package.json"),
            r#"{"bin": {"vitest": "./vitest.mjs"}}"#,
        )
        .expect("a package");
        std::fs::write(package.join("vitest.mjs"), "").expect("the script");
        let cases = [case(
            "vitest",
            "src/math.test.ts",
            "src/math.test.ts",
            "adds",
        )];

        let config = config(launch("vitest", dir.path(), &cases));

        assert_eq!(config.adapter.as_deref(), Some("js-debug"));
        assert!(
            config
                .program
                .as_deref()
                .is_some_and(|program| program.replace('\\', "/").ends_with("vitest/vitest.mjs"))
        );
        assert_eq!(config.args[0], "run");
        assert_eq!(config.extra["outputCapture"], "std");
        assert!(
            config
                .args
                .iter()
                .any(|arg| arg.starts_with("--testTimeout="))
        );
        assert!(config.args.contains(&"--no-file-parallelism".to_owned()));
        assert!(config.args.contains(&"src/math.test.ts".to_owned()));
        // A tool that is not installed says how to get it.
        let error = launch(
            "jest",
            dir.path(),
            &[case("jest", "a.test.js", "a.test.js", "x")],
        )
        .err()
        .expect("an error");
        assert!(error.contains("jest is not installed"), "{error}");
    }

    #[test]
    fn junit_tests_are_run_by_the_build_tool_that_the_debugger_joins() {
        let cases = [case(
            "java",
            "app",
            "src/test/java/AppTest.java",
            "AppTest#adds",
        )];

        let launch = launch("java", Path::new("/p"), &cases);

        assert!(
            matches!(&launch, Ok(Launch::Jvm(jvm)) if matches!(jvm.target, Target::Tests { .. }))
        );
    }
}
