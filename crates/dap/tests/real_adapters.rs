//! Sessions against real debug adapters, which are not part of the normal test run: they need
//! the adapters on the machine and take seconds each. Run them with
//! `cargo test -p vireo-dap --test real_adapters -- --ignored --test-threads 1`, and name the
//! adapters with environment variables:
//!
//! - `VIREO_TEST_DEBUGPY`: a folder that has `debugpy`, put on the `PYTHONPATH`; not needed
//!   when `python` imports it already.
//! - `VIREO_TEST_CODELLDB`: the `codelldb` executable.
//! - `VIREO_TEST_RECORD`: a folder that receives the transcript of each session as
//!   `<name>.jsonl`, which `tests/fixtures/transcripts` keeps in a trimmed form that
//!   `tests/transcripts.rs` replays.
//!
//! A session whose adapter is not named is skipped, and says so.

mod support;

use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use support::{Run, SCENARIOS, Scenario, attach_and_pause};
use vireo_dap::{AdapterCommand, Client, Connection, Direction, LogSink};

const APP: &str = include_str!("fixtures/app.py");
const SPIN: &str = include_str!("fixtures/spin.py");
const DEMO: &str = include_str!("fixtures/demo.rs");

/// A log that writes the traffic to the folder `VIREO_TEST_RECORD` names, if it does.
fn recorder(name: &str) -> LogSink {
    let file = std::env::var_os("VIREO_TEST_RECORD").map(|folder| {
        let folder = PathBuf::from(folder);
        fs::create_dir_all(&folder).expect("a folder for transcripts");
        folder.join(format!("{name}.jsonl"))
    });
    if let Some(file) = &file {
        fs::write(file, "").expect("an empty transcript");
    }
    let lines = Arc::new(Mutex::new(String::new()));
    Arc::new(move |direction, text| {
        let Some(file) = &file else {
            return;
        };
        let from = match direction {
            Direction::Sent => "sent",
            Direction::Received => "received",
            Direction::AdapterError => "stderr",
        };
        let message = serde_json::from_str::<Value>(text).unwrap_or_else(|_| json!(text));
        let line = json!({"from": from, "message": message}).to_string();
        let mut written = lines.lock().expect("the transcript");
        written.push_str(&line);
        written.push('\n');
        let _ = fs::write(file, written.as_bytes());
    })
}

fn debugpy() -> Option<AdapterCommand> {
    let python = which::which("python").ok()?;
    let env: Vec<(String, String)> = std::env::var("VIREO_TEST_DEBUGPY")
        .map(|folder| ("PYTHONPATH".to_owned(), folder))
        .into_iter()
        .collect();
    let found = Command::new(&python)
        .args(["-c", "import debugpy"])
        .envs(env.iter().map(|(name, value)| (name, value)))
        .status()
        .is_ok_and(|status| status.success());
    found.then(|| AdapterCommand {
        program: python,
        args: vec!["-m".to_owned(), "debugpy.adapter".to_owned()],
        cwd: None,
        env,
        connection: Connection::Stdio,
    })
}

fn codelldb() -> Option<AdapterCommand> {
    let program = PathBuf::from(std::env::var_os("VIREO_TEST_CODELLDB")?);
    Some(AdapterCommand {
        program,
        args: vec!["--port".to_owned(), "{port}".to_owned()],
        cwd: None,
        env: Vec::new(),
        connection: Connection::Tcp,
    })
}

/// A folder with the sample programs, the Rust one built.
fn workspace(with_rust: bool) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("a folder");
    fs::write(folder.path().join("app.py"), APP).expect("app.py");
    fs::write(folder.path().join("spin.py"), SPIN).expect("spin.py");
    if with_rust {
        let source = folder.path().join("main.rs");
        fs::write(&source, DEMO).expect("main.rs");
        let built = Command::new("rustc")
            .args(["-g", "-C", "opt-level=0", "-o"])
            .arg(folder.path().join("demo.exe"))
            .arg(&source)
            .status()
            .expect("rustc");
        assert!(built.success());
    }
    folder
}

/// Runs the scenarios that need `adapter`, which `command` starts.
fn run_scenarios(adapter: &str, command: Option<AdapterCommand>) {
    let Some(command) = command else {
        eprintln!("skipped: {adapter} is not available");
        return;
    };
    let folder = workspace(adapter == "codelldb");
    for Scenario { name, plan, drive } in SCENARIOS {
        if !name.starts_with(adapter) {
            continue;
        }
        eprintln!("running {name}");
        let connected = Client::spawn(&command, Some(recorder(name)));
        let run = Run::begin(connected.expect("the adapter starts"), plan(folder.path()));
        drive(run, folder.path());
    }
}

#[test]
#[ignore = "needs debugpy"]
fn python_sessions_with_debugpy() {
    run_scenarios("debugpy", debugpy());
}

#[test]
#[ignore = "needs CodeLLDB"]
fn rust_session_with_codelldb() {
    run_scenarios("codelldb", codelldb());
}

/// A program that ends with the test, however it ends.
struct Kill(Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

#[test]
#[ignore = "needs debugpy"]
fn python_attach_to_a_waiting_program_and_leave_it_running() {
    let Some(command) = debugpy() else {
        eprintln!("skipped: debugpy is not available");
        return;
    };
    let folder = workspace(false);
    let mut program = Kill(
        Command::new(&command.program)
            .args([
                "-m",
                "debugpy",
                "--listen",
                "127.0.0.1:5691",
                "--wait-for-client",
            ])
            .arg(folder.path().join("spin.py"))
            .envs(command.env.iter().map(|(name, value)| (name, value)))
            .spawn()
            .expect("the program starts"),
    );
    std::thread::sleep(Duration::from_secs(5));
    let connected = Client::connect_tcp("127.0.0.1", 5691, Some(recorder("debugpy-attach")));
    let mut run = attach_and_pause(connected.expect("a connection"), folder.path());
    // Leaving an attached session does not end the program.
    run.client.close(false);
    let _ = run.until(|event| matches!(event, vireo_dap::Event::AdapterExited { .. }));
    std::thread::sleep(Duration::from_millis(500));
    assert!(program.0.try_wait().expect("a status").is_none());
}
