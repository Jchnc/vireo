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
    let reported = loop {
        match received.recv_timeout(TIMEOUT).expect("diagnostics arrive") {
            ServerEvent::Diagnostics { diagnostics, .. }
                if diagnostics.iter().any(|d| d.range.start.line == 3) =>
            {
                break diagnostics;
            }
            ServerEvent::Exited { status, stderr } => {
                panic!("server exited: {status:?} {stderr:?}")
            }
            _ => {}
        }
    };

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

    let references = block_on(server.references(&main, &rope, Point { row: 0, column: 3 }))
        .expect("references answer");
    let rows: Vec<u32> = references.iter().map(|l| l.range.start.line).collect();
    assert!(rows.contains(&0) && rows.contains(&4), "{rows:?}");

    let renamed = block_on(server.rename(&main, &rope, Point { row: 0, column: 3 }, "assist"))
        .expect("rename answers");
    let edits: usize = renamed.iter().map(|file| file.edits.len()).sum();
    assert_eq!(edits, 2, "{renamed:?}");
    assert!(
        renamed
            .iter()
            .flat_map(|file| &file.edits)
            .all(|edit| edit.new_text == "assist")
    );

    // The file has a syntax error, which formatters may refuse; only the
    // round trip is checked.
    block_on(server.formatting(&main, 4, true)).expect("formatting answers");

    // The mismatched string literal can be fixed by the server.
    let on_line: Vec<_> = reported
        .into_iter()
        .filter(|d| d.range.start.line == 3)
        .collect();
    let actions = block_on(server.code_actions(
        &main,
        &rope,
        Point { row: 3, column: 21 }..Point { row: 3, column: 21 },
        on_line,
    ))
    .expect("code actions answer");
    assert!(!actions.is_empty(), "no code actions offered");

    server.shutdown();
}
