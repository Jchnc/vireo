//! End-to-end check against a real PowerShell Editor Services.
//!
//! Ignored by default because it needs the release archive of the server unpacked, and a
//! PowerShell to run it with, and takes a few seconds to load it. It looks where the editor does,
//! and in the folder named by `VIREO_POWERSHELL_EDITOR_SERVICES` first; it skips itself when
//! there is none. Run it with
//! `cargo test -p vireo-lsp --test powershell_editor_services -- --ignored --nocapture`.

use std::fs;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use futures::executor::block_on;
use ropey::Rope;
use vireo_editor_core::Point;
use vireo_lsp::lsp_types::DiagnosticSeverity;
use vireo_lsp::{
    Folder, LanguageServer, LocalLauncher, ServerEvent, ServerOptions, ServerRegistry,
    hover_markdown, powershell,
};

const TIMEOUT: Duration = Duration::from_secs(90);

const SOURCE: &str = "function Get-Thing{
param($a)
if($a){\"x\"}
}
Get-Th
$x=1+2
";

#[test]
#[ignore = "needs PowerShell Editor Services"]
fn diagnostics_hover_completion_and_formatting() {
    let named = std::env::var_os("VIREO_POWERSHELL_EDITOR_SERVICES").map(PathBuf::from);
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let Ok(config) = ServerRegistry::builtin().find_in(
        "PowerShell",
        &Folder {
            root,
            trusted: true,
            editor_services: named.as_deref(),
        },
    ) else {
        eprintln!("no PowerShell Editor Services installed, skipped");
        return;
    };
    eprintln!("{} {:?}", config.command.display(), config.args);
    let main = root.join("main.ps1");
    fs::write(&main, SOURCE).expect("write");
    let rope = Rope::from_str(SOURCE);

    let (events, received) = mpsc::channel();
    let options = ServerOptions {
        settings: Some(powershell::settings()),
        ..ServerOptions::default()
    };
    let server =
        LanguageServer::start_with_options(&LocalLauncher, &config, root, options, move |event| {
            let _ = events.send(event);
        })
        .expect("starts");
    server
        .did_open(&main, powershell::LANGUAGE_ID, 1, &rope)
        .expect("opens");

    let deadline = Instant::now() + TIMEOUT;
    let reported = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match received.recv_timeout(left).expect("diagnostics arrive") {
            ServerEvent::Diagnostics { diagnostics, .. } if !diagnostics.is_empty() => {
                break diagnostics;
            }
            ServerEvent::Exited { status, stderr } => {
                panic!("server exited: {status:?} {stderr:?}")
            }
            _ => {}
        }
    };
    eprintln!("diagnostics: {reported:#?}");
    let unused = reported
        .iter()
        .find(|diagnostic| diagnostic.range.start.line == 5)
        .expect("the variable that is never read is reported");
    assert_eq!(unused.severity, Some(DiagnosticSeverity::WARNING));
    assert_eq!(unused.source.as_deref(), Some("PSScriptAnalyzer"));

    let hover = block_on(server.hover(&main, &rope, Point { row: 0, column: 10 }))
        .expect("hover answers")
        .expect("hover has content");
    let text = hover_markdown(hover.contents);
    eprintln!("hover: {text}");
    assert!(text.contains("Get-Thing"), "{text}");

    let completion = block_on(server.completion(&main, &rope, Point { row: 4, column: 6 }, None))
        .expect("completion answers");
    let labels: Vec<&str> = completion
        .items
        .iter()
        .map(|item| item.label.as_str())
        .collect();
    assert!(labels.contains(&"Get-Thing"), "{labels:?}");

    let edits = block_on(server.formatting(&main, 4, true)).expect("formatting answers");
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(
        edits[0].new_text.replace("\r\n", "\n"),
        "function Get-Thing {\n    param($a)\n    if ($a) { \"x\" }\n}\nGet-Th\n$x = 1 + 2\n"
    );

    server.shutdown();
}
