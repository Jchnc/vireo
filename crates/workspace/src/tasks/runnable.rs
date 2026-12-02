//! Running what the gutter's play buttons stand for: the command that runs
//! a program, a test or a group of tests the editor found in a file.
//!
//! [`resolve`] works out, from the file and the project's manifests, what a
//! command needs besides the item (the Cargo package, the test runner);
//! [`task_for`] turns that and the item into a [`Task`], and [`results`] reads
//! per-test outcomes from a run's output. All three are plain functions of
//! their inputs.

pub(crate) mod resolve;
pub(crate) mod results;

use std::path::PathBuf;

use vireo_language::{Runnable, RunnableKind};

use super::{MatcherKind, Source, Task};
use crate::testing::java::Build;

/// Which Cargo target of a package a test is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Select {
    /// Not known: cargo looks in all of them.
    Any,
    Lib,
    Bin(String),
    Example(String),
    Test(String),
    /// The crate that starts in this file, relative to its package, as the Test Explorer
    /// names it: no flag chooses it, so the tests of the package are all built, and the
    /// executable of the one whose source this is is taken.
    Crate(String),
}

impl Select {
    /// The arguments that choose the target of `cargo test` or `cargo run`.
    pub(crate) fn flags(&self) -> Vec<String> {
        let flag = |name: &str, target: &str| vec![name.to_owned(), target.to_owned()];
        match self {
            Self::Any | Self::Crate(_) => Vec::new(),
            Self::Lib => vec!["--lib".to_owned()],
            Self::Bin(name) => flag("--bin", name),
            Self::Example(name) => flag("--example", name),
            Self::Test(name) => flag("--test", name),
        }
    }
}

/// The test runner of a JavaScript project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JsRunner {
    Vitest,
    Jest,
    Mocha,
    Playwright,
    /// Node's own `node --test`.
    NodeTest,
    Bun,
}

/// What commands need to know about a file besides the item, by language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Setup {
    Rust {
        package: String,
        select: Select,
        /// The modules from the root of the crate to the file.
        module: Vec<String>,
    },
    JavaScript {
        /// `None` when the project has no test runner that is known.
        runner: Option<JsRunner>,
        /// The folder of the `package.json`.
        cwd: PathBuf,
        /// The file relative to it, with `/` separators.
        file: String,
    },
    Python {
        /// The file relative to the project, with `/` separators.
        file: String,
    },
    Go {
        /// The folder of the `go.mod`.
        cwd: PathBuf,
        /// The package's folder relative to it: `.` or `./sub/dir`.
        package: String,
    },
    Java {
        /// The file relative to the project, with `/` separators.
        file: String,
        /// How the project's build tool runs it, when the project has one that can.
        build: Option<JavaBuild>,
        /// Whether Vireo builds and runs it itself, which is what a program needs that its own
        /// tool does not run: Kotlin that no build file knows, a module built with its siblings.
        launcher: bool,
    },
}

/// How a Maven or Gradle project starts a Java program, with the classes and
/// libraries it builds and depends on, which `java File.java` does not know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JavaBuild {
    pub tool: Build,
    /// The tool's wrapper in the project, else the tool.
    pub program: String,
    /// The folder of the project or module that has the build file.
    pub dir: PathBuf,
    /// The class whose `main` is run, with its package.
    pub class: String,
}

impl JavaBuild {
    /// Compiles, then runs the class: Maven's exec plugin, which needs no
    /// declaring in the project, or Gradle's `run` task.
    fn command(&self) -> Command {
        let command = match self.tool {
            Build::Maven => Command::new(
                &self.program,
                &["-q", "compile", "exec:java"],
                MatcherKind::Generic,
            )
            .then([format!("-Dexec.mainClass={}", self.class)]),
            Build::Gradle => Command::new(&self.program, &["-q", "run"], MatcherKind::Generic),
        };
        command.in_dir(&self.dir)
    }
}

/// The task that runs `item`, found in the file called `file_name`, with
/// `setup`; or the reason there is none.
pub(crate) fn task_for(item: &Runnable, setup: &Setup, file_name: &str) -> Result<Task, String> {
    let command = match setup {
        Setup::Rust {
            package,
            select,
            module,
        } => rust(item, package, select, module)?,
        Setup::JavaScript { runner, cwd, file } => javascript(item, *runner, cwd, file)?,
        Setup::Python { file } => python(item, file),
        Setup::Go { cwd, package } => go(item, cwd, package)?,
        Setup::Java {
            file,
            build,
            launcher,
        } => java(item, file, build.as_ref(), *launcher)?,
    };
    Ok(Task {
        source: Source::Run,
        name: format!("{} ({file_name})", describe(item)),
        command: command.program,
        args: command.args,
        cwd: command.cwd,
        env: Vec::new(),
        group: None,
        default: false,
        matcher: command.matcher,
        scope: None,
    })
}

/// What is said of a request that reaches the tasks: it is sent, not run, and the window
/// sends it before it gets here.
const NOT_A_PROGRAM: &str = "A request is sent, not run.";

/// What the task is called: `test tests::adds`.
fn describe(item: &Runnable) -> String {
    let path = item.path.join("::");
    match item.kind {
        RunnableKind::Main => "run".to_owned(),
        RunnableKind::Test => format!("test {path}"),
        RunnableKind::Group => format!("tests {path}"),
        RunnableKind::Request => format!("send {path}"),
    }
}

/// A command before it is a task.
struct Command {
    program: String,
    args: Vec<String>,
    cwd: Option<PathBuf>,
    matcher: MatcherKind,
}

impl Command {
    fn new(program: &str, args: &[&str], matcher: MatcherKind) -> Self {
        Self {
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            cwd: None,
            matcher,
        }
    }

    fn then(mut self, args: impl IntoIterator<Item = String>) -> Self {
        self.args.extend(args);
        self
    }

    fn in_dir(mut self, cwd: &std::path::Path) -> Self {
        self.cwd = Some(cwd.to_path_buf());
        self
    }
}

/// The full name libtest knows a Rust test or module by.
pub(crate) fn rust_name(module: &[String], item: &Runnable) -> String {
    module
        .iter()
        .chain(&item.path)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("::")
}

fn rust(
    item: &Runnable,
    package: &str,
    select: &Select,
    module: &[String],
) -> Result<Command, String> {
    let base =
        |verb: &'static str| Command::new("cargo", &[verb, "-p", package], MatcherKind::Rustc);
    match item.kind {
        RunnableKind::Main => match select {
            Select::Bin(_) | Select::Example(_) => Ok(base("run").then(select.flags())),
            _ => Err("Only the main function of a binary or an example can be run.".to_owned()),
        },
        RunnableKind::Test => Ok(base("test").then(select.flags()).then([
            "--".to_owned(),
            rust_name(module, item),
            "--exact".to_owned(),
        ])),
        RunnableKind::Group => Ok(base("test")
            .then(select.flags())
            .then(["--".to_owned(), format!("{}::", rust_name(module, item))])),
        RunnableKind::Request => Err(NOT_A_PROGRAM.to_owned()),
    }
}

/// `name` as a regular expression that matches only itself.
fn regex_escape(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if "\\^$.*+?()[]{}|/".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn javascript(
    item: &Runnable,
    runner: Option<JsRunner>,
    cwd: &std::path::Path,
    file: &str,
) -> Result<Command, String> {
    if item.kind == RunnableKind::Main {
        return Ok(Command::new("node", &[file], MatcherKind::Auto).in_dir(cwd));
    }
    let runner = runner.ok_or_else(|| {
        "The package.json of this file lists no test runner that is known: vitest, jest, mocha, Playwright, node --test or bun."
            .to_owned()
    })?;
    // Test runners match the name of a test with its groups' titles before
    // it, joined by spaces; Vitest 5 joins them with ` > `, the versions
    // before it with spaces.
    let join = if runner == JsRunner::Vitest {
        "(?: > | )"
    } else {
        " "
    };
    let name = item
        .path
        .iter()
        .map(|title| regex_escape(title))
        .collect::<Vec<_>>()
        .join(join);
    // Playwright matches the pattern with the project and the file before the titles, so a
    // title is found by the space before it and not by the start of the text.
    let start = if runner == JsRunner::Playwright {
        "(?:^| )"
    } else {
        "^"
    };
    let pattern = match item.kind {
        RunnableKind::Group => format!("{start}{name}{join}"),
        _ => format!("{start}{name}$"),
    };
    let command = match runner {
        JsRunner::Vitest => Command::new("npx", &["vitest", "run"], MatcherKind::Auto).then([
            file.to_owned(),
            "-t".to_owned(),
            pattern,
        ]),
        JsRunner::Jest => Command::new("npx", &["jest"], MatcherKind::Auto).then([
            file.to_owned(),
            "-t".to_owned(),
            pattern,
        ]),
        JsRunner::Mocha => Command::new("npx", &["mocha"], MatcherKind::Auto).then([
            file.to_owned(),
            "--grep".to_owned(),
            pattern,
        ]),
        JsRunner::Playwright => Command::new("npx", &["playwright", "test"], MatcherKind::Auto)
            .then([file.to_owned(), "--grep".to_owned(), pattern]),
        JsRunner::NodeTest => Command::new("node", &["--test"], MatcherKind::Auto)
            .then([format!("--test-name-pattern={pattern}"), file.to_owned()]),
        JsRunner::Bun => Command::new("bun", &["test"], MatcherKind::Auto).then([
            file.to_owned(),
            "-t".to_owned(),
            pattern,
        ]),
    };
    Ok(command.in_dir(cwd))
}

fn python(item: &Runnable, file: &str) -> Command {
    let python = |args: &[&str]| Command::new("python", args, MatcherKind::Python);
    match item.kind {
        RunnableKind::Main => python(&[file]),
        RunnableKind::Test | RunnableKind::Group | RunnableKind::Request => {
            let id = std::iter::once(file).chain(item.path.iter().map(String::as_str));
            python(&["-m", "pytest"]).then([id.collect::<Vec<_>>().join("::")])
        }
    }
}

/// A Java program is started by the project's build tool, which knows its
/// classpath, and else from its source, as `java File.java` does; a program the tool does not
/// run, and Kotlin that no tool builds, are started by Vireo, which builds them as the debugger
/// does. The tests are run by the Test Explorer, which knows the build tool too.
fn java(
    item: &Runnable,
    file: &str,
    build: Option<&JavaBuild>,
    launcher: bool,
) -> Result<Command, String> {
    match item.kind {
        RunnableKind::Main => match build {
            Some(build) => Ok(build.command()),
            None if launcher => {
                let exe = std::env::current_exe().map_err(|error| error.to_string())?;
                Ok(Command::new(
                    &exe.to_string_lossy(),
                    &[vireo_jvm::launcher::FLAG, file],
                    MatcherKind::Generic,
                ))
            }
            None => Ok(Command::new("java", &[file], MatcherKind::Generic)),
        },
        RunnableKind::Test | RunnableKind::Group => {
            Err("Java tests are run by the Test Explorer.".to_owned())
        }
        RunnableKind::Request => Err(NOT_A_PROGRAM.to_owned()),
    }
}

fn go(item: &Runnable, cwd: &std::path::Path, package: &str) -> Result<Command, String> {
    let name = item.path.last().map_or("", String::as_str);
    let command = match item.kind {
        RunnableKind::Main => Command::new("go", &["run", package], MatcherKind::Generic),
        RunnableKind::Test => Command::new("go", &["test", "-run"], MatcherKind::Generic)
            .then([format!("^{name}$"), package.to_owned()]),
        RunnableKind::Group => return Err("Go tests are run one at a time.".to_owned()),
        RunnableKind::Request => return Err(NOT_A_PROGRAM.to_owned()),
    };
    Ok(command.in_dir(cwd))
}

#[cfg(test)]
mod tests {
    use vireo_terminal::ShellKind;

    use super::*;

    fn item(kind: RunnableKind, path: &[&str]) -> Runnable {
        Runnable {
            kind,
            line: 0,
            path: path.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    fn line(item: &Runnable, setup: &Setup) -> String {
        let task = task_for(item, setup, "file").expect("a command");
        task.command_line(ShellKind::Posix)
    }

    fn rust_setup(select: Select, module: &[&str]) -> Setup {
        Setup::Rust {
            package: "demo".to_owned(),
            select,
            module: module.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    #[test]
    fn a_rust_test_is_run_by_its_exact_path() {
        let test = item(RunnableKind::Test, &["tests", "adds"]);

        assert_eq!(
            line(&test, &rust_setup(Select::Any, &["util"])),
            "cargo test -p demo -- util::tests::adds --exact"
        );
        assert_eq!(
            line(&test, &rust_setup(Select::Lib, &[])),
            "cargo test -p demo --lib -- tests::adds --exact"
        );
        assert_eq!(
            line(&test, &rust_setup(Select::Test("api".to_owned()), &[])),
            "cargo test -p demo --test api -- tests::adds --exact"
        );
    }

    #[test]
    fn a_rust_module_is_run_by_its_prefix() {
        let group = item(RunnableKind::Group, &["tests"]);

        assert_eq!(
            line(
                &group,
                &rust_setup(Select::Bin("tool".to_owned()), &["cli"])
            ),
            "cargo test -p demo --bin tool -- cli::tests::"
        );
    }

    #[test]
    fn a_rust_main_is_run_through_its_target() {
        let main = item(RunnableKind::Main, &["main"]);

        assert_eq!(
            line(&main, &rust_setup(Select::Bin("demo".to_owned()), &[])),
            "cargo run -p demo --bin demo"
        );
        assert_eq!(
            line(&main, &rust_setup(Select::Example("tour".to_owned()), &[])),
            "cargo run -p demo --example tour"
        );
        assert!(task_for(&main, &rust_setup(Select::Lib, &[]), "x.rs").is_err());
    }

    #[test]
    fn the_task_is_named_after_the_item_and_the_file() {
        let test = item(RunnableKind::Test, &["tests", "adds"]);
        let task = task_for(&test, &rust_setup(Select::Any, &[]), "lib.rs").expect("a task");

        assert_eq!(task.label(), "run: test tests::adds (lib.rs)");
        assert_eq!(task.key(), "run:test tests::adds (lib.rs)");
        assert_eq!(task.matcher, MatcherKind::Rustc);
        assert_eq!(task.cwd, None);
        assert_eq!(task.group, None);
    }

    fn js_setup(runner: Option<JsRunner>) -> Setup {
        Setup::JavaScript {
            runner,
            cwd: PathBuf::from("web"),
            file: "src/math.test.ts".to_owned(),
        }
    }

    #[test]
    fn vitest_and_jest_run_the_file_with_the_name_as_a_pattern() {
        let test = item(RunnableKind::Test, &["math", "adds (two) numbers"]);

        assert_eq!(
            line(&test, &js_setup(Some(JsRunner::Vitest))),
            r"npx vitest run src/math.test.ts -t '^math(?: > | )adds \(two\) numbers$'"
        );
        assert_eq!(
            line(&test, &js_setup(Some(JsRunner::Jest))),
            r"npx jest src/math.test.ts -t '^math adds \(two\) numbers$'"
        );
        let task = task_for(&test, &js_setup(Some(JsRunner::Jest)), "math.test.ts").expect("task");
        assert_eq!(task.cwd, Some(PathBuf::from("web")));
    }

    #[test]
    fn the_other_javascript_runners_take_the_file_and_a_pattern_too() {
        let test = item(RunnableKind::Test, &["math", "adds"]);
        let line_of = |runner| line(&test, &js_setup(Some(runner)));

        assert_eq!(
            line_of(JsRunner::Mocha),
            "npx mocha src/math.test.ts --grep '^math adds$'"
        );
        assert_eq!(
            line_of(JsRunner::Playwright),
            "npx playwright test src/math.test.ts --grep '(?:^| )math adds$'"
        );
        assert_eq!(
            line_of(JsRunner::NodeTest),
            "node --test '--test-name-pattern=^math adds$' src/math.test.ts"
        );
        assert_eq!(
            line_of(JsRunner::Bun),
            "bun test src/math.test.ts -t '^math adds$'"
        );
    }

    #[test]
    fn a_group_matches_every_test_below_it() {
        let group = item(RunnableKind::Group, &["math"]);

        assert_eq!(
            line(&group, &js_setup(Some(JsRunner::Vitest))),
            "npx vitest run src/math.test.ts -t '^math(?: > | )'"
        );
        // Playwright's text starts with the project and the file, so the title is found after a
        // space.
        assert_eq!(
            line(&group, &js_setup(Some(JsRunner::Playwright))),
            "npx playwright test src/math.test.ts --grep '(?:^| )math '"
        );
    }

    #[test]
    fn a_top_level_playwright_test_is_found_after_the_file_it_is_in() {
        let test = item(RunnableKind::Test, &["adds numbers"]);

        assert_eq!(
            line(&test, &js_setup(Some(JsRunner::Playwright))),
            "npx playwright test src/math.test.ts --grep '(?:^| )adds numbers$'"
        );
    }

    #[test]
    fn javascript_tests_need_a_known_runner_but_scripts_do_not() {
        let test = item(RunnableKind::Test, &["a"]);
        let main = item(RunnableKind::Main, &["main"]);

        assert!(task_for(&test, &js_setup(None), "x").is_err());
        assert_eq!(line(&main, &js_setup(None)), "node src/math.test.ts");
    }

    #[test]
    fn a_java_program_is_started_from_its_source() {
        let setup = Setup::Java {
            file: "src/main/java/demo/App.java".to_owned(),
            build: None,
            launcher: false,
        };

        assert_eq!(
            line(&item(RunnableKind::Main, &["main"]), &setup),
            "java src/main/java/demo/App.java"
        );
        assert!(task_for(&item(RunnableKind::Test, &["AppTest", "adds"]), &setup, "f").is_err());
        assert!(task_for(&item(RunnableKind::Group, &["AppTest"]), &setup, "f").is_err());
    }

    #[test]
    fn a_program_that_no_tool_runs_is_started_by_vireo_which_builds_it() {
        let setup = Setup::Java {
            file: "src/Main.kt".to_owned(),
            build: None,
            launcher: true,
        };

        let line = line(&item(RunnableKind::Main, &["main"]), &setup);

        assert!(
            line.ends_with(&format!("{} src/Main.kt", vireo_jvm::launcher::FLAG)),
            "{line}"
        );
    }

    #[test]
    fn a_java_program_of_a_build_runs_with_its_classpath() {
        let setup = |tool, program: &str| Setup::Java {
            file: "src/main/java/demo/App.java".to_owned(),
            build: Some(JavaBuild {
                tool,
                program: program.to_owned(),
                dir: PathBuf::from("/p"),
                class: "demo.App".to_owned(),
            }),
            launcher: false,
        };
        let main = item(RunnableKind::Main, &["main"]);

        assert_eq!(
            line(&main, &setup(Build::Maven, "mvn")),
            "mvn -q compile exec:java -Dexec.mainClass=demo.App"
        );
        assert_eq!(
            line(&main, &setup(Build::Gradle, "./gradlew")),
            "./gradlew -q run"
        );
        let task = task_for(&main, &setup(Build::Maven, "mvn"), "App.java").expect("a task");
        assert_eq!(task.cwd.as_deref(), Some(std::path::Path::new("/p")));
    }

    #[test]
    fn pytest_takes_the_file_and_the_path_inside_it() {
        let setup = Setup::Python {
            file: "tests/test_math.py".to_owned(),
        };

        assert_eq!(
            line(
                &item(RunnableKind::Test, &["TestMath", "test_adds"]),
                &setup
            ),
            "python -m pytest tests/test_math.py::TestMath::test_adds"
        );
        assert_eq!(
            line(&item(RunnableKind::Group, &["TestMath"]), &setup),
            "python -m pytest tests/test_math.py::TestMath"
        );
        assert_eq!(
            line(&item(RunnableKind::Main, &["main"]), &setup),
            "python tests/test_math.py"
        );
    }

    #[test]
    fn go_tests_are_matched_exactly_in_their_package() {
        let setup = Setup::Go {
            cwd: PathBuf::from("svc"),
            package: "./internal/math".to_owned(),
        };
        let test = item(RunnableKind::Test, &["TestAdd"]);

        assert_eq!(
            line(&test, &setup),
            "go test -run '^TestAdd$' ./internal/math"
        );
        assert_eq!(
            line(&item(RunnableKind::Main, &["main"]), &setup),
            "go run ./internal/math"
        );
        assert!(task_for(&item(RunnableKind::Group, &["x"]), &setup, "x").is_err());
    }

    #[test]
    fn names_with_regex_characters_match_only_themselves() {
        assert_eq!(regex_escape("a.b*c"), r"a\.b\*c");
        assert_eq!(regex_escape("plain words"), "plain words");
        assert_eq!(regex_escape("[x]|{y}"), r"\[x\]\|\{y\}");
    }
}
