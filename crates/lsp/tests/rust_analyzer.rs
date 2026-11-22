//! End-to-end check against a real rust-analyzer.
//!
//! Ignored by default because it needs rust-analyzer installed and takes a
//! few seconds: `cargo test -p vireo-lsp --test rust_analyzer -- --ignored`.

use std::fs;
use std::sync::mpsc;
use std::time::Duration;

use futures::executor::block_on;
use ropey::Rope;
use vireo_editor_core::Point;
use vireo_lsp::lsp_types::HoverContents;
use vireo_lsp::{LanguageServer, ServerEvent, ServerRegistry};

const TIMEOUT: Duration = Duration::from_secs(120);

#[test]
#[ignore = "needs rust-analyzer"]
fn diagnostics_hover_completion_and_definition() {
    let config = ServerRegistry::builtin()
        .find("Rust")
        .expect("rust-analyzer is installed");
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("write");
    fs::create_dir(root.join("src")).expect("mkdir");
    let main = root.join("src").join("main.rs");
    let text = "fn helper() -> u32 { 1 }\n\nfn main() {\n    let value: u32 = \"text\";\n    helper();\n    let v = Vec::<u8>::new();\n    v.\n}\n";
    fs::write(&main, text).expect("write");
    let rope = Rope::from_str(text);

    let (events, received) = mpsc::channel();
    let server = LanguageServer::start(&config, root, move |event| {
        let _ = events.send(event);
    })
    .expect("starts");
    server.did_open(&main, "rust", 1, &rope).expect("opens");

    // Syntax errors come first; the type mismatch follows once the crate
    // has been analyzed.
    loop {
        match received.recv_timeout(TIMEOUT).expect("diagnostics arrive") {
            ServerEvent::Diagnostics { diagnostics, .. }
                if diagnostics.iter().any(|d| d.range.start.line == 3) =>
            {
                break;
            }
            ServerEvent::Exited { status } => panic!("server exited: {status:?}"),
            _ => {}
        }
    }

    let hover = block_on(server.hover(&main, &rope, Point { row: 4, column: 6 }))
        .expect("hover answers")
        .expect("hover has content");
    let HoverContents::Markup(markup) = hover.contents else {
        panic!("markdown hover expected");
    };
    assert!(
        markup.value.contains("fn helper() -> u32"),
        "{}",
        markup.value
    );

    let definition = block_on(server.definition(&main, &rope, Point { row: 4, column: 6 }))
        .expect("definition answers");
    assert_eq!(definition.first().map(|l| l.range.start.line), Some(0));

    let completion =
        block_on(server.completion(&main, &rope, Point { row: 6, column: 6 }, Some('.')))
            .expect("completion answers");
    assert!(
        completion
            .items
            .iter()
            .any(|item| item.label.starts_with("push")),
        "{:?}",
        completion
            .items
            .iter()
            .map(|item| &item.label)
            .collect::<Vec<_>>()
    );

    server.shutdown();
}
