//! Running a program of Java or Kotlin in a terminal, without a debugger: the window runs this
//! program once more, which builds what [`plan`] says, asks the build tool for the libraries, and
//! starts the JVM on the terminal it was started in. It is what makes a Kotlin file that no build
//! tool knows, and a module of a Maven project that is built with its siblings, runnable.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, ExitStatus};

use crate::build::Command as Build;
use crate::jdk::Jdk;
use crate::plan::{self, Plan, Ready, Request};

/// The first argument of the program when it runs as this launcher.
pub const FLAG: &str = "--jvm-run";

/// Runs the program of the file that `args` name, when they ask for the launcher: the flag, the
/// source file, and the arguments of the program. The project is the folder it runs in, and
/// `cache` is where what is learned and built is kept. The code to exit with, or `None` for any
/// other start.
pub fn run(args: &[OsString], cache: &Path) -> Option<i32> {
    (args.first()? == FLAG).then(|| {
        let Some(file) = args.get(1) else {
            eprintln!("Usage: {FLAG} <source file> [arguments]");
            return 2;
        };
        match start(Path::new(file), &args[2..], cache) {
            Ok(code) => code,
            Err(message) => {
                eprintln!("{message}");
                1
            }
        }
    })
}

/// Builds and runs `file`; the exit code of the build when it fails, else the program's.
fn start(file: &Path, arguments: &[OsString], cache: &Path) -> Result<i32, String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let file = root.join(file);
    let mut plan = plan::prepare(&Request {
        file: &file,
        root: &root,
        class: None,
        java_home: None,
        cache,
    })
    .map_err(|problem| {
        let advice = problem.advice();
        format!("{}. {}", advice.title, advice.body)
    })?;
    while let Some(build) = plan.next_build() {
        let status = build_command(&build, &plan.jdk).status().map_err(|error| {
            format!("{} could not be started: {error}", build.program.display())
        })?;
        if !status.success() {
            return Ok(code_of(status));
        }
    }
    let ready = plan.finish()?;
    let status = java_command(&plan, &ready, arguments)
        .status()
        .map_err(|error| format!("Java could not be started: {error}"))?;
    Ok(code_of(status))
}

/// The process that runs a build.
fn build_command(build: &Build, jdk: &Jdk) -> Command {
    let mut command = Command::new(&build.program);
    command
        .args(&build.args)
        .current_dir(&build.cwd)
        .env("JAVA_HOME", &jdk.home);
    command
}

/// The process that runs the built program with `arguments`, in the folder it runs in.
pub fn java_command(plan: &Plan, ready: &Ready, arguments: &[OsString]) -> Command {
    let separator = if cfg!(windows) { ";" } else { ":" };
    let mut command = Command::new(plan.jdk.java());
    command
        .arg("-cp")
        .arg(ready.class_path.join(separator))
        .arg(&ready.main_class)
        .args(arguments)
        .current_dir(plan.working_dir())
        .env("JAVA_HOME", &ready.java_home);
    command
}

/// The code a process ended with, which is 1 when a signal ended it.
fn code_of(status: ExitStatus) -> i32 {
    status.code().unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_its_own_flag_starts_the_launcher() {
        let cache = Path::new("cache");
        assert_eq!(run(&[], cache), None);
        assert_eq!(run(&[OsString::from("--other")], cache), None);
        // Without a file there is nothing to run, which is said as a misuse.
        assert_eq!(run(&[OsString::from(FLAG)], cache), Some(2));
    }
}
