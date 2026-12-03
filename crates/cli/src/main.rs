//! The `vireo` command of a terminal on Windows, which the installer puts on the `PATH` and the
//! portable zip carries in `bin`.
//!
//! Vireo itself is a window program: a shell neither waits for it nor reads what it prints, so
//! `vireo --version > version.txt` would write nothing and `vireo update --check` would leave no
//! exit code to read. This is a small console program in front of it, in the folder `bin` of the
//! copy that it starts. What opens a window starts in the background, with no connection to the
//! terminal, which is given back at once. What answers in text runs with the input, the output
//! and the error output of the terminal, or of the file or pipe that the shell sent them to, and
//! ends with the exit code of the program. Which is which is decided by [`vireo_cli::route`], the
//! rules the program reads its own arguments with.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::{env, io};

use vireo_cli::Route;
use vireo_platform::{console, launch};

/// The code the launcher ends with when it could not start the program.
const EXIT_NOT_STARTED: i32 = 1;

/// Why the program was not started.
#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("could not find where this program is: {0}")]
    NoLocation(io::Error),
    #[error("{0} is not in a folder of a copy of Vireo")]
    NoCopy(PathBuf),
    #[error("could not start {}: {source}", program.display())]
    Start { program: PathBuf, source: io::Error },
}

fn main() {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let code = match run(&args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("vireo: {err}");
            EXIT_NOT_STARTED
        }
    };
    process::exit(code);
}

/// Starts the program for `args` as [`vireo_cli::route`] says; the code to end with.
fn run(args: &[OsString]) -> Result<i32, Error> {
    let launcher = env::current_exe().map_err(Error::NoLocation)?;
    let program = program_of(&launcher)?;
    let start = |source| Error::Start {
        program: program.clone(),
        source,
    };
    match vireo_cli::route(args) {
        Route::Window => {
            launch::start_detached(&program, args).map_err(start)?;
            Ok(0)
        }
        Route::Terminal => {
            console::leave_interrupts_to_children();
            let status = Command::new(&program).args(args).status().map_err(start)?;
            Ok(status.code().unwrap_or(EXIT_NOT_STARTED))
        }
    }
}

/// The program of the copy whose command is `launcher`, which is in the folder `bin` of the
/// copy, beside nothing but itself.
fn program_of(launcher: &Path) -> Result<PathBuf, Error> {
    let copy = launcher
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| Error::NoCopy(launcher.to_path_buf()))?;
    Ok(copy.join(format!("vireo{}", env::consts::EXE_SUFFIX)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_is_in_the_folder_above_the_command() {
        let launcher = Path::new("copy").join("bin").join("vireo.exe");
        let program = program_of(&launcher).expect("a program");
        assert_eq!(
            program,
            Path::new("copy").join(format!("vireo{}", env::consts::EXE_SUFFIX))
        );
    }

    #[test]
    fn a_command_with_no_folder_above_it_has_no_program() {
        assert!(matches!(
            program_of(Path::new("vireo.exe")),
            Err(Error::NoCopy(_))
        ));
    }
}
