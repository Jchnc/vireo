//! Building a Rust program to debug it: the cargo command that makes the executable, and
//! finding that executable among what cargo reports.
//!
//! The build runs as a task, so its output and problems show as any build's do. Once it has
//! succeeded, cargo is asked again, with JSON messages: everything is built already, so it
//! answers at once, and the `compiler-artifact` messages name the executables.

use std::collections::HashSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::tasks::runnable::Select;
use crate::tasks::{MatcherKind, Source, Task};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What to build: the binary or example of a package, or the tests of one of its targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Build {
    pub package: String,
    pub select: Select,
    /// Whether it is the test harness that is built.
    pub tests: bool,
}

impl Build {
    /// The arguments of the cargo command, with `format` as the message format when given.
    fn args(&self, format: Option<&str>) -> Vec<String> {
        let mut args = vec![
            if self.tests { "test" } else { "build" }.to_owned(),
            "-p".to_owned(),
            self.package.clone(),
        ];
        args.extend(self.select.flags());
        if self.tests {
            args.push("--no-run".to_owned());
        }
        if let Some(format) = format {
            args.push(format!("--message-format={format}"));
        }
        args
    }

    /// The task that builds it, as the user sees it run.
    pub(crate) fn task(&self, label: &str) -> Task {
        Task {
            source: Source::Run,
            name: format!("debug build ({label})"),
            command: "cargo".to_owned(),
            args: self.args(None),
            cwd: None,
            env: Vec::new(),
            group: None,
            default: false,
            matcher: MatcherKind::Rustc,
            scope: None,
        }
    }

    /// Finds the executable of a build that has succeeded, by asking cargo again. Waits for
    /// cargo, so it belongs in the background.
    pub(crate) fn executable(&self, root: &Path) -> Result<Executable, String> {
        let mut command = Command::new("cargo");
        command
            .args(self.args(Some("json")))
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("cargo could not be started: {error}"))?;
        let mut output = String::new();
        if let Some(mut stdout) = child.stdout.take() {
            let mut bytes = Vec::new();
            stdout
                .read_to_end(&mut bytes)
                .map_err(|error| error.to_string())?;
            output = String::from_utf8_lossy(&bytes).into_owned();
        }
        child.wait().map_err(|error| error.to_string())?;
        self.pick(&output)
    }

    /// The executable `output`, the JSON messages of the build, names for this build.
    pub(crate) fn pick(&self, output: &str) -> Result<Executable, String> {
        let mut found: Vec<Artifact> = output.lines().filter_map(Artifact::read).collect();
        found.retain(|artifact| self.wants(artifact));
        // The same executable is reported again for each of its outputs.
        let mut seen = HashSet::new();
        found.retain(|artifact| seen.insert(artifact.executable.clone()));
        match found.as_slice() {
            [] => Err(self.nothing()),
            [only] => Ok(only.built()),
            several => {
                // A library and a binary of one package both have unit tests; the file is
                // most likely the library's.
                let library = several
                    .iter()
                    .find(|artifact| artifact.kinds.iter().any(|kind| kind == "lib"));
                library.map(Artifact::built).ok_or_else(|| {
                    let names: Vec<&str> = several
                        .iter()
                        .map(|artifact| artifact.name.as_str())
                        .collect();
                    format!(
                        "Several executables match ({}); name the one to debug in launch.json.",
                        names.join(", ")
                    )
                })
            }
        }
    }

    fn wants(&self, artifact: &Artifact) -> bool {
        let kind = |wanted: &str| artifact.kinds.iter().any(|kind| kind == wanted);
        if artifact.test != self.tests {
            return false;
        }
        let selected = match &self.select {
            Select::Any => true,
            Select::Lib => kind("lib"),
            Select::Bin(name) => kind("bin") && artifact.name == *name,
            Select::Example(name) => kind("example") && artifact.name == *name,
            Select::Test(name) => kind("test") && artifact.name == *name,
            Select::Crate(file) => {
                let slashed = |path: &str| path.replace('\\', "/").to_lowercase();
                slashed(&artifact.source).ends_with(&format!("/{}", slashed(file)))
            }
        };
        // Whatever else cargo built along, such as build scripts, is not a program of the
        // package.
        selected && (self.tests || kind("bin") || kind("example"))
    }

    fn nothing(&self) -> String {
        if self.tests {
            format!("Cargo built no tests of {}.", self.package)
        } else {
            format!("Cargo built no program for {}.", self.package)
        }
    }
}

/// What a build made that can be debugged: the executable, and where the package it is of
/// is, which is where its tests run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Executable {
    pub path: PathBuf,
    /// The folder of the package's `Cargo.toml`.
    pub package_dir: Option<PathBuf>,
}

/// One `compiler-artifact` message that made an executable.
struct Artifact {
    name: String,
    /// The file the crate starts in.
    source: String,
    kinds: Vec<String>,
    test: bool,
    executable: PathBuf,
    package_dir: Option<PathBuf>,
}

impl Artifact {
    fn built(&self) -> Executable {
        Executable {
            path: self.executable.clone(),
            package_dir: self.package_dir.clone(),
        }
    }

    fn read(line: &str) -> Option<Self> {
        if !line.starts_with("{\"reason\":\"compiler-artifact\"") {
            return None;
        }
        let message: Value = serde_json::from_str(line).ok()?;
        let executable = message.get("executable")?.as_str()?;
        let target = message.get("target")?;
        Some(Self {
            name: target.get("name")?.as_str()?.to_owned(),
            source: target
                .get("src_path")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            package_dir: message
                .get("manifest_path")
                .and_then(Value::as_str)
                .and_then(|manifest| Path::new(manifest).parent())
                .map(Path::to_path_buf),
            kinds: target
                .get("kind")?
                .as_array()?
                .iter()
                .filter_map(|kind| kind.as_str().map(str::to_owned))
                .collect(),
            test: message
                .get("profile")
                .and_then(|profile| profile.get("test"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            executable: PathBuf::from(executable),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact(name: &str, kind: &str, test: bool, exe: Option<&str>) -> String {
        let executable = exe.map_or_else(|| "null".to_owned(), |path| format!("\"{path}\""));
        format!(
            "{{\"reason\":\"compiler-artifact\",\"package_id\":\"demo 0.1.0\",\
             \"target\":{{\"kind\":[\"{kind}\"],\"name\":\"{name}\"}},\
             \"profile\":{{\"test\":{test}}},\"executable\":{executable}}}"
        )
    }

    /// The path of the executable a pick found.
    fn path(found: Result<Executable, String>) -> Result<PathBuf, String> {
        found.map(|found| found.path)
    }

    fn output(lines: &[String]) -> String {
        let mut text = lines.join("\n");
        text.push_str("\n{\"reason\":\"build-finished\",\"success\":true}\n");
        text
    }

    fn bin(name: &str) -> Build {
        Build {
            package: "demo".to_owned(),
            select: Select::Bin(name.to_owned()),
            tests: false,
        }
    }

    #[test]
    fn the_task_builds_the_program_and_the_tests_without_running_them() {
        assert_eq!(
            bin("tool").task("main.rs").args,
            ["build", "-p", "demo", "--bin", "tool"]
        );
        let tests = Build {
            package: "demo".to_owned(),
            select: Select::Lib,
            tests: true,
        };
        assert_eq!(
            tests.args(Some("json")),
            [
                "test",
                "-p",
                "demo",
                "--lib",
                "--no-run",
                "--message-format=json"
            ]
        );
        assert_eq!(bin("tool").task("main.rs").name, "debug build (main.rs)");
    }

    #[test]
    fn the_program_is_the_executable_of_the_binary_named() {
        let text = output(&[
            artifact("serde", "lib", false, None),
            artifact(
                "build-script-build",
                "custom-build",
                false,
                Some("/t/build.exe"),
            ),
            artifact("other", "bin", false, Some("/t/other")),
            artifact("tool", "bin", false, Some("/t/tool")),
        ]);

        assert_eq!(path(bin("tool").pick(&text)), Ok(PathBuf::from("/t/tool")));
        assert!(bin("missing").pick(&text).is_err());
    }

    #[test]
    fn tests_are_the_executables_built_with_the_harness() {
        let text = output(&[
            artifact("demo", "lib", true, Some("/t/demo-lib-abc")),
            artifact("demo", "bin", true, Some("/t/demo-bin-abc")),
            artifact("api", "test", true, Some("/t/api-abc")),
        ]);
        let tests = |select| Build {
            package: "demo".to_owned(),
            select,
            tests: true,
        };

        assert_eq!(
            path(tests(Select::Test("api".to_owned())).pick(&text)),
            Ok(PathBuf::from("/t/api-abc"))
        );
        assert_eq!(
            path(tests(Select::Bin("demo".to_owned())).pick(&text)),
            Ok(PathBuf::from("/t/demo-bin-abc"))
        );
        // Not knowing which target holds the test, the library is the likely one.
        assert_eq!(
            path(tests(Select::Any).pick(&text)),
            Ok(PathBuf::from("/t/demo-lib-abc"))
        );
    }

    #[test]
    fn the_tests_of_a_crate_are_told_by_the_file_it_starts_in() {
        // A library and a binary that are both called `demo`, and a test.
        let at = |kind: &str, exe: &str, source: &str| {
            format!(
                "{{\"reason\":\"compiler-artifact\",\"package_id\":\"demo 0.1.0\",\
                 \"manifest_path\":\"/p/demo/Cargo.toml\",\
                 \"target\":{{\"kind\":[\"{kind}\"],\"name\":\"demo\",\"src_path\":\"{source}\"}},\
                 \"profile\":{{\"test\":true}},\"executable\":\"{exe}\"}}"
            )
        };
        let text = output(&[
            at("lib", "/t/demo-1", "/p/demo/src/lib.rs"),
            at("bin", "/t/demo-2", "/p/demo/src/main.rs"),
            at("bin", "/t/demo-2", "/p/demo/src/main.rs"),
            at("test", "/t/api-3", "/p/demo/tests/api.rs"),
        ]);
        let tests = |file: &str| Build {
            package: "demo".to_owned(),
            select: Select::Crate(file.to_owned()),
            tests: true,
        };

        let found = tests("src/main.rs")
            .pick(&text)
            .expect("the binary's tests");
        assert_eq!(found.path, PathBuf::from("/t/demo-2"));
        // The tests run where the package is, as cargo runs them.
        assert_eq!(found.package_dir, Some(PathBuf::from("/p/demo")));
        assert_eq!(
            path(tests("tests/api.rs").pick(&text)),
            Ok(PathBuf::from("/t/api-3"))
        );
        assert!(tests("src/other.rs").pick(&text).is_err());
        assert_eq!(
            tests("src/main.rs").args(None),
            ["test", "-p", "demo", "--no-run"]
        );
    }

    #[test]
    fn several_programs_and_none_are_explained() {
        let any = Build {
            package: "demo".to_owned(),
            select: Select::Any,
            tests: false,
        };
        let two = output(&[
            artifact("a", "bin", false, Some("/t/a")),
            artifact("b", "bin", false, Some("/t/b")),
        ]);

        assert!(any.pick(&two).expect_err("ambiguous").contains("a, b"));
        assert_eq!(
            any.pick("{\"reason\":\"build-finished\"}\n")
                .expect_err("none"),
            "Cargo built no program for demo."
        );
    }
}
