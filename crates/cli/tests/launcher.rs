//! Runs the built launcher the way a shell does, in front of a stand-in for the program with its
//! window (see `src/bin/stand_in_app.rs`), and looks at what reaches the shell: the text in the
//! file or the pipe that it redirected the output to, the exit code, and whether the launcher
//! waited.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const LAUNCHER: &str = env!("CARGO_BIN_EXE_vireo-launcher");
const STAND_IN: &str = env!("CARGO_BIN_EXE_stand-in-app");

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// A copy of Vireo as the installer lays it out: the program in the folder, and the launcher in
/// the folder `bin` of it, as `vireo`.
struct Copy {
    dir: tempfile::TempDir,
}

impl Copy {
    fn new() -> Self {
        let copy = Self::without_program();
        fs::copy(STAND_IN, copy.dir.path().join(exe("vireo"))).expect("the program");
        copy
    }

    fn without_program() -> Self {
        let dir = tempfile::tempdir().expect("a folder");
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).expect("a folder");
        fs::copy(LAUNCHER, bin.join(exe("vireo"))).expect("the launcher");
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// What a shell runs for `vireo`, with the folder of the test as its working folder.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(self.dir.path().join("bin").join(exe("vireo")));
        command.args(args).current_dir(self.dir.path());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("the launcher runs")
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

fn wait_for(file: &Path) -> String {
    let begun = Instant::now();
    loop {
        if let Ok(text) = fs::read_to_string(file) {
            return text;
        }
        assert!(
            begun.elapsed() < Duration::from_secs(30),
            "{} was not written",
            file.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn what_a_command_prints_goes_to_the_files_the_shell_redirected_to() {
    let copy = Copy::new();
    let (out, err) = (copy.path("out.txt"), copy.path("err.txt"));
    let status = copy
        .command(&["--version"])
        .stdout(File::create(&out).expect("a file"))
        .stderr(File::create(&err).expect("a file"))
        .status()
        .expect("the launcher runs");
    assert!(status.success());
    // Read at once, with no wait for a program that is left running: the launcher ended after it.
    assert_eq!(
        text(&fs::read(&out).expect("the output")),
        "stand-in out: --version\n"
    );
    assert_eq!(
        text(&fs::read(&err).expect("the errors")),
        "stand-in err: --version\n"
    );
}

#[test]
fn what_a_command_prints_goes_down_a_pipe() {
    let copy = Copy::new();
    let output = copy.run(&["ext", "check", "my-extension"]);
    assert!(output.status.success());
    assert_eq!(
        text(&output.stdout),
        "stand-in out: ext check my-extension\n"
    );
    assert_eq!(
        text(&output.stderr),
        "stand-in err: ext check my-extension\n"
    );
}

#[test]
fn the_exit_code_of_a_command_is_the_exit_code_of_the_launcher() {
    let copy = Copy::new();
    for code in [0, 1, 2, 3, 10, 255] {
        let output = copy
            .command(&["update", "--check"])
            .env("STAND_IN_EXIT", code.to_string())
            .output()
            .expect("the launcher runs");
        assert_eq!(output.status.code(), Some(code));
    }
}

#[test]
fn the_launcher_waits_for_what_stays_in_the_terminal() {
    let copy = Copy::new();
    for args in [&["--foreground", "."][..], &["--startup-time"]] {
        let output = copy
            .command(args)
            .env("STAND_IN_EXIT", "7")
            .output()
            .expect("the launcher runs");
        assert_eq!(output.status.code(), Some(7), "{args:?}");
        assert!(
            text(&output.stdout).starts_with("stand-in out: "),
            "{args:?}"
        );
    }
}

#[test]
fn arguments_that_cannot_open_anything_are_left_to_the_program_to_answer() {
    let copy = Copy::new();
    let output = copy
        .command(&["--wait", "."])
        .env("STAND_IN_EXIT", "1")
        .output()
        .expect("the launcher runs");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(text(&output.stdout), "stand-in out: --wait .\n");
}

#[test]
fn a_file_is_opened_in_the_background_while_the_launcher_ends_at_once() {
    let copy = Copy::new();
    let (hold, report) = (copy.path("hold"), copy.path("report.txt"));
    // The program waits for `hold`, so the launcher that has ended proves it did not wait for it.
    let output = copy
        .command(&["notes.md", "https://example.com"])
        .env("STAND_IN_HOLD", &hold)
        .env("STAND_IN_REPORT", &report)
        .output()
        .expect("the launcher runs");
    assert!(output.status.success());
    // Nothing the program prints is the launcher's to give.
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    assert!(!report.exists(), "the program ran to its end first");
    fs::write(&hold, "").expect("released");
    assert_eq!(wait_for(&report), "notes.md\nhttps://example.com");
}

#[test]
fn a_window_with_nothing_to_open_is_started_in_the_background_too() {
    let copy = Copy::new();
    let (hold, report) = (copy.path("hold"), copy.path("report.txt"));
    let status = copy
        .command(&[])
        .env("STAND_IN_HOLD", &hold)
        .env("STAND_IN_REPORT", &report)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the launcher runs");
    assert!(status.success());
    assert!(!report.exists());
    fs::write(&hold, "").expect("released");
    assert_eq!(wait_for(&report), "");
}

#[test]
fn arguments_arrive_as_they_were_typed() {
    let copy = Copy::new();
    let report = copy.path("report.txt");
    let typed = [
        "ext",
        "check",
        "my extension",
        "a&b",
        "100%",
        "say \"hi\"",
        "C:\\work\\",
        "C:\\my work\\",
        "",
    ];
    let status = copy
        .command(&typed)
        .env("STAND_IN_REPORT", &report)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the launcher runs");
    assert!(status.success());
    assert_eq!(wait_for(&report), typed.join("\n"));
}

#[test]
fn the_program_starts_in_the_working_folder_of_the_shell() {
    // What lets a relative path mean the folder of the terminal.
    let copy = Copy::new();
    let folder = copy.path("project");
    fs::create_dir(&folder).expect("a folder");
    for (args, file) in [(&["."][..], "window.txt"), (&["update"], "command.txt")] {
        let reported = copy.path(file);
        let status = copy
            .command(args)
            .current_dir(&folder)
            .env("STAND_IN_FOLDER", &reported)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("the launcher runs");
        assert!(status.success());
        let said = PathBuf::from(wait_for(&reported));
        assert_eq!(
            said.canonicalize().expect("a folder"),
            folder.canonicalize().expect("a folder"),
            "{args:?}"
        );
    }
}

#[test]
fn without_the_program_the_launcher_says_so_and_fails() {
    let copy = Copy::without_program();
    for args in [&["--version"][..], &["notes.md"]] {
        let output = copy.run(args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        let said = text(&output.stderr);
        assert!(said.starts_with("vireo: could not start "), "{said}");
        assert!(said.contains(&exe("vireo")), "{said}");
    }
}
