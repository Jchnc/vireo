//! End-to-end check against the native TypeScript, which is its own language server.
//!
//! Ignored by default because it needs TypeScript 7 installed where a folder without a
//! TypeScript of its own finds it, such as `npm install -g typescript`, and skips itself
//! otherwise. Run it with
//! `cargo test -p vireo-lsp --test typescript_native -- --ignored --nocapture`.

use std::fs;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use futures::executor::block_on;
use ropey::Rope;
use vireo_editor_core::Point;
use vireo_lsp::lsp_types::DiagnosticSeverity;
use vireo_lsp::{
    Folder, LanguageServer, LocalLauncher, ServerEvent, ServerOptions, ServerRegistry,
    hover_markdown,
};

const TIMEOUT: Duration = Duration::from_secs(60);

const SOURCE: &str = "/** Adds two numbers. */
export function add(a: number, b: number): number {
  return a + b;
}

const total: number = add(1, 2);
const wrong: string = add(3, 4);
const items = [total];
items.
";

#[test]
#[ignore = "needs TypeScript 7"]
fn hover_completion_and_diagnostics() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let Ok(config) = ServerRegistry::builtin().find_in(
        "TypeScript",
        &Folder {
            root,
            trusted: true,
            editor_services: None,
        },
    ) else {
        eprintln!("no TypeScript server installed, skipped");
        return;
    };
    if config.name != "tsgo" {
        eprintln!("{} is not the native TypeScript, skipped", config.name);
        return;
    }
    eprintln!("{} {:?}", config.command.display(), config.args);
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions": {"strict": true, "target": "es2022", "module": "esnext"}}"#,
    )
    .expect("write");
    let main = root.join("main.ts");
    fs::write(&main, SOURCE).expect("write");
    let rope = Rope::from_str(SOURCE);

    let (events, received) = mpsc::channel();
    // The native TypeScript answers for its diagnostics when it is asked, and publishes none.
    let options = ServerOptions {
        pull_diagnostics: true,
        ..ServerOptions::default()
    };
    let server =
        LanguageServer::start_with_options(&LocalLauncher, &config, root, options, move |event| {
            let _ = events.send(event);
        })
        .expect("starts");
    server
        .did_open(&main, "typescript", 1, &rope)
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
    let mismatch = reported
        .iter()
        .find(|diagnostic| diagnostic.range.start.line == 6)
        .expect("the string that is a number is reported");
    assert_eq!(mismatch.severity, Some(DiagnosticSeverity::ERROR));
    assert!(mismatch.message.contains("not assignable"), "{mismatch:?}");

    let hover = block_on(server.hover(&main, &rope, Point { row: 5, column: 7 }))
        .expect("hover answers")
        .expect("hover has content");
    let text = hover_markdown(hover.contents);
    eprintln!("hover: {text}");
    assert!(text.contains("const total: number"), "{text}");

    let signature = block_on(server.hover(&main, &rope, Point { row: 5, column: 23 }))
        .expect("hover answers")
        .expect("hover has content");
    let text = hover_markdown(signature.contents);
    assert!(
        text.contains("function add(a: number, b: number): number"),
        "{text}"
    );
    assert!(text.contains("Adds two numbers."), "{text}");

    let completion =
        block_on(server.completion(&main, &rope, Point { row: 8, column: 6 }, Some('.')))
            .expect("completion answers");
    let labels: Vec<&str> = completion
        .items
        .iter()
        .map(|item| item.label.as_str())
        .collect();
    assert!(
        labels.contains(&"push") && labels.contains(&"map"),
        "{labels:?}"
    );

    server.shutdown();
}
