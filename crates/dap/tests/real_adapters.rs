//! Sessions against real debug adapters, which are not part of the normal test run: they need
//! the adapters on the machine and take seconds each. Run them with
//! `cargo test -p vireo-dap --test real_adapters -- --ignored --test-threads 1`, and name the
//! adapters with environment variables:
//!
//! - `VIREO_TEST_DEBUGPY`: a folder that has `debugpy`, put on the `PYTHONPATH`; not needed
//!   when `python` imports it already.
//! - `VIREO_TEST_CODELLDB`: the `codelldb` executable.
//! - `VIREO_TEST_LLDB_DAP`: the `lldb-dap` executable, of an LLVM or llvm-mingw distribution.
//! - `VIREO_TEST_JDTLS` and `VIREO_TEST_JAVA_DEBUG`: the folder an Eclipse JDT language server
//!   (`jdt-language-server-*.tar.gz`) is unpacked to, and the jar of the java-debug plugin
//!   (`com.microsoft.java.debug.plugin`), which run with the `java` of the `PATH`; the session
//!   starts as the editor does, through the language server.
//! - `VIREO_TEST_DELVE`: the `dlv` executable, when it is neither on the `PATH` nor in the `bin`
//!   folder of `GOPATH`; `go` has to be on the `PATH`, as Delve builds the programs it debugs.
//! - `VIREO_TEST_JSDEBUG`: js-debug's `dapDebugServer.js`, or the folder of a js-debug-dap
//!   release that holds it; Node has to be on the `PATH`.
//! - `VIREO_TEST_RECORD`: a folder that receives the transcript of each session as
//!   `<name>.jsonl`, and of each child session as `<name>.child<n>.jsonl`, which
//!   `tests/fixtures/transcripts` keeps in a trimmed form that `tests/transcripts.rs` replays.
//!   Keeping them takes `tests/fixtures/scrub.py`, which leaves no path of the machine in them.
//!
//! A session whose adapter is not named is skipped, and says so.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use regex::Regex;
use serde_json::{Value, json};
use support::{
    INSPECTOR_PORT, Options, Run, SCENARIOS, Scenario, attach_and_pause, node_attach_and_pause,
    plan, variable,
};
use vireo_dap::adapter;
use vireo_dap::protocol::Continue;
use vireo_dap::session::Plan;
use vireo_dap::{
    AdapterCommand, AdapterKind, Breakpoint, Breakpoints, Client, Connection, Direction, Events,
    LogSink,
};

const APP: &str = include_str!("fixtures/app.py");
const SPIN: &str = include_str!("fixtures/spin.py");
const DEMO: &str = include_str!("fixtures/demo.rs");
const APP_JS: &str = include_str!("fixtures/app.js");
const SPIN_JS: &str = include_str!("fixtures/spin.js");
const APP_TS: &str = include_str!("fixtures/app.ts");
const MAIN_GO: &str = include_str!("fixtures/go/main.go");
const MAIN_TEST_GO: &str = include_str!("fixtures/go/main_test.go");
const RUNTIME_APP: &str = include_str!("fixtures/runtime-app.ts");
const MATH_TEST_JS: &str = include_str!("fixtures/math.test.js");
const MAIN_JAVA: &str = include_str!("fixtures/Main.java");

/// What a recording keeps of the traffic, and how it keeps the machine out of it: the folder
/// of the sample programs becomes `${WORK}`, the folders the adapters are installed in become
/// folders of `C:\Users\dev`, and every other folder of a user's becomes that. Module lists, the
/// sources the adapter loaded, sockets, telemetry and what an adapter says of itself on its
/// error output are left out.
struct Scrub {
    /// What stands in the place of each folder, in the order they are replaced.
    folders: Vec<(Regex, String)>,
}

/// The folder of the person recording, as the environment and the temporary folder spell it:
/// the long name, and the short one that Windows gives a name with a space in it.
fn user_folders() -> Vec<String> {
    let mut folders: Vec<String> = ["USERPROFILE", "HOME"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .collect();
    let mut home = PathBuf::new();
    for part in std::env::temp_dir().components() {
        home.push(part);
        let user_folder = home
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name.eq_ignore_ascii_case("users"));
        if user_folder {
            folders.push(home.display().to_string());
            break;
        }
    }
    // The longest first, so that a folder is replaced whole.
    folders.sort_by_key(|folder| std::cmp::Reverse(folder.len()));
    folders
}

/// A pattern for the folder `path`, in either kind of slash and any case, as the adapters
/// that spell it their own way write it.
fn folder_pattern(path: &str) -> Regex {
    let parts: Vec<String> = path
        .split(['\\', '/'])
        .filter(|part| !part.is_empty())
        .map(regex::escape)
        .collect();
    Regex::new(&format!("(?i){}", parts.join(r"[\\/]+"))).expect("a pattern")
}

impl Scrub {
    fn new(work: &Path) -> Self {
        const HOME: &str = r"C:\Users\dev";
        let mut folders = vec![(
            folder_pattern(&work.display().to_string()),
            "${WORK}".to_owned(),
        )];
        for (variable, name) in [
            ("VIREO_TEST_JSDEBUG", "js-debug"),
            ("VIREO_TEST_DEBUGPY", "debugpy"),
        ] {
            if let Ok(folder) = std::env::var(variable) {
                folders.push((folder_pattern(&folder), format!(r"{HOME}\{name}")));
            }
        }
        for folder in user_folders() {
            folders.push((folder_pattern(&folder), HOME.to_owned()));
        }
        // Any other user's folder.
        let any = Regex::new(r#"(?i)[a-z]:[\\/]+users[\\/]+[^\\/"\s;]+"#).expect("a pattern");
        folders.push((any, HOME.to_owned()));
        Self { folders }
    }

    fn text(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for (folder, replacement) in &self.folders {
            text = folder
                .replace_all(&text, regex::NoExpand(replacement))
                .into_owned();
        }
        text
    }

    fn value(&self, value: &Value) -> Value {
        match value {
            Value::String(text) => json!(self.text(text)),
            Value::Array(items) => {
                Value::Array(items.iter().map(|item| self.value(item)).collect())
            }
            // `lldb-dap` adds statistics of the debugger to what it says, which are large and
            // change with every run.
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .filter(|(name, _)| !name.starts_with("$__lldb"))
                    .map(|(name, field)| (name.clone(), self.value(field)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// Whether the message is worth keeping.
    fn keeps(message: &Value) -> bool {
        let event = message["event"].as_str().unwrap_or_default();
        let telemetry = event == "output" && message["body"]["category"] == "telemetry";
        !matches!(event, "loadedSource" | "module" | "debugpySockets") && !telemetry
    }
}

/// The recording of a session, which is kept in the folder `VIREO_TEST_RECORD` names, if there
/// is one: a transcript for the connection it began with, and one for each child. Each message
/// is numbered by the order the connections said them in, which the replay keeps.
struct Recording {
    name: String,
    scrub: Arc<Scrub>,
    order: Arc<AtomicU64>,
}

impl Recording {
    fn new(name: &str, work: &Path) -> Self {
        Self {
            name: name.to_owned(),
            scrub: Arc::new(Scrub::new(work)),
            order: Arc::new(AtomicU64::new(0)),
        }
    }

    /// The log of the connection the session began with.
    fn log(&self) -> LogSink {
        self.log_of(&self.name)
    }

    /// How the session is run: its children are recorded, and the programs it asks the editor
    /// to run are run.
    fn options(&self) -> Options {
        let (name, scrub, order) = (self.name.clone(), self.scrub.clone(), self.order.clone());
        let children = Self { name, scrub, order };
        Options {
            logs: Box::new(move |child| {
                Some(children.log_of(&format!("{}.child{child}", children.name)))
            }),
            run_programs: true,
        }
    }

    /// A log that writes the traffic to the transcript `file`.
    fn log_of(&self, file: &str) -> LogSink {
        let file = std::env::var_os("VIREO_TEST_RECORD").map(|folder| {
            let folder = PathBuf::from(folder);
            fs::create_dir_all(&folder).expect("a folder for transcripts");
            folder.join(format!("{file}.jsonl"))
        });
        if let Some(file) = &file {
            fs::write(file, "").expect("an empty transcript");
        }
        let (scrub, order) = (self.scrub.clone(), self.order.clone());
        let shares_streams = ["codelldb", "delve"]
            .iter()
            .any(|adapter| self.name.starts_with(adapter));
        let lines = Arc::new(Mutex::new(String::new()));
        Arc::new(move |direction, text| {
            let Some(file) = &file else {
                return;
            };
            let (from, message) = match direction {
                Direction::Sent => ("sent", serde_json::from_str::<Value>(text).ok()),
                Direction::Received => ("received", serde_json::from_str::<Value>(text).ok()),
                // What the program prints on the streams it shares with `CodeLLDB` and Delve, which
                // Vireo reads as output.
                Direction::AdapterError if shares_streams => (
                    "received",
                    Some(json!({"type": "event", "event": "output",
                        "body": {"category": "stdout", "output": format!("{text}
")}})),
                ),
                Direction::AdapterError => return,
            };
            let Some(message) = message else {
                return;
            };
            if !Scrub::keeps(&message) {
                return;
            }
            let mut written = lines.lock().expect("the transcript");
            let n = order.fetch_add(1, Ordering::SeqCst);
            let line = json!({"n": n, "from": from, "message": scrub.value(&message)});
            written.push_str(&line.to_string());
            written.push('\n');
            let _ = fs::write(file, written.as_bytes());
        })
    }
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

fn lldb_dap() -> Option<AdapterCommand> {
    let program = PathBuf::from(std::env::var_os("VIREO_TEST_LLDB_DAP")?);
    Some(AdapterCommand {
        program,
        args: Vec::new(),
        cwd: None,
        env: Vec::new(),
        connection: Connection::Stdio,
    })
}

/// Delve, when `go` is there to build the programs it runs.
fn delve() -> Option<AdapterCommand> {
    which::which("go").ok()?;
    let configured = std::env::var_os("VIREO_TEST_DELVE").map(PathBuf::from);
    adapter::find(AdapterKind::Delve, configured.as_deref())
        .ok()
        .map(|found| found.command)
}

fn js_debug() -> Option<AdapterCommand> {
    let script = PathBuf::from(std::env::var_os("VIREO_TEST_JSDEBUG")?);
    adapter::find(AdapterKind::JsDebug, Some(&script))
        .ok()
        .map(|found| found.command)
}

/// A folder with the sample programs, the Rust one built.
fn workspace(with_rust: bool) -> tempfile::TempDir {
    // Under the long spelling of the temporary folder: some adapters complain of the short one
    // that Windows gives a name with a space in it.
    let temp = fs::canonicalize(std::env::temp_dir()).expect("the temporary folder");
    let temp = temp.to_string_lossy();
    let temp = PathBuf::from(temp.strip_prefix(r"\\?\").unwrap_or(&temp));
    let folder = tempfile::tempdir_in(temp).expect("a folder");
    fs::write(folder.path().join("app.py"), APP).expect("app.py");
    fs::write(folder.path().join("spin.py"), SPIN).expect("spin.py");
    fs::write(folder.path().join("app.js"), APP_JS).expect("app.js");
    fs::write(folder.path().join("spin.js"), SPIN_JS).expect("spin.js");
    fs::write(folder.path().join("app.ts"), APP_TS).expect("app.ts");
    fs::write(folder.path().join("go.mod"), "module demo\n\ngo 1.21\n").expect("go.mod");
    fs::write(folder.path().join("runtime-app.ts"), RUNTIME_APP).expect("runtime-app.ts");
    fs::write(folder.path().join("math.test.js"), MATH_TEST_JS).expect("math.test.js");
    fs::write(folder.path().join("main.go"), MAIN_GO).expect("main.go");
    fs::write(folder.path().join("main_test.go"), MAIN_TEST_GO).expect("main_test.go");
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

const DEMO_JAVA: &str = include_str!("fixtures/Demo.java");
const GREETER_KT: &str = include_str!("fixtures/Greeter.kt");

/// A connection to Vireo's own debugger of the Java virtual machine, which runs on a thread of
/// this test where Vireo runs it as a process of its own.
fn jvm_connection(log: LogSink) -> (Client, Events) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("the client");
        let input = stream.try_clone().expect("a clone");
        vireo_jvm::adapter::serve(input, stream);
    });
    Client::connect_tcp("127.0.0.1", port, Some(log)).expect("the adapter answers")
}

/// Runs the scenarios of `adapter` against the debugger of the Java virtual machine, once `compile`
/// has made the classes in the `out` folder of the sample programs.
fn run_jvm_scenarios(adapter: &str, compile: impl FnOnce(&Path)) {
    let folder = workspace(false);
    fs::write(folder.path().join("Demo.java"), DEMO_JAVA).expect("Demo.java");
    fs::write(folder.path().join("Greeter.kt"), GREETER_KT).expect("Greeter.kt");
    compile(folder.path());
    for Scenario { name, plan, drive } in SCENARIOS {
        if !name.starts_with(adapter) {
            continue;
        }
        eprintln!("running {name}");
        let recording = Recording::new(name, folder.path());
        let run = Run::begin_with(
            jvm_connection(recording.log()),
            plan(folder.path()),
            recording.options(),
        );
        drive(run, folder.path());
    }
}

#[test]
#[ignore = "needs a JDK"]
fn java_session_with_the_builtin_debugger() {
    let Some(jdk) = vireo_jvm::jdk::find(None, &vireo_jvm::jdk::Places::system())
        .filter(|jdk| jdk.javac().is_some())
    else {
        eprintln!("skipped: there is no JDK with a compiler");
        return;
    };
    run_jvm_scenarios("java-", |work| {
        let built = Command::new(jdk.javac().expect("javac"))
            .args(["-g", "-d"])
            .arg(work.join("out"))
            .arg(work.join("Demo.java"))
            .status()
            .expect("javac runs");
        assert!(built.success());
    });
}

#[test]
#[ignore = "needs a JDK and the Kotlin compiler (VIREO_TEST_KOTLIN)"]
fn kotlin_session_with_the_builtin_debugger() {
    let Some(home) = std::env::var_os("VIREO_TEST_KOTLIN").map(PathBuf::from) else {
        eprintln!("skipped: VIREO_TEST_KOTLIN is not set");
        return;
    };
    run_jvm_scenarios("kotlin-", |work| {
        let compiler = home.join("bin").join(if cfg!(windows) {
            "kotlinc.bat"
        } else {
            "kotlinc"
        });
        let built = Command::new(compiler)
            .arg(work.join("Greeter.kt"))
            .args(["-include-runtime", "-d"])
            .arg(work.join("out.jar"))
            .status()
            .expect("kotlinc runs");
        assert!(built.success());
    });
}

/// Runs the scenarios that need `adapter`, which `command` starts.
fn run_scenarios(adapter: &str, command: Option<AdapterCommand>) {
    let Some(command) = command else {
        eprintln!("skipped: {adapter} is not available");
        return;
    };
    let folder = workspace(adapter == "codelldb" || adapter == "lldbdap");
    for Scenario { name, plan, drive } in SCENARIOS {
        if !name.starts_with(adapter) {
            continue;
        }
        eprintln!("running {name}");
        let recording = Recording::new(name, folder.path());
        let connected = Client::spawn(&command, Some(recording.log()));
        let run = Run::begin_with(
            connected.expect("the adapter starts"),
            plan(folder.path()),
            recording.options(),
        );
        drive(run, folder.path());
    }
}

#[test]
#[ignore = "needs debugpy"]
fn python_sessions_with_debugpy() {
    run_scenarios("debugpy", debugpy());
}

#[test]
#[ignore = "needs js-debug and Node"]
fn node_sessions_with_js_debug() {
    run_scenarios("jsdebug", js_debug());
}

#[test]
#[ignore = "needs js-debug, Node and Deno"]
fn deno_session_with_js_debug() {
    if which::which("deno").is_err() {
        eprintln!("skipped: deno is not on the PATH");
        return;
    }
    run_scenarios("deno", js_debug());
}

#[test]
#[ignore = "needs CodeLLDB"]
fn rust_session_with_codelldb() {
    run_scenarios("codelldb", codelldb());
}

#[test]
#[ignore = "needs Delve and Go"]
fn go_sessions_with_delve() {
    run_scenarios("delve", delve());
}

#[test]
#[ignore = "needs lldb-dap"]
fn rust_session_with_lldb_dap() {
    run_scenarios("lldbdap", lldb_dap());
}

/// A program that ends with the test, however it ends.
struct Kill(Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

/// Tests of `unittest`, which a module run stops in as in any other code.
const CALC_TEST: &str = "import unittest\n\n\nclass CalcTest(unittest.TestCase):\n    def test_add(self):\n        left = 2\n        result = left + 3\n        self.assertEqual(result, 5)\n";

#[test]
#[ignore = "needs debugpy"]
fn a_python_module_is_run_and_stopped_in_as_the_tests_of_a_project_are() {
    let Some(command) = debugpy() else {
        eprintln!("skipped: debugpy is not available");
        return;
    };
    let folder = workspace(false);
    let test = folder.path().join("calc_test.py");
    fs::write(&test, CALC_TEST).expect("the tests");
    // The entry the window makes for the tests of `unittest`: a module with its arguments.
    let config: vireo_dap::LaunchConfig = serde_json::from_value(json!({
        "name": "Debug test_add", "adapter": "debugpy", "module": "unittest",
        "args": ["-v", "calc_test.CalcTest.test_add"], "cwd": folder.path(),
    }))
    .expect("a configuration");
    let arguments = config.arguments(AdapterKind::DebugPy).expect("arguments");
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(&test, Breakpoint::new(7));
    let recording = Recording::new("debugpy-module", folder.path());
    let mut run = Run::begin_with(
        Client::spawn(&command, Some(recording.log())).expect("the adapter starts"),
        plan("debugpy", arguments, breakpoints),
        recording.options(),
    );

    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!((top.line, top.name.as_str()), (7, "test_add"));
    let locals = run.locals(top.id, "locals");
    assert_eq!(variable(&locals, "left").value, "2");
    run.go::<Continue>(thread);
    run.terminates();
    assert!(run.output.contains("test_add"), "{}", run.output);
    assert!(run.output.contains("OK"), "{}", run.output);
    run.end();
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
    let connected = Client::connect_tcp(
        "127.0.0.1",
        5691,
        Some(Recording::new("debugpy-attach", folder.path()).log()),
    );
    let mut run = attach_and_pause(connected.expect("a connection"), folder.path());
    // Leaving an attached session does not end the program.
    run.root.close(false);
    let _ = run.until(|event| matches!(event, vireo_dap::Event::AdapterExited { .. }));
    std::thread::sleep(Duration::from_millis(500));
    assert!(program.0.try_wait().expect("a status").is_none());
}

#[test]
#[ignore = "needs js-debug and Node"]
fn node_attach_to_a_program_with_an_inspector_and_leave_it_running() {
    let Some(command) = js_debug() else {
        eprintln!("skipped: js-debug is not available");
        return;
    };
    let folder = workspace(false);
    let mut program = Kill(
        Command::new("node")
            .arg(format!("--inspect=127.0.0.1:{INSPECTOR_PORT}"))
            .arg(folder.path().join("spin.js"))
            .spawn()
            .expect("the program starts"),
    );
    std::thread::sleep(Duration::from_secs(2));
    let recording = Recording::new("jsdebug-attach", folder.path());
    let connected = Client::spawn(&command, Some(recording.log()));
    let run = node_attach_and_pause(
        connected.expect("the adapter starts"),
        folder.path(),
        recording.options(),
    );
    // Leaving an attached session does not end the program.
    run.root.close(false);
    std::thread::sleep(Duration::from_secs(1));
    assert!(program.0.try_wait().expect("a status").is_none());
}

/// What the end of the application does with an adapter that is being ended, and with one that
/// is not: neither is left running.
fn adapters_end_with_the_application(command: &AdapterCommand) {
    let (ending, _events) = Client::spawn(command, None).expect("the adapter starts");
    let (idle, _more) = Client::spawn(command, None).expect("the adapter starts");
    assert!(ending.is_running() && idle.is_running());
    // The window closes a moment after the session ended: the reaper has barely begun.
    ending.close(true);
    vireo_dap::end_adapters(Duration::from_secs(10));
    assert!(!ending.is_running(), "the adapter that was ending is left");
    assert!(
        !idle.is_running(),
        "the adapter of the open session is left"
    );
}

#[test]
#[ignore = "needs debugpy"]
fn debugpy_ends_with_the_application() {
    match debugpy() {
        Some(command) => adapters_end_with_the_application(&command),
        None => eprintln!("skipped: debugpy is not available"),
    }
}

#[test]
#[ignore = "needs js-debug and Node"]
fn js_debug_ends_with_the_application() {
    match js_debug() {
        Some(command) => adapters_end_with_the_application(&command),
        None => eprintln!("skipped: js-debug is not available"),
    }
}

#[test]
#[ignore = "needs CodeLLDB"]
fn codelldb_ends_with_the_application() {
    match codelldb() {
        Some(command) => adapters_end_with_the_application(&command),
        None => eprintln!("skipped: CodeLLDB is not available"),
    }
}

/// A Java program: a breakpoint in the method that three iterations call.
fn java_plan(work: &Path, arguments: Value) -> Plan {
    let source = work.join("src").join("Main.java");
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(&source, Breakpoint::new(3));
    plan("java", arguments, breakpoints)
}

/// Stops at each of the three calls, reads the argument and goes on, until the program ends
/// with what it prints.
fn java_session(mut run: Run) {
    for expected in 0..3 {
        let stop = run.stops("breakpoint");
        let thread = stop.thread_id.expect("a thread");
        let top = run.top(thread);
        assert_eq!(top.line, 3, "{top:?}");
        let argument = run.locals(top.id, "Local");
        assert_eq!(variable(&argument, "n").value, expected.to_string());
        run.go::<Continue>(thread);
    }
    run.terminates();
    assert!(run.output.contains("total 5"), "{}", run.output);
    run.end();
}

/// The Java language server and the plugin of the Java debugger, when they are named.
fn jdtls() -> Option<(PathBuf, PathBuf)> {
    let server = PathBuf::from(std::env::var_os("VIREO_TEST_JDTLS")?);
    let plugin = PathBuf::from(std::env::var_os("VIREO_TEST_JAVA_DEBUG")?);
    Some((server, plugin))
}

/// What the editor sends the language server to start a session, as the plugin answers it.
fn ask(server: &vireo_lsp::LanguageServer, command: &str, arguments: Vec<Value>) -> Value {
    let command = vireo_lsp::lsp_types::Command {
        title: String::new(),
        command: command.to_owned(),
        arguments: Some(arguments),
    };
    futures::executor::block_on(server.execute_command(command)).unwrap_or(Value::Null)
}

#[test]
#[ignore = "needs the Java language server, the java-debug plugin and a JDK"]
fn java_session_with_java_debug() {
    use vireo_dap::java;
    let Some((jdtls, plugin)) = jdtls() else {
        eprintln!("skipped: jdtls and the java-debug plugin are not available");
        return;
    };
    let folder = workspace(false);
    let root = folder.path();
    let source = root.join("src").join("Main.java");
    fs::create_dir_all(source.parent().expect("a folder")).expect("src");
    fs::write(&source, MAIN_JAVA).expect("Main.java");
    let launcher = fs::read_dir(jdtls.join("plugins"))
        .expect("the plugins of jdtls")
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name().is_some_and(|name| {
                name.to_string_lossy()
                    .starts_with("org.eclipse.equinox.launcher_")
            })
        })
        .expect("the launcher of jdtls");
    let os = if cfg!(windows) {
        "config_win"
    } else {
        "config_linux"
    };
    let config = vireo_lsp::ServerConfig {
        name: "jdtls".to_owned(),
        command: which::which("java").expect("java"),
        args: [
            "-Declipse.application=org.eclipse.jdt.ls.core.id1",
            "-Dosgi.bundles.defaultStartLevel=4",
            "-Declipse.product=org.eclipse.jdt.ls.core.product",
            "-Xmx1G",
            "--add-modules=ALL-SYSTEM",
            "--add-opens",
            "java.base/java.util=ALL-UNNAMED",
            "--add-opens",
            "java.base/java.lang=ALL-UNNAMED",
            "-jar",
            &launcher.display().to_string(),
            "-configuration",
            &jdtls.join(os).display().to_string(),
            "-data",
            &root.join(".jdtls").display().to_string(),
        ]
        .map(str::to_owned)
        .to_vec(),
        language_ids: vec!["java".to_owned()],
    };
    let server = vireo_lsp::LanguageServer::start_with_options(
        &vireo_lsp::LocalLauncher,
        &config,
        root,
        vireo_lsp::ServerOptions {
            initialization_options: Some(java::initialization_options(&plugin)),
            ..vireo_lsp::ServerOptions::default()
        },
        |_| {},
    )
    .expect("the language server starts");
    server
        .did_open(&source, "java", 1, &MAIN_JAVA.into())
        .expect("the file opens");
    // The language server answers with nothing until it has read the project.
    let folder_uri = vireo_lsp::uri_from_path(root).expect("a uri");
    let mut class = None;
    for _ in 0..60 {
        let answer = ask(
            &server,
            java::RESOLVE_MAIN_CLASS,
            vec![json!(folder_uri.as_str())],
        );
        class = java::pick_main_class(&java::main_classes(&answer), Some(&source), None)
            .expect("a class");
        if class.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    let class = class.expect("the language server lists the class with a main");
    let paths = java::class_paths(&ask(
        &server,
        java::RESOLVE_CLASSPATH,
        vec![json!(class.name), json!(class.project)],
    ))
    .expect("class paths");
    let port = java::session_port(&ask(&server, java::START_SESSION, Vec::new())).expect("a port");
    let launch: vireo_dap::LaunchConfig = serde_json::from_value(
        json!({"name": "Main", "adapter": "java", "mainClass": class.name, "cwd": root}),
    )
    .expect("a configuration");
    let arguments = launch
        .for_java_class(&class, &paths)
        .arguments(AdapterKind::JavaDebug)
        .expect("arguments");
    let connected = Client::connect_tcp("127.0.0.1", port, None).expect("the debug server answers");
    let run = Run::begin_with(connected, java_plan(root, arguments), Options::default());
    java_session(run);
    server.shutdown();
}
