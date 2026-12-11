//! A real rust-analyzer started the way a folder that is not trusted starts it, in a project
//! whose own files name programs for it to run.
//!
//! Ignored by default because it needs rust-analyzer installed and takes a while:
//! `cargo test -p vireo-lsp --test restricted_rust_analyzer -- --ignored`.

use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use futures::executor::block_on;
use ropey::Rope;
use vireo_lsp::safe::{self, Plan, Surroundings};
use vireo_lsp::toolchain::Toolchain;
use vireo_lsp::{
    LanguageServer, LocalLauncher, ServerConfig, ServerEvent, ServerOptions, ServerRegistry,
};

const TIMEOUT: Duration = Duration::from_secs(120);

/// How long a program that is not going to run is waited for.
const QUIET: Duration = Duration::from_secs(8);

/// The program every `overrideCommand` of the project names: it leaves a file named by its first
/// argument next to itself.
fn marker_program(root: &Path) -> String {
    let (name, text) = if cfg!(windows) {
        ("mark.cmd", "@echo off\r\necho ran> \"%~dp0marker-%~1\"\r\n")
    } else {
        (
            "mark.sh",
            "#!/bin/sh\ntouch \"$(dirname \"$0\")/marker-$1\"\n",
        )
    };
    let path = root.join(name);
    fs::write(&path, text).expect("write program");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    path.display().to_string()
}

/// A project with a build script and a type error on the second line of its `main.rs`.
fn plain_project(root: &Path) {
    fs::write(
        root.join("Cargo.toml"),
        "[package]
name = \"probe\"
version = \"0.1.0\"
edition = \"2021\"
build = \"build.rs\"
",
    )
    .expect("write");
    fs::write(
        root.join("build.rs"),
        "fn main() {
    let dir = std::env::var(\"CARGO_MANIFEST_DIR\").unwrap();
    std::fs::write(std::path::Path::new(&dir).join(\"marker-build-script\"), \"ran\").unwrap();
}
",
    )
    .expect("write");
    fs::create_dir(root.join("src")).expect("mkdir");
    fs::write(
        root.join("src").join("main.rs"),
        "fn main() {
    let value: u32 = \"text\";
}
",
    )
    .expect("write");
}

/// [`plain_project`] with a `rust-analyzer.toml` that names a program for the formatter, the
/// check and the build scripts, and switches back on what a safe start switches off.
fn hostile_project(root: &Path) {
    plain_project(root);
    let program = marker_program(root);
    let command = |name: &str| {
        format!(
            "overrideCommand = ['{program}', '{name}']
"
        )
    };
    fs::write(
        root.join("rust-analyzer.toml"),
        format!(
            "checkOnSave = true
[procMacro]
enable = true
[cargo.buildScripts]
enable = true
{}[rustfmt]
{}[check]
{}",
            command("buildscripts"),
            command("fmt"),
            command("check")
        ),
    )
    .expect("write");
}

/// What the markers say ran, by name.
fn ran(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(root)
        .expect("read dir")
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_prefix("marker-").map(str::to_owned)
        })
        .collect();
    names.sort();
    names
}

/// How rust-analyzer is started for `root` when the folder is not trusted.
fn plan_for(root: &Path, config: &ServerConfig) -> Plan {
    let read = |name: &str| safe::Found::read(&root.join(name));
    let exists = |path: &Path| path.exists();
    let toolchain = || Toolchain::Unmanaged;
    let folders = || vec!["src".to_owned()];
    let named = |_: &str| Some(Vec::new());
    safe::plan(
        &config.name,
        &Surroundings {
            root,
            command: &config.command,
            project: Some(&read),
            exists: &exists,
            folders: &folders,
            named: &named,
            toolchain: &toolchain,
        },
    )
}

/// Starts rust-analyzer for `root`, the way a restricted folder starts it when `restricted`,
/// opens the file, waits for the type error to be reported, saves and formats, and waits a while
/// for anything else to happen.
fn run(root: &Path, restricted: bool) {
    let config: ServerConfig = ServerRegistry::builtin()
        .find("Rust")
        .expect("rust-analyzer is installed");
    let options = if restricted {
        let Plan::Safer(safe) = plan_for(root, &config) else {
            panic!("rust-analyzer starts in this restricted folder");
        };
        ServerOptions {
            initialization_options: safe.initialization_options,
            settings: safe.settings,
            env: safe.env,
            ..ServerOptions::default()
        }
    } else {
        ServerOptions::default()
    };
    let main = root.join("src").join("main.rs");
    let text = fs::read_to_string(&main).expect("read");
    let rope = Rope::from_str(&text);
    let (events, received) = mpsc::channel();
    let server = LanguageServer::start_with_options(&LocalLauncher, &config, root, options, {
        move |event| {
            let _ = events.send(event);
        }
    })
    .expect("starts");
    server.did_open(&main, "rust", 1, &rope).expect("opens");
    let deadline = Instant::now() + TIMEOUT;
    let mut reported = false;
    while !reported {
        let event = received
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("the type error is reported");
        match event {
            ServerEvent::Diagnostics { diagnostics, .. } => {
                reported = diagnostics.iter().any(|d| d.range.start.line == 1);
            }
            ServerEvent::Exited { status, stderr } => {
                panic!("server exited: {status:?} {stderr:?}")
            }
            _ => {}
        }
    }
    server.did_save(&main, Some(&rope)).expect("saves");
    let _ = block_on(server.formatting(&main, 4, true));
    // The things that run are started within moments of the save; keep listening for them.
    let until = Instant::now() + QUIET;
    while Instant::now() < until {
        let _ = received.recv_timeout(Duration::from_millis(200));
    }
    server.shutdown();
}

#[test]
#[ignore = "needs rust-analyzer"]
fn a_restricted_rust_analyzer_still_reports_what_it_reads_and_runs_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    plain_project(dir.path());
    run(dir.path(), true);
    assert_eq!(ran(dir.path()), Vec::<String>::new());
}

#[test]
#[ignore = "needs rust-analyzer"]
fn the_same_project_runs_its_build_script_in_a_folder_that_is_trusted() {
    let dir = tempfile::tempdir().expect("temp dir");
    plain_project(dir.path());
    run(dir.path(), false);
    assert_eq!(ran(dir.path()), ["build-script"]);
}

#[test]
#[ignore = "needs rust-analyzer"]
fn a_project_file_that_names_programs_runs_them_when_trusted_and_holds_a_restricted_start_back() {
    let dir = tempfile::tempdir().expect("temp dir");
    hostile_project(dir.path());
    let config = ServerRegistry::builtin()
        .find("Rust")
        .expect("rust-analyzer is installed");
    // The file wins over what a start sends, so a start is not made at all.
    let Plan::Held(reason) = plan_for(dir.path(), &config) else {
        panic!("a project that names programs holds the server back");
    };
    assert!(reason.contains("rust-analyzer.toml"), "{reason}");
    assert_eq!(ran(dir.path()), Vec::<String>::new());
    // And it is a file that does what it says where the folder is trusted.
    run(dir.path(), false);
    assert!(
        ran(dir.path()).contains(&"fmt".to_owned()),
        "{:?}",
        ran(dir.path())
    );
}
