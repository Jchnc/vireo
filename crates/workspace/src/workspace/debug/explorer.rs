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

/// One debug session of a run of tests, and which of the explorer's tests it runs.
pub(in crate::workspace) struct TestSession {
    pub launch: Launch,
    /// The positions of its tests in the explorer's suite.
    pub indices: Vec<usize>,
    /// The line to read as the end of what the program prints, when the tool's own output has
    /// one that the debugger does not run: see [`Debugger::closing_line`].
    pub closing: Option<String>,
}

/// What debugs `cases`, which are all of one tool and project, and sit at `indices` of the
/// explorer's suite: a session for each executable that runs some of them, such as the library
/// and the integration tests of a Rust crate, in the order of the first test of each.
pub(in crate::workspace) fn sessions_for_cases(
    runner: &dyn TestRunner,
    root: &Path,
    tests: (&[TestCase], &[usize]),
    whole: bool,
    everything: bool,
) -> Result<Vec<TestSession>, String> {
    let (cases, indices) = tests;
    let Some(debugger) = runner.debugger() else {
        return Err(format!("{} tests cannot be debugged.", runner.label()));
    };
    if !Debugger::follows(cases) {
        return Err("Debug the tests of one tool and project at a time.".to_owned());
    }
    let mut groups: Vec<(Vec<TestCase>, Vec<usize>)> = Vec::new();
    for (case, index) in cases.iter().zip(indices) {
        match groups
            .iter_mut()
            .find(|(group, _)| debugger.shares_session(&group[0], case))
        {
            Some((group, positions)) => {
                group.push(case.clone());
                positions.push(*index);
            }
            None => groups.push((vec![case.clone()], vec![*index])),
        }
    }
    groups
        .into_iter()
        .map(|(group, indices)| {
            launch_for_cases(runner, root, &group, whole, everything).map(|launch| TestSession {
                launch,
                indices,
                closing: debugger.closing_line(&group[0]),
            })
        })
        .collect()
}

/// What debugs `cases`, which are all of one tool and project and are run by one session, as
/// `runner` runs them: `whole` when they are the tests of units that are run whole, and
/// `everything` when they are all of the tool's tests. `root` is the folder the tests were
/// listed for.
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
    if !Debugger::follows(cases) {
        return Err("Debug the tests of one tool and project at a time.".to_owned());
    }
    let first = &cases[0];
    if !cases
        .iter()
        .all(|case| debugger.shares_session(first, case))
    {
        return Err("These tests are not run by one debug session.".to_owned());
    }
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
        tool => javascript_tests(tool, name, &task.args, &dir),
    }
}

/// The tests of a tool that runs on a JavaScript runtime, which js-debug follows, run as the
/// tool's command `args` say, in the folder `dir`.
fn javascript_tests(
    debugger: Debugger,
    name: String,
    args: &[String],
    dir: &Path,
) -> Result<Launch, String> {
    match debugger {
        Debugger::NodePackage {
            package,
            bin,
            in_process,
        } => node(name, (package, bin, in_process), args, dir),
        Debugger::NodeTest => Ok(node_test(name, args, dir)),
        Debugger::Deno => Ok(deno_test(name, args, dir)),
        _ => Err("These tests are not run by a JavaScript runtime.".to_owned()),
    }
}

/// `node --test` with the files and the name filter that the explorer's command has, under
/// js-debug. The tests print what the spec reporter of Node does, which is what the debug
/// console shows, and the reports the explorer reads from files are not written. Node starts a
/// process for each file, which js-debug follows as it does the workers of other tools.
fn node_test(name: String, command: &[String], dir: &Path) -> Launch {
    let mut args = vec!["--test".to_owned(), "--test-reporter=spec".to_owned()];
    args.extend(
        command
            .iter()
            .filter(|arg| *arg != "--test" && !arg.starts_with("--test-reporter"))
            .cloned(),
    );
    runtime_launch(name, &args, dir, None)
}

/// `deno test` with the files and the name filter that the explorer's command has, under js-debug
/// through the inspector of Deno, and with the permissions a debugger cannot be asked for.
fn deno_test(name: String, command: &[String], dir: &Path) -> Launch {
    let mut args = vec!["test".to_owned(), "--allow-all".to_owned()];
    args.extend(
        command
            .iter()
            .skip_while(|arg| *arg == "test")
            .filter(|arg| !arg.starts_with("--junit-path"))
            .cloned(),
    );
    runtime_launch(name, &args, dir, Some("deno"))
}

/// A launch of js-debug that runs the runtime with `args` and no program of its own: the runtime
/// is Node, or the `runtime` that is named.
fn runtime_launch(name: String, args: &[String], dir: &Path, runtime: Option<&str>) -> Launch {
    let mut config = LaunchConfig {
        name,
        adapter: Some(AdapterKind::JsDebug.id().to_owned()),
        cwd: Some(dir.display().to_string()),
        ..LaunchConfig::default()
    };
    config.extra.insert("runtimeArgs".to_owned(), json!(args));
    if let Some(runtime) = runtime {
        config.extra.insert("runtime".to_owned(), json!(runtime));
    }
    // The tools report on the streams of the process.
    config
        .extra
        .insert("outputCapture".to_owned(), json!("std"));
    Launch::Config(Box::new(config))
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
        Some(JsRunner::Playwright) => "playwright",
        Some(JsRunner::NodeTest) => "node",
        _ => {
            return Err(
                "Only Vitest, Jest, Mocha, Playwright and node --test tests are debugged."
                    .to_owned(),
            );
        }
    };
    let Some(debugger) = runner::by_id(id).and_then(TestRunner::debugger) else {
        return Err(format!("{id} tests cannot be debugged."));
    };
    // The command of a tool of the project is `npx <tool> ...`: the arguments are those of the
    // tool. The one of Node's own runner is `node --test ...`.
    let task = task_for(runnable, setup, name)?;
    let skipped = usize::from(task.command == "npx");
    let args: Vec<String> = task.args.iter().skip(skipped).cloned().collect();
    let what = runnable.path.join("::");
    javascript_tests(debugger, format!("{what} ({name})"), &args, cwd)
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

    fn sessions(runner: &str, root: &Path, cases: &[TestCase]) -> Vec<(Launch, Vec<usize>)> {
        let runner = runner::by_id(runner).expect("a runner");
        let indices: Vec<usize> = (0..cases.len()).collect();
        sessions_for_cases(runner, root, (cases, &indices), false, false)
            .expect("sessions")
            .into_iter()
            .map(|session| (session.launch, session.indices))
            .collect()
    }

    #[test]
    fn a_go_session_is_closed_by_the_line_of_its_package_and_a_rust_one_by_none() {
        let go = [case(
            "go",
            "example.com/demo/math",
            "math_test.go",
            "example.com/demo/math::TestAdd",
        )];
        let folder = tempfile::tempdir().expect("a folder");
        let runner = runner::by_id("go").expect("a runner");
        let sessions =
            sessions_for_cases(runner, folder.path(), (&go, &[0]), false, false).expect("sessions");
        assert_eq!(
            sessions[0].closing.as_deref(),
            Some("ok  example.com/demo/math  0s")
        );

        let rust = [case("cargo", "demo", "src/lib.rs", "util::a")];
        let runner = runner::by_id("cargo").expect("a runner");
        let sessions = sessions_for_cases(runner, folder.path(), (&rust, &[0]), false, false)
            .expect("sessions");
        assert_eq!(sessions[0].closing, None);
    }

    #[test]
    fn the_tests_of_two_executables_are_two_sessions_in_the_order_of_their_first_tests() {
        let cases = [
            case("cargo", "demo", "src/lib.rs", "util::a"),
            case("cargo", "demo", "tests/api.rs", "b"),
            case("cargo", "demo", "src/lib.rs", "util::c"),
        ];

        // One session cannot run both, and says so.
        let error = launch("cargo", Path::new("/p"), &cases)
            .err()
            .expect("an error");
        assert!(error.contains("one debug session"), "{error}");
        let sessions = sessions("cargo", Path::new("/p"), &cases);

        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].1, [0, 2]);
        assert_eq!(sessions[1].1, [1]);
        let crates: Vec<(Select, Vec<String>)> = sessions
            .iter()
            .map(|(launch, _)| match launch {
                Launch::Cargo(cargo) => (cargo.build.select.clone(), cargo.args.clone()),
                _ => panic!("a cargo launch"),
            })
            .collect();
        assert_eq!(crates[0].0, Select::Crate("src/lib.rs".to_owned()));
        assert_eq!(
            crates[0].1,
            ["--exact", "util::a", "util::c", "--nocapture"]
        );
        assert_eq!(crates[1].0, Select::Crate("tests/api.rs".to_owned()));
        assert_eq!(crates[1].1, ["--exact", "b", "--nocapture"]);
        // The tests of two projects are not a run.
        let mut elsewhere = cases[..2].to_vec();
        elsewhere[1].project = "tools/demo".to_owned();
        let runner = runner::by_id("cargo").expect("a runner");
        assert!(
            sessions_for_cases(runner, Path::new("/p"), (&elsewhere, &[0, 1]), false, false)
                .is_err()
        );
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
        // The tests of two packages are two sessions, one for each folder.
        let mut two = cases.to_vec();
        two[1].unit = "example.com/demo/other".to_owned();
        let sessions = sessions("go", folder.path(), &two);
        assert_eq!(sessions.len(), 2);
        let programs: Vec<String> = sessions
            .iter()
            .map(|(launch, _)| match launch {
                Launch::Config(config) => config.program.clone().unwrap_or_default(),
                _ => panic!("a configuration"),
            })
            .collect();
        assert!(
            programs[0].ends_with("math") && programs[1].ends_with("other"),
            "{programs:?}"
        );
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
    fn node_runs_its_tests_with_the_spec_reporter_and_not_the_reports_the_explorer_reads() {
        let cases = [case(
            "node",
            "pkg",
            "test/math.test.js",
            "test/math.test.js > adds",
        )];

        let config = config(launch("node", Path::new("/p"), &cases));

        assert_eq!(config.adapter.as_deref(), Some("js-debug"));
        assert!(config.program.is_none());
        assert_eq!(config.cwd.as_deref(), Some("/p"));
        let args = config.extra["runtimeArgs"].as_array().expect("arguments");
        let args: Vec<&str> = args.iter().filter_map(|arg| arg.as_str()).collect();
        assert_eq!(&args[..2], ["--test", "--test-reporter=spec"]);
        assert!(
            !args
                .iter()
                .any(|arg| arg.contains("junit") || arg.contains("destination"))
        );
        assert!(
            args.iter()
                .any(|arg| arg.starts_with("--test-name-pattern="))
        );
    }

    #[test]
    fn deno_runs_its_tests_with_every_permission_through_its_inspector() {
        let cases = [case("deno", "math_test.ts", "math_test.ts", "adds")];

        let config = config(launch("deno", Path::new("/p"), &cases));

        assert_eq!(config.adapter.as_deref(), Some("js-debug"));
        assert_eq!(config.extra["runtime"], "deno");
        let args = config.extra["runtimeArgs"].as_array().expect("arguments");
        let args: Vec<&str> = args.iter().filter_map(|arg| arg.as_str()).collect();
        assert_eq!(&args[..2], ["test", "--allow-all"]);
        assert!(!args.iter().any(|arg| arg.starts_with("--junit-path")));
        assert_eq!(args[args.len() - 1], "math_test.ts");
        // Vireo adds the inspector's flag and the port when it starts the session.
        assert!(args.contains(&"--filter"));
    }

    #[test]
    fn playwright_runs_one_worker_without_a_timeout_and_with_the_list_reporter() {
        let dir = tempfile::tempdir().expect("a folder");
        let package = dir.path().join("node_modules/@playwright/test");
        std::fs::create_dir_all(&package).expect("folders");
        std::fs::write(
            package.join("package.json"),
            r#"{"bin": {"playwright": "cli.js"}}"#,
        )
        .expect("a package");
        std::fs::write(package.join("cli.js"), "").expect("the script");
        let cases = [case(
            "playwright",
            "e2e/a.spec.ts",
            "e2e/a.spec.ts",
            "e2e/a.spec.ts:4",
        )];

        let config = config(launch("playwright", dir.path(), &cases));

        assert!(
            config
                .program
                .as_deref()
                .is_some_and(|program| program.replace('\\', "/").ends_with("test/cli.js"))
        );
        assert_eq!(config.args[0], "test");
        assert_eq!(
            config.args[config.args.len() - 3..],
            ["--workers=1", "--timeout=0", "--reporter=list"]
        );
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
