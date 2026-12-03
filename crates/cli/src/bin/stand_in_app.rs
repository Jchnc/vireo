//! Stands in for the program with its window in the tests of the launcher, which must not open
//! one. It says what it was started with, and is told what to do by its environment:
//!
//! - `STAND_IN_EXIT` is the exit code to end with (0 without it);
//! - `STAND_IN_HOLD` is a file to wait for, which makes it outlive the launcher that started it;
//! - `STAND_IN_REPORT` is a file to write the arguments to, one to a line, once it has waited;
//! - `STAND_IN_FOLDER` is a file to write its working folder to, likewise.

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::process;
use std::thread;
use std::time::{Duration, Instant};

/// How long the program waits for the file it is held by before it gives up.
const HOLD_LIMIT: Duration = Duration::from_secs(60);

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(hold) = std::env::var_os("STAND_IN_HOLD").map(PathBuf::from) {
        let begun = Instant::now();
        while !hold.exists() && begun.elapsed() < HOLD_LIMIT {
            thread::sleep(Duration::from_millis(20));
        }
    }
    if let Some(report) = std::env::var_os("STAND_IN_REPORT") {
        let lines: Vec<String> = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let _ = fs::write(report, lines.join("\n"));
    }
    if let (Some(file), Ok(folder)) = (std::env::var_os("STAND_IN_FOLDER"), std::env::current_dir())
    {
        let _ = fs::write(file, folder.to_string_lossy().as_bytes());
    }
    let said: Vec<String> = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    println!("stand-in out: {}", said.join(" "));
    eprintln!("stand-in err: {}", said.join(" "));
    let code = std::env::var("STAND_IN_EXIT")
        .ok()
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    process::exit(code);
}
