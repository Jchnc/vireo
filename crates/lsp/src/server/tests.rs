use std::collections::{HashMap, VecDeque};

use futures::executor::block_on;
use lsp_types::ClientCapabilities;
use vireo_editor_core::{Buffer, Edit};

use super::*;
use crate::testing::{Fake, FakeOptions, Peer, fake_server};
use crate::uri::path_from_uri;

struct Harness {
    server: LanguageServer,
    fake: Fake,
    events: mpsc::Receiver<ServerEvent>,
}

impl Harness {
    // Shuts down cleanly and returns everything the server received, in order.
    fn finish(self) -> Vec<Value> {
        self.server.shutdown();
        self.fake.finish()
    }
}

fn root() -> PathBuf {
    std::env::temp_dir().join("vireo lsp root")
}

fn file(name: &str) -> PathBuf {
    root().join(name)
}

fn start_with(
    options: FakeOptions,
    on_message: impl FnMut(&Value, &mut Peer) + Send + 'static,
) -> Harness {
    let wiring = Wiring {
        local: true,
        ..Wiring::default()
    };
    start_wired(options, wiring, on_message)
}

fn start_wired(
    options: FakeOptions,
    wiring: Wiring,
    on_message: impl FnMut(&Value, &mut Peer) + Send + 'static,
) -> Harness {
    let (reader, writer, fake) = fake_server(options, on_message);
    let (sender, events) = mpsc::channel();
    let root = root();
    let root_uri = uri_from_path(&root).expect("root uri");
    let server =
        LanguageServer::connect("fake", reader, writer, wiring, &root_uri, &root, move |e| {
            let _ = sender.send(e);
        })
        .expect("connect");
    Harness {
        server,
        fake,
        events,
    }
}

fn start(
    capabilities: Value,
    on_message: impl FnMut(&Value, &mut Peer) + Send + 'static,
) -> Harness {
    start_with(FakeOptions::new(capabilities), on_message)
}

fn ignore(_: &Value, _: &mut Peer) {}

// Answers requests from per-method queues of canned results.
fn canned(answers: Vec<(&'static str, Vec<Value>)>) -> impl FnMut(&Value, &mut Peer) + Send {
    let mut answers: HashMap<&'static str, VecDeque<Value>> = answers
        .into_iter()
        .map(|(method, results)| (method, results.into()))
        .collect();
    move |message, peer| {
        let Some(method) = message["method"].as_str() else {
            return;
        };
        if message.get("id").is_some()
            && let Some(result) = answers.get_mut(method).and_then(VecDeque::pop_front)
        {
            peer.reply(message, result);
        }
    }
}

fn methods(messages: &[Value]) -> Vec<&str> {
    messages
        .iter()
        .filter_map(|message| message["method"].as_str())
        .collect()
}

fn point(row: usize, column: usize) -> Point {
    Point { row, column }
}

#[test]
fn handshake_sends_root_and_client_capabilities_then_initialized() {
    let harness = start(json!({}), ignore);
    let messages = harness.finish();
    assert_eq!(
        methods(&messages),
        ["initialize", "initialized", "shutdown", "exit"]
    );
    let params = &messages[0]["params"];
    let root_uri = uri_from_path(&root()).expect("uri");
    assert_eq!(params["rootUri"], root_uri.as_str());
    assert!(root_uri.as_str().contains("%20"));
    assert_eq!(params["workspaceFolders"][0]["uri"], root_uri.as_str());
    assert_eq!(params["workspaceFolders"][0]["name"], "vireo lsp root");
    assert_eq!(params["processId"], std::process::id());
    assert_eq!(
        params["capabilities"]["general"]["positionEncodings"],
        json!(["utf-8", "utf-16"])
    );
}

#[test]
fn the_options_a_server_starts_with_go_in_its_handshake() {
    let wiring = Wiring {
        local: true,
        options: ServerOptions {
            initialization_options: Some(json!({"bundles": ["java-debug.jar"]})),
            ..ServerOptions::default()
        },
        ..Wiring::default()
    };
    let harness = start_wired(FakeOptions::new(json!({})), wiring, ignore);
    let messages = harness.finish();
    assert_eq!(
        messages[0]["params"]["initializationOptions"],
        json!({"bundles": ["java-debug.jar"]})
    );
    // Without any, the handshake has none.
    let plain = start(json!({}), ignore).finish();
    assert!(plain[0]["params"].get("initializationOptions").is_none());
}

#[test]
fn a_request_for_configuration_gets_the_settings_of_its_sections() {
    let (answered, answer) = mpsc::channel();
    let wiring = Wiring {
        local: true,
        options: ServerOptions {
            settings: Some(json!({"toml": {"schema": {"enabled": true}}, "other": 1})),
            ..ServerOptions::default()
        },
        ..Wiring::default()
    };
    let harness = start_wired(FakeOptions::new(json!({})), wiring, move |message, peer| {
        if message["method"] == "initialized" {
            peer.send(&json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "workspace/configuration",
                "params": {"items": [
                    {"section": "toml"},
                    {"section": "toml.schema.enabled"},
                    {"section": "missing"},
                    {},
                ]},
            }));
        } else if message["id"] == 9 {
            let _ = answered.send(message["result"].clone());
        }
    });
    let result = answer
        .recv_timeout(Duration::from_secs(10))
        .expect("answer");
    assert_eq!(
        result,
        json!([
            {"schema": {"enabled": true}},
            true,
            null,
            {"toml": {"schema": {"enabled": true}}, "other": 1},
        ])
    );
    harness.finish();
}

#[test]
fn settings_are_also_pushed_to_servers_that_wait_to_be_told() {
    let wiring = Wiring {
        local: true,
        options: ServerOptions {
            settings: Some(json!({"json": {"schemas": []}})),
            ..ServerOptions::default()
        },
        ..Wiring::default()
    };
    let harness = start_wired(FakeOptions::new(json!({})), wiring, ignore);
    let messages = harness.finish();
    let pushed = messages
        .iter()
        .find(|message| message["method"] == "workspace/didChangeConfiguration")
        .expect("the settings were pushed");
    assert_eq!(
        pushed["params"]["settings"],
        json!({"json": {"schemas": []}})
    );
    // Only after the server was told it may start.
    let order: Vec<&str> = messages
        .iter()
        .filter_map(|m| m["method"].as_str())
        .collect();
    assert!(
        order.iter().position(|m| *m == "initialized")
            < order
                .iter()
                .position(|m| *m == "workspace/didChangeConfiguration")
    );
    // A server with none is not sent any.
    let plain = start(json!({}), ignore).finish();
    assert!(
        plain
            .iter()
            .all(|m| m["method"] != "workspace/didChangeConfiguration")
    );
}

#[test]
fn new_settings_replace_the_old_and_are_pushed_to_the_running_server() {
    let (answered, answer) = mpsc::channel();
    let wiring = Wiring {
        local: true,
        options: ServerOptions {
            settings: Some(json!({"json": {"schemas": ["old"]}})),
            ..ServerOptions::default()
        },
        ..Wiring::default()
    };
    let harness = start_wired(FakeOptions::new(json!({})), wiring, move |message, peer| {
        if message["method"] == "workspace/didChangeConfiguration"
            && message["params"]["settings"]["json"]["schemas"] == json!(["new"])
        {
            peer.send(&json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "workspace/configuration",
                "params": {"items": [{"section": "json.schemas"}]},
            }));
        } else if message["id"] == 9 {
            let _ = answered.send(message["result"].clone());
        }
    });
    harness
        .server
        .update_settings(&json!({"json": {"schemas": ["new"]}}));
    let result = answer
        .recv_timeout(Duration::from_secs(10))
        .expect("answer");
    // What the server asks for afterwards is what it was told last.
    assert_eq!(result, json!([["new"]]));
    harness.finish();
}

#[test]
fn a_server_without_settings_is_answered_with_nothing_for_each_section() {
    let (answered, answer) = mpsc::channel();
    let harness = start(json!({}), move |message, peer| {
        if message["method"] == "initialized" {
            peer.send(&json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "workspace/configuration",
                "params": {"items": [{"section": "a"}, {"section": "b"}]},
            }));
        } else if message["id"] == 9 {
            let _ = answered.send(message["result"].clone());
        }
    });
    let result = answer
        .recv_timeout(Duration::from_secs(10))
        .expect("answer");
    assert_eq!(result, json!([null, null]));
    harness.finish();
}

#[test]
fn client_capabilities_are_valid_lsp() {
    let capabilities: ClientCapabilities =
        serde_json::from_value(client_capabilities(false)).expect("valid capabilities");
    let text_document = capabilities.text_document.expect("text document");
    let item = text_document
        .completion
        .expect("completion")
        .completion_item
        .expect("item");
    assert_eq!(item.snippet_support, Some(true));
    // What the client takes later, for the item that is selected.
    let lazy = item.resolve_support.expect("resolve support").properties;
    assert_eq!(lazy, ["documentation", "detail", "additionalTextEdits"]);
    assert!(text_document.code_action.is_some());
    assert!(text_document.inlay_hint.is_some());
    assert_eq!(
        capabilities
            .workspace
            .as_ref()
            .and_then(|workspace| workspace.inlay_hint.as_ref())
            .and_then(|inlay_hint| inlay_hint.refresh_support),
        Some(true)
    );
    assert_eq!(item.label_details_support, Some(true));
    assert_eq!(item.insert_replace_support, Some(false));
    assert_eq!(
        text_document.definition.expect("definition").link_support,
        Some(true)
    );
    let document_symbol = text_document.document_symbol.expect("document symbol");
    assert_eq!(
        document_symbol.hierarchical_document_symbol_support,
        Some(true)
    );
    let kinds = |capability: Option<lsp_types::SymbolKindCapability>| {
        capability.and_then(|c| c.value_set).map(|set| set.len())
    };
    assert_eq!(kinds(document_symbol.symbol_kind), Some(26));
    assert_eq!(
        text_document
            .publish_diagnostics
            .expect("diagnostics")
            .version_support,
        Some(true)
    );
    assert_eq!(
        capabilities.window.expect("window").work_done_progress,
        Some(true)
    );
    let workspace = capabilities.workspace.expect("workspace");
    assert_eq!(workspace.configuration, Some(true));
    assert_eq!(workspace.apply_edit, Some(true));
    assert_eq!(workspace.workspace_folders, Some(true));
    let symbol = workspace.symbol.expect("workspace symbol");
    assert_eq!(kinds(symbol.symbol_kind), Some(26));
}

#[test]
fn only_a_server_that_is_asked_for_diagnostics_is_told_the_client_can_be() {
    let asks = |capabilities: Value| {
        // The refresh is checked by its name in the protocol, which `lsp_types` spells otherwise.
        let refreshes = capabilities["workspace"]["diagnostics"]["refreshSupport"] == json!(true);
        let parsed: ClientCapabilities =
            serde_json::from_value(capabilities).expect("valid capabilities");
        let pulls = parsed
            .text_document
            .is_some_and(|document| document.diagnostic.is_some());
        (pulls, refreshes)
    };
    assert_eq!(asks(client_capabilities(false)), (false, false));
    assert_eq!(asks(client_capabilities(true)), (true, true));
}

fn pulling() -> Wiring {
    Wiring {
        local: true,
        options: ServerOptions {
            pull_diagnostics: true,
            ..ServerOptions::default()
        },
        ..Wiring::default()
    }
}

fn pulls_and_saves() -> FakeOptions {
    FakeOptions::new(json!({
        "textDocumentSync": {"change": 1, "save": true},
        "diagnosticProvider": {"interFileDependencies": true, "workspaceDiagnostics": false},
    }))
}

fn report(message: &str) -> Value {
    json!({
        "kind": "full",
        "items": [{
            "range": {
                "start": {"line": 0, "character": 0},
                "end": {"line": 0, "character": 1},
            },
            "message": message,
        }],
    })
}

/// The next diagnostics the server reported: their version and the first message.
fn reported(events: &mpsc::Receiver<ServerEvent>) -> (Option<i32>, String) {
    loop {
        let event = events.recv_timeout(Duration::from_secs(5)).expect("event");
        if let ServerEvent::Diagnostics {
            version,
            diagnostics,
            ..
        } = event
        {
            return (version, diagnostics[0].message.clone());
        }
    }
}

#[test]
fn a_document_is_asked_about_when_it_opens_and_after_each_change() {
    let harness = start_wired(
        pulls_and_saves(),
        pulling(),
        canned(vec![(
            "textDocument/diagnostic",
            vec![report("first"), report("second")],
        )]),
    );
    let path = file("a.ts");
    harness
        .server
        .did_open(&path, "typescript", 1, &Rope::from_str("let a = 1;\n"))
        .expect("open");
    assert_eq!(reported(&harness.events), (Some(1), "first".to_owned()));
    let text = Rope::from_str("let a = 2;\n");
    harness
        .server
        .did_change(&path, 2, None, &[], &text)
        .expect("change");
    assert_eq!(reported(&harness.events), (Some(2), "second".to_owned()));
    let messages = harness.finish();
    assert_eq!(
        methods(&messages),
        [
            "initialize",
            "initialized",
            "textDocument/didOpen",
            "textDocument/diagnostic",
            "textDocument/didChange",
            "textDocument/diagnostic",
            "shutdown",
            "exit",
        ]
    );
    let asked = messages
        .iter()
        .find(|message| message["method"] == "textDocument/diagnostic")
        .expect("asked");
    let uri = uri_from_path(&path).expect("uri");
    assert_eq!(asked["params"]["textDocument"]["uri"], uri.as_str());
}

#[test]
fn a_server_that_cannot_answer_is_not_asked() {
    for (options, wiring) in [
        (FakeOptions::new(json!({"textDocumentSync": 1})), pulling()),
        (
            pulls_and_saves(),
            Wiring {
                local: true,
                ..Wiring::default()
            },
        ),
    ] {
        let harness = start_wired(options, wiring, ignore);
        harness
            .server
            .did_open(&file("a.ts"), "typescript", 1, &Rope::from_str("x"))
            .expect("open");
        let messages = harness.finish();
        assert!(
            !methods(&messages).contains(&"textDocument/diagnostic"),
            "{:?}",
            methods(&messages)
        );
    }
}

#[test]
fn an_answer_about_text_that_changed_since_is_dropped_and_the_new_text_is_asked_about() {
    let mut held: Option<Value> = None;
    let mut asked = 0;
    let harness = start_wired(pulls_and_saves(), pulling(), move |message, peer| {
        match message["method"].as_str() {
            Some("textDocument/diagnostic") => {
                asked += 1;
                if asked == 1 {
                    held = Some(message.clone());
                } else {
                    peer.reply(message, report("second"));
                }
            }
            // The change came before the save, so the client has seen it by now.
            Some("textDocument/didSave") => {
                if let Some(first) = held.take() {
                    peer.reply(&first, report("first"));
                }
            }
            _ => {}
        }
    });
    let path = file("a.ts");
    harness
        .server
        .did_open(&path, "typescript", 1, &Rope::from_str("let a = 1;\n"))
        .expect("open");
    let text = Rope::from_str("let a = 2;\n");
    harness
        .server
        .did_change(&path, 2, None, &[], &text)
        .expect("change");
    harness.server.did_save(&path, None).expect("save");
    assert_eq!(reported(&harness.events), (Some(2), "second".to_owned()));
    harness.finish();
}

#[test]
fn a_refresh_asks_about_every_open_document_again_and_is_answered() {
    let mut answered = 0;
    let harness = start_wired(pulls_and_saves(), pulling(), move |message, peer| {
        if message["method"] == "textDocument/diagnostic" {
            answered += 1;
            let text = if answered == 1 { "before" } else { "after" };
            peer.reply(message, report(text));
            if answered == 1 {
                peer.send(&json!({
                    "jsonrpc": "2.0",
                    "id": 90,
                    "method": "workspace/diagnostic/refresh",
                }));
            }
        }
    });
    harness
        .server
        .did_open(&file("a.ts"), "typescript", 1, &Rope::from_str("x"))
        .expect("open");
    assert_eq!(reported(&harness.events), (Some(1), "before".to_owned()));
    assert_eq!(reported(&harness.events), (Some(1), "after".to_owned()));
    let messages = harness.finish();
    let answer = messages
        .iter()
        .find(|message| message["id"] == 90)
        .expect("the refresh is answered");
    assert_eq!(answer["result"], Value::Null);
}

#[test]
fn calls_made_before_the_handshake_are_replayed_in_order_after_it() {
    let (release, hold) = mpsc::channel();
    let mut options = FakeOptions::new(json!({"textDocumentSync": 2}));
    options.hold_initialize = Some(hold);
    let harness = start_with(
        options,
        canned(vec![("textDocument/hover", vec![Value::Null])]),
    );
    let path = file("a.rs");
    let rope = Rope::from_str("fn a() {}\n");

    assert!(harness.server.capabilities().is_none());
    harness
        .server
        .did_open(&path, "rust", 1, &rope)
        .expect("open");
    let after = Rope::from_str("fn ab() {}\n");
    let change = TextChange {
        start: 4,
        old_end: 4,
        new_end: 5,
        start_point: point(0, 4),
        old_end_point: point(0, 4),
        new_end_point: point(0, 5),
    };
    harness
        .server
        .did_change(&path, 2, Some(&rope), &[change], &after)
        .expect("change");
    let hover = harness.server.hover(&path, &after, point(0, 3));
    harness.server.did_close(&path).expect("close");
    drop(release);

    assert_eq!(block_on(hover), Ok(None));
    assert!(harness.server.capabilities().is_some());
    let messages = harness.finish();
    assert_eq!(
        methods(&messages),
        [
            "initialize",
            "initialized",
            "textDocument/didOpen",
            "textDocument/didChange",
            "textDocument/hover",
            "textDocument/didClose",
            "shutdown",
            "exit",
        ]
    );
}

#[test]
fn did_open_carries_uri_language_version_and_text() {
    let harness = start(json!({}), ignore);
    let path = file("sub dir/é.rs");
    harness
        .server
        .did_open(&path, "rust", 7, &Rope::from_str("fn é() {}\n"))
        .expect("open");
    let messages = harness.finish();
    let open = messages
        .iter()
        .find(|m| m["method"] == "textDocument/didOpen")
        .expect("didOpen");
    let document = &open["params"]["textDocument"];
    let uri = document["uri"].as_str().expect("uri");
    assert!(uri.ends_with("/sub%20dir/%C3%A9.rs"), "{uri}");
    assert_eq!(document["languageId"], "rust");
    assert_eq!(document["version"], 7);
    assert_eq!(document["text"], "fn é() {}\n");
}

#[test]
fn relative_paths_are_rejected() {
    let harness = start(json!({}), ignore);
    let result = harness
        .server
        .did_open(Path::new("rel.rs"), "rust", 1, &Rope::new());
    assert!(matches!(result, Err(LspError::InvalidPath(_))));
    let hover = harness
        .server
        .hover(Path::new("rel.rs"), &Rope::new(), point(0, 0));
    assert!(matches!(block_on(hover), Err(LspError::InvalidPath(_))));
    harness.finish();
}

#[test]
fn position_encoding_follows_the_server_choice() {
    let utf8 = start(
        json!({"positionEncoding": "utf-8"}),
        canned(vec![("textDocument/hover", vec![Value::Null])]),
    );
    let rope = Rope::from_str("a😀b\n");
    let path = file("a.txt");
    // Before the handshake finishes the default applies; the hover waits for it.
    block_on(utf8.server.hover(&path, &rope, point(0, 5))).expect("hover");
    assert_eq!(utf8.server.position_encoding(), PositionEncoding::Utf8);
    let messages = utf8.finish();
    let hover = messages
        .iter()
        .find(|m| m["method"] == "textDocument/hover")
        .expect("hover");
    assert_eq!(
        hover["params"]["position"],
        json!({"line": 0, "character": 5})
    );

    let utf16 = start(
        json!({}),
        canned(vec![("textDocument/hover", vec![Value::Null])]),
    );
    block_on(utf16.server.hover(&path, &rope, point(0, 5))).expect("hover");
    assert_eq!(utf16.server.position_encoding(), PositionEncoding::Utf16);
    let messages = utf16.finish();
    let hover = messages
        .iter()
        .find(|m| m["method"] == "textDocument/hover")
        .expect("hover");
    assert_eq!(
        hover["params"]["position"],
        json!({"line": 0, "character": 3})
    );
}

// --- document synchronization -------------------------------------------------------------

fn offset_in(text: &str, position: &Value, encoding: PositionEncoding) -> usize {
    let line = usize::try_from(position["line"].as_u64().expect("line")).expect("line");
    let character =
        usize::try_from(position["character"].as_u64().expect("character")).expect("character");
    let line_start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
    let line_text = text[line_start..].split('\n').next().expect("line text");
    let column = match encoding {
        PositionEncoding::Utf8 => character,
        PositionEncoding::Utf16 => {
            let (mut units, mut bytes) = (0, 0);
            for ch in line_text.chars() {
                if units >= character {
                    break;
                }
                units += ch.len_utf16();
                bytes += ch.len_utf8();
            }
            bytes
        }
    };
    line_start + column
}

// Applies `contentChanges` the way a server does.
fn apply(text: &mut String, changes: &Value, encoding: PositionEncoding) {
    for change in changes.as_array().expect("array") {
        let new_text = change["text"].as_str().expect("text");
        match change.get("range") {
            None => new_text.clone_into(text),
            Some(range) => {
                let start = offset_in(text, &range["start"], encoding);
                let end = offset_in(text, &range["end"], encoding);
                text.replace_range(start..end, new_text);
            }
        }
    }
}

fn insert(at: usize, text: &str) -> Edit {
    Edit {
        range: at..at,
        text: text.to_owned(),
    }
}

fn replace(range: Range<usize>, text: &str) -> Edit {
    Edit {
        range,
        text: text.to_owned(),
    }
}

struct SyncRun {
    // `contentChanges` of each didChange, in order.
    sent: Vec<Value>,
    // Buffer text after each step.
    texts: Vec<String>,
    initial: String,
}

// Edits a buffer step by step, reporting each step with the changes the buffer logged.
// `batches` lists how many steps to report together in one notification.
#[allow(clippy::needless_pass_by_value)]
fn run_sync(
    capabilities: &Value,
    initial: &str,
    steps: Vec<Vec<Edit>>,
    batch: usize,
    pass_before: bool,
) -> SyncRun {
    let harness = start(capabilities.clone(), ignore);
    let path = file("doc.rs");
    let mut buffer = Buffer::new(initial);
    harness
        .server
        .did_open(&path, "rust", 0, buffer.rope())
        .expect("open");
    let mut texts = Vec::new();
    let mut version = 0;
    for group in steps.chunks(batch) {
        let before = buffer.rope().clone();
        let at = buffer.version();
        for step in group {
            buffer.edit(step.clone()).expect("edit");
        }
        let changes = buffer.changes_since(at).expect("changes");
        version += 1;
        harness
            .server
            .did_change(
                &path,
                version,
                pass_before.then_some(&before),
                &changes,
                buffer.rope(),
            )
            .expect("change");
        texts.push(buffer.rope().to_string());
    }
    let messages = harness.finish();
    let sent = messages
        .iter()
        .filter(|m| m["method"] == "textDocument/didChange")
        .map(|m| m["params"]["contentChanges"].clone())
        .collect();
    SyncRun {
        sent,
        texts,
        initial: initial.to_owned(),
    }
}

fn assert_mirrors(run: &SyncRun, encoding: PositionEncoding) {
    assert_eq!(run.sent.len(), run.texts.len());
    let mut mirror = run.initial.clone();
    for (changes, expected) in run.sent.iter().zip(&run.texts) {
        apply(&mut mirror, changes, encoding);
        assert_eq!(&mirror, expected);
    }
}

const UTF8_SERVER: &str =
    r#"{"positionEncoding": "utf-8", "textDocumentSync": {"openClose": true, "change": 2}}"#;

fn utf8_server() -> Value {
    serde_json::from_str(UTF8_SERVER).expect("json")
}

#[test]
fn utf8_incremental_edit_carries_exact_ranges() {
    // "😀" is four bytes; the byte column is what the server wants in utf-8.
    let initial = "let s = \"😀\";\nsecond\n";
    let run = run_sync(
        &utf8_server(),
        initial,
        vec![vec![insert(13, "x")], vec![replace(0..3, "const")]],
        1,
        false,
    );
    assert_eq!(
        run.sent[0],
        json!([{
            "range": {
                "start": {"line": 0, "character": 13},
                "end": {"line": 0, "character": 13},
            },
            "text": "x",
        }])
    );
    assert_eq!(
        run.sent[1],
        json!([{
            "range": {
                "start": {"line": 0, "character": 0},
                "end": {"line": 0, "character": 3},
            },
            "text": "const",
        }])
    );
    assert_mirrors(&run, PositionEncoding::Utf8);
}

#[test]
fn utf8_edits_of_one_version_are_sent_as_ordered_incremental_changes() {
    let initial = "alpha\nbeta 😀 gamma\ndelta\n";
    let run = run_sync(
        &utf8_server(),
        initial,
        vec![vec![
            insert(0, "// "),
            replace(6..10, "BETA\nBETA"),
            replace(19..24, ""),
            insert(initial.len(), "end\n"),
        ]],
        1,
        false,
    );
    let changes = run.sent[0].as_array().expect("array");
    assert_eq!(changes.len(), 4);
    assert!(changes.iter().all(|change| change.get("range").is_some()));
    assert_mirrors(&run, PositionEncoding::Utf8);
}

#[test]
fn utf8_batched_versions_stay_incremental_when_edits_do_not_overlap() {
    let initial = "one\ntwo\nthree\n";
    let run = run_sync(
        &utf8_server(),
        initial,
        vec![
            vec![insert(14, "four\n")],
            vec![replace(0..3, "1")],
            vec![insert(0, "zero\n")],
        ],
        3,
        false,
    );
    let changes = run.sent[0].as_array().expect("array");
    assert_eq!(changes.len(), 3);
    assert!(changes.iter().all(|change| change.get("range").is_some()));
    assert_mirrors(&run, PositionEncoding::Utf8);
}

#[test]
fn utf8_falls_back_to_full_text_when_a_later_edit_rewrites_inserted_text() {
    let run = run_sync(
        &utf8_server(),
        "ab\n",
        vec![vec![insert(1, "XYZ")], vec![replace(2..3, "")]],
        2,
        false,
    );
    assert_eq!(run.sent[0].as_array().expect("array").len(), 1);
    assert!(run.sent[0][0].get("range").is_none());
    assert_eq!(run.sent[0][0]["text"], "aXZb\n");
    assert_mirrors(&run, PositionEncoding::Utf8);
}

#[test]
fn utf8_keeps_text_of_insertions_shifted_by_later_edits() {
    // The second edit inserts before the first one's text and moves it.
    let run = run_sync(
        &utf8_server(),
        "0123\n",
        vec![vec![insert(3, "é😀")], vec![insert(0, "<<<")]],
        2,
        false,
    );
    let changes = run.sent[0].as_array().expect("array");
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0]["text"], "é😀");
    assert_mirrors(&run, PositionEncoding::Utf8);
}

#[test]
fn unknown_changes_send_the_whole_text() {
    let harness = start(utf8_server(), ignore);
    let path = file("doc.rs");
    let after = Rope::from_str("fresh\n");
    harness
        .server
        .did_change(&path, 3, None, &[], &after)
        .expect("change");
    let messages = harness.finish();
    let change = messages
        .iter()
        .find(|m| m["method"] == "textDocument/didChange")
        .expect("didChange");
    assert_eq!(change["params"]["textDocument"]["version"], 3);
    assert_eq!(
        change["params"]["contentChanges"],
        json!([{"text": "fresh\n"}])
    );
}

#[test]
fn many_edits_in_one_notification_send_the_whole_text() {
    let edits: Vec<Edit> = (0..=MAX_INCREMENTAL_CHANGES)
        .map(|n| insert(n, "x"))
        .collect();
    let run = run_sync(&utf8_server(), &"-".repeat(100), vec![edits], 1, false);
    assert_eq!(run.sent[0].as_array().expect("array").len(), 1);
    assert!(run.sent[0][0].get("range").is_none());
    assert_mirrors(&run, PositionEncoding::Utf8);
}

#[test]
fn utf16_single_edit_uses_code_unit_columns_from_the_previous_text() {
    let capabilities = json!({"textDocumentSync": 2});
    // Insert after the emoji: 'a' + emoji = 3 units but 5 bytes.
    let run = run_sync(
        &capabilities,
        "a😀b\nline\n",
        vec![vec![insert(5, "X")], vec![replace(0..6, "")]],
        1,
        true,
    );
    assert_eq!(
        run.sent[0],
        json!([{
            "range": {
                "start": {"line": 0, "character": 3},
                "end": {"line": 0, "character": 3},
            },
            "text": "X",
        }])
    );
    assert_eq!(
        run.sent[1][0]["range"],
        json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 4}})
    );
    assert_mirrors(&run, PositionEncoding::Utf16);
}

#[test]
fn utf16_sends_the_whole_text_without_the_previous_text_or_for_several_edits() {
    let capabilities = json!({"textDocumentSync": 2});
    let without_before = run_sync(
        &capabilities,
        "a😀b\n",
        vec![vec![insert(5, "X")]],
        1,
        false,
    );
    assert!(without_before.sent[0][0].get("range").is_none());
    assert_mirrors(&without_before, PositionEncoding::Utf16);

    let several = run_sync(
        &capabilities,
        "a😀b\n",
        vec![vec![insert(1, "1"), insert(6, "2")]],
        1,
        true,
    );
    assert_eq!(several.sent[0].as_array().expect("array").len(), 1);
    assert!(several.sent[0][0].get("range").is_none());
    assert_mirrors(&several, PositionEncoding::Utf16);
}

#[test]
fn full_sync_servers_get_the_whole_text() {
    let run = run_sync(
        &json!({"textDocumentSync": 1}),
        "abc\n",
        vec![vec![insert(1, "x")]],
        1,
        true,
    );
    assert_eq!(run.sent[0], json!([{"text": "axbc\n"}]));
}

#[test]
fn servers_that_do_not_want_changes_get_none() {
    let run = run_sync(
        &json!({"textDocumentSync": {"openClose": true, "change": 0}}),
        "abc\n",
        vec![vec![insert(1, "x")]],
        1,
        true,
    );
    assert_eq!(run.sent, Vec::<Value>::new());
}

#[test]
fn did_save_follows_the_server_capabilities() {
    let path = file("a.rs");
    let rope = Rope::from_str("saved\n");

    let wants_text = start(
        json!({"textDocumentSync": {"change": 2, "save": {"includeText": true}}}),
        ignore,
    );
    wants_text
        .server
        .did_save(&path, Some(&rope))
        .expect("save");
    wants_text.server.did_save(&path, None).expect("save");
    let messages = wants_text.finish();
    let saves: Vec<&Value> = messages
        .iter()
        .filter(|m| m["method"] == "textDocument/didSave")
        .collect();
    assert_eq!(saves.len(), 2);
    assert_eq!(saves[0]["params"]["text"], "saved\n");
    assert!(saves[1]["params"].get("text").is_none());

    let plain = start(
        json!({"textDocumentSync": {"change": 2, "save": true}}),
        ignore,
    );
    plain.server.did_save(&path, Some(&rope)).expect("save");
    let messages = plain.finish();
    let save = messages
        .iter()
        .find(|m| m["method"] == "textDocument/didSave")
        .expect("didSave");
    assert!(save["params"].get("text").is_none());

    let uninterested = start(json!({"textDocumentSync": 2}), ignore);
    uninterested.server.did_save(&path, None).expect("save");
    let messages = uninterested.finish();
    assert!(!methods(&messages).contains(&"textDocument/didSave"));
}

// --- requests -----------------------------------------------------------------------------

fn location(uri: &str, line: u32) -> Value {
    json!({
        "uri": uri,
        "range": {"start": {"line": line, "character": 0}, "end": {"line": line, "character": 4}},
    })
}

#[test]
fn hover_returns_content_or_none() {
    let harness = start(
        json!({}),
        canned(vec![(
            "textDocument/hover",
            vec![
                json!({"contents": {"kind": "markdown", "value": "**fn** main"}}),
                Value::Null,
            ],
        )]),
    );
    let (path, rope) = (file("a.rs"), Rope::from_str("fn main() {}\n"));
    let hover = block_on(harness.server.hover(&path, &rope, point(0, 4)))
        .expect("hover")
        .expect("some");
    assert!(
        matches!(hover.contents, lsp_types::HoverContents::Markup(m) if m.value == "**fn** main")
    );
    assert_eq!(
        block_on(harness.server.hover(&path, &rope, point(0, 0))),
        Ok(None)
    );
    harness.finish();
}

#[test]
fn definition_normalizes_every_response_shape() {
    let target = "file:///C:/proj/lib.rs";
    let link = json!({
        "originSelectionRange": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
        "targetUri": target,
        "targetRange": {"start": {"line": 3, "character": 0}, "end": {"line": 9, "character": 1}},
        "targetSelectionRange": {"start": {"line": 3, "character": 7}, "end": {"line": 3, "character": 11}},
    });
    let harness = start(
        json!({}),
        canned(vec![(
            "textDocument/definition",
            vec![
                location(target, 1),
                json!([location(target, 2), location(target, 5)]),
                json!([link]),
                json!([]),
                Value::Null,
            ],
        )]),
    );
    let (path, rope) = (file("a.rs"), Rope::from_str("x\n"));
    let mut results = Vec::new();
    for _ in 0..5 {
        results.push(
            block_on(harness.server.definition(&path, &rope, point(0, 0))).expect("definition"),
        );
    }
    let lines = |locations: &Vec<Location>| -> Vec<u32> {
        locations.iter().map(|l| l.range.start.line).collect()
    };
    assert_eq!(lines(&results[0]), [1]);
    assert_eq!(lines(&results[1]), [2, 5]);
    // A link resolves to the identifier, not the whole item.
    assert_eq!(lines(&results[2]), [3]);
    assert_eq!(results[2][0].range.start.character, 7);
    assert_eq!(results[2][0].uri.as_str(), target);
    assert_eq!(results[3], Vec::<Location>::new());
    assert_eq!(results[4], Vec::<Location>::new());
    harness.finish();
}

#[test]
fn completion_normalizes_lists_arrays_and_null() {
    let harness = start(
        json!({}),
        canned(vec![(
            "textDocument/completion",
            vec![
                json!([{"label": "a"}, {"label": "b"}]),
                json!({"isIncomplete": true, "items": [{"label": "c", "kind": 3}]}),
                Value::Null,
            ],
        )]),
    );
    let (path, rope) = (file("a.rs"), Rope::from_str("x.\n"));
    let array =
        block_on(harness.server.completion(&path, &rope, point(0, 2), None)).expect("array");
    assert_eq!(
        array
            .items
            .iter()
            .map(|i| i.label.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert!(!array.is_incomplete);
    let list = block_on(
        harness
            .server
            .completion(&path, &rope, point(0, 2), Some('.')),
    )
    .expect("list");
    assert_eq!(list.items.len(), 1);
    assert!(list.is_incomplete);
    let none = block_on(harness.server.completion(&path, &rope, point(0, 2), None)).expect("null");
    assert_eq!(none, CompletionResult::default());

    let messages = harness.finish();
    let contexts: Vec<&Value> = messages
        .iter()
        .filter(|m| m["method"] == "textDocument/completion")
        .map(|m| &m["params"]["context"])
        .collect();
    assert_eq!(contexts[0], &json!({"triggerKind": 1}));
    assert_eq!(
        contexts[1],
        &json!({"triggerKind": 2, "triggerCharacter": "."})
    );
}

#[test]
fn completion_resolve_is_supported_when_the_server_says_so() {
    let cases = [
        (
            json!({"completionProvider": {"resolveProvider": true}}),
            true,
        ),
        (
            json!({"completionProvider": {"resolveProvider": false}}),
            false,
        ),
        (json!({"completionProvider": {}}), false),
        (json!({}), false),
    ];
    for (capabilities, expected) in cases {
        let harness = start(
            capabilities.clone(),
            canned(vec![("textDocument/hover", vec![Value::Null])]),
        );
        // An answer means the handshake is over, so the capabilities are known.
        let rope = Rope::from_str("x");
        block_on(harness.server.hover(&file("a.txt"), &rope, point(0, 0))).expect("hover");
        assert_eq!(
            harness.server.supports_completion_resolve(),
            expected,
            "{capabilities}"
        );
        harness.finish();
    }
}

#[test]
fn resolve_completion_round_trips_the_item() {
    let harness = start(
        json!({}),
        canned(vec![(
            "completionItem/resolve",
            vec![json!({"label": "push", "detail": "fn push(&mut self, T)"})],
        )]),
    );
    let item = CompletionItem {
        label: "push".to_owned(),
        data: Some(json!({"id": 7})),
        ..CompletionItem::default()
    };
    let resolved = block_on(harness.server.resolve_completion(&item)).expect("resolve");
    assert_eq!(resolved.detail.as_deref(), Some("fn push(&mut self, T)"));
    let messages = harness.finish();
    let request = messages
        .iter()
        .find(|m| m["method"] == "completionItem/resolve")
        .expect("request");
    assert_eq!(request["params"]["label"], "push");
    assert_eq!(request["params"]["data"], json!({"id": 7}));
}

#[test]
fn signature_help_returns_signatures() {
    let harness = start(
        json!({}),
        canned(vec![(
            "textDocument/signatureHelp",
            vec![json!({"signatures": [{"label": "fn f(a: u8)"}], "activeSignature": 0})],
        )]),
    );
    let help = block_on(harness.server.signature_help(
        &file("a.rs"),
        &Rope::from_str("f(\n"),
        point(0, 2),
    ))
    .expect("help")
    .expect("some");
    assert_eq!(help.signatures[0].label, "fn f(a: u8)");
    harness.finish();
}

#[test]
fn document_symbols_are_flattened_and_null_means_none() {
    let range = |line: u32| json!({"start": {"line": line, "character": 0}, "end": {"line": line, "character": 9}});
    let harness = start(
        json!({}),
        canned(vec![(
            "textDocument/documentSymbol",
            vec![
                json!([{
                    "name": "Shape", "kind": 23, "range": range(0), "selectionRange": range(0),
                    "children": [{
                        "name": "area", "kind": 6, "range": range(1), "selectionRange": range(1),
                    }],
                }]),
                json!([{"name": "f", "kind": 12, "location": location("file:///C:/proj/a.rs", 4)}]),
                Value::Null,
            ],
        )]),
    );
    let path = file("a.rs");
    let nested = block_on(harness.server.document_symbols(&path)).expect("nested");
    let names: Vec<_> = nested
        .iter()
        .map(|symbol| (symbol.name.as_str(), symbol.container.as_deref()))
        .collect();
    assert_eq!(names, [("Shape", None), ("area", Some("Shape"))]);
    assert_eq!(nested[1].uri, uri_from_path(&path).expect("uri"));
    assert_eq!(nested[1].scope.start.line, 1);
    let flat = block_on(harness.server.document_symbols(&path)).expect("flat");
    assert_eq!(flat[0].range.start.line, 4);
    assert_eq!(
        block_on(harness.server.document_symbols(&path)),
        Ok(Vec::<Symbol>::new())
    );
    let messages = harness.finish();
    let request = messages
        .iter()
        .find(|m| m["method"] == "textDocument/documentSymbol")
        .expect("request");
    let uri = uri_from_path(&path).expect("uri");
    assert_eq!(request["params"]["textDocument"]["uri"], uri.as_str());
}

#[test]
fn inlay_hints_ask_for_a_range_and_normalize_the_answer() {
    let harness = start(
        json!({"inlayHintProvider": true}),
        canned(vec![(
            "textDocument/inlayHint",
            vec![
                json!([
                    {"position": {"line": 0, "character": 5}, "label": ": u8", "kind": 1},
                    {
                        "position": {"line": 1, "character": 2},
                        "label": [{"value": "len"}, {"value": ":"}],
                        "kind": 2,
                        "paddingRight": true,
                    },
                ]),
                Value::Null,
            ],
        )]),
    );
    let path = file("a.rs");
    // The accent is two bytes but one UTF-16 unit.
    let rope = Rope::from_str("é = 1;\nf(2);\n");
    let range = point(0, 0)..point(2, 0);

    harness
        .server
        .did_open(&path, "rust", 1, &rope)
        .expect("open");
    let hints = block_on(harness.server.inlay_hints(&path, &rope, range.clone())).expect("hints");
    assert!(harness.server.supports_inlay_hints());
    assert_eq!(hints.len(), 2);
    assert_eq!(hints[0].label, ": u8");
    assert_eq!(hints[0].kind, crate::InlayKind::Type);
    assert_eq!(hints[1].label, "len:");
    assert_eq!(hints[1].kind, crate::InlayKind::Parameter);
    assert!(hints[1].padding_right && !hints[1].padding_left);
    assert_eq!(
        block_on(harness.server.inlay_hints(&path, &rope, range)),
        Ok(Vec::new())
    );

    let messages = harness.finish();
    let request = messages
        .iter()
        .find(|m| m["method"] == "textDocument/inlayHint")
        .expect("request");
    let uri = uri_from_path(&path).expect("uri");
    assert_eq!(request["params"]["textDocument"]["uri"], uri.as_str());
    assert_eq!(
        request["params"]["range"],
        json!({"start": {"line": 0, "character": 0}, "end": {"line": 2, "character": 0}})
    );
}

#[test]
fn folding_ranges_ask_for_the_document_and_normalize_the_answer() {
    let harness = start(
        json!({"foldingRangeProvider": true}),
        canned(vec![(
            "textDocument/foldingRange",
            vec![
                json!([
                    {"startLine": 0, "endLine": 4},
                    {"startLine": 2, "endLine": 3, "kind": "comment"},
                    {"startLine": 6, "endLine": 6},
                ]),
                Value::Null,
            ],
        )]),
    );
    let path = file("a.rs");
    let ranges = block_on(harness.server.folding_ranges(&path)).expect("ranges");
    assert!(harness.server.supports_folding_ranges());
    assert_eq!(ranges.len(), 2);
    assert_eq!((ranges[0].start_line, ranges[0].end_line), (0, 4));
    assert_eq!(ranges[1].kind, crate::FoldingKind::Comment);
    assert_eq!(
        block_on(harness.server.folding_ranges(&path)),
        Ok(Vec::new())
    );

    let messages = harness.finish();
    let request = messages
        .iter()
        .find(|m| m["method"] == "textDocument/foldingRange")
        .expect("request");
    let uri = uri_from_path(&path).expect("uri");
    assert_eq!(request["params"]["textDocument"]["uri"], uri.as_str());
}

#[test]
fn inlay_hints_are_unsupported_without_the_capability() {
    let harness = start(
        json!({}),
        canned(vec![("workspace/symbol", vec![Value::Null])]),
    );
    // Any answer proves the handshake has finished.
    block_on(harness.server.workspace_symbols("")).expect("symbols");
    assert!(!harness.server.supports_inlay_hints());
    harness.finish();
}

#[test]
fn workspace_symbols_send_the_query_and_keep_the_servers_order() {
    let harness = start(
        json!({}),
        canned(vec![(
            "workspace/symbol",
            vec![
                json!([
                    {"name": "Parser", "kind": 23, "location": location("file:///C:/proj/p.rs", 9)},
                    {"name": "parse", "kind": 12, "location": location("file:///C:/proj/q.rs", 2),
                     "containerName": "Parser"},
                ]),
                Value::Null,
            ],
        )]),
    );
    let found = block_on(harness.server.workspace_symbols("pars")).expect("symbols");
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].name, "Parser");
    assert_eq!(found[0].uri.as_str(), "file:///C:/proj/p.rs");
    assert_eq!(found[1].container.as_deref(), Some("Parser"));
    assert_eq!(
        block_on(harness.server.workspace_symbols("zzz")),
        Ok(Vec::<Symbol>::new())
    );
    let messages = harness.finish();
    let queries: Vec<&Value> = messages
        .iter()
        .filter(|m| m["method"] == "workspace/symbol")
        .map(|m| &m["params"]["query"])
        .collect();
    assert_eq!(queries, ["pars", "zzz"]);
}

#[test]
fn error_answers_surface_as_response_errors() {
    let harness = start(json!({}), |message, peer| {
        if message["method"] == "textDocument/hover" {
            peer.send(&json!({
                "jsonrpc": "2.0",
                "id": message["id"],
                "error": {"code": -32601, "message": "unsupported"},
            }));
        }
    });
    let result = block_on(
        harness
            .server
            .hover(&file("a.rs"), &Rope::new(), point(0, 0)),
    );
    assert_eq!(
        result,
        Err(LspError::Response {
            code: -32601,
            message: "unsupported".to_owned()
        })
    );
    harness.finish();
}

#[test]
fn returned_futures_can_move_across_threads() {
    fn assert_send<T: Send>(_: &T) {}
    let harness = start(
        json!({}),
        canned(vec![("textDocument/hover", vec![Value::Null])]),
    );
    let hover = harness
        .server
        .hover(&file("a.rs"), &Rope::new(), point(0, 0));
    assert_send(&hover);
    let result = std::thread::spawn(move || block_on(hover))
        .join()
        .expect("thread");
    assert_eq!(result, Ok(None));
    harness.finish();
}

// --- events and lifecycle -----------------------------------------------------------------

#[test]
fn edits_the_server_asks_for_become_events_and_are_acknowledged() {
    let (answered, answer) = mpsc::channel();
    let harness = start(json!({}), move |message, peer| {
        if message["method"] == "initialized" {
            peer.send(&json!({
                "jsonrpc": "2.0",
                "id": 77,
                "method": "workspace/applyEdit",
                "params": {
                    "label": "Add import",
                    "edit": {"changes": {"file:///C:/proj/main.rs": [{
                        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
                        "newText": "use std::fmt;\n",
                    }]}},
                },
            }));
        } else if message["id"] == 77 {
            let _ = answered.send(message["result"].clone());
        }
    });
    let event = harness
        .events
        .recv_timeout(Duration::from_secs(10))
        .expect("event");
    let ServerEvent::ApplyEdit { label, edit } = event else {
        panic!("apply edit event");
    };
    assert_eq!(label.as_deref(), Some("Add import"));
    assert_eq!(edit.changes.map(|changes| changes.len()), Some(1));
    let result = answer
        .recv_timeout(Duration::from_secs(10))
        .expect("answer");
    assert_eq!(result, json!({"applied": true}));
    harness.finish();
}

#[test]
fn a_refresh_request_becomes_an_event_and_is_acknowledged() {
    let (answered, answer) = mpsc::channel();
    let harness = start(json!({}), move |message, peer| {
        if message["method"] == "initialized" {
            peer.send(&json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "workspace/inlayHint/refresh",
            }));
        } else if message["id"] == 5 {
            let _ = answered.send(message["result"].clone());
        }
    });
    let event = harness
        .events
        .recv_timeout(Duration::from_secs(10))
        .expect("event");
    assert!(matches!(event, ServerEvent::InlayHintsStale));
    let result = answer
        .recv_timeout(Duration::from_secs(10))
        .expect("answer");
    assert_eq!(result, Value::Null);
    harness.finish();
}

#[test]
fn server_notifications_become_events_in_order() {
    let uri = "file:///C:/proj/main.rs";
    let harness = start(json!({}), move |message, peer| {
        if message["method"] != "initialized" {
            return;
        }
        let notes = [
            (
                "window/logMessage",
                json!({"type": 4, "message": "log line"}),
            ),
            (
                "textDocument/publishDiagnostics",
                json!({
                    "uri": uri,
                    "version": 3,
                    "diagnostics": [{
                        "range": {"start": {"line": 1, "character": 2}, "end": {"line": 1, "character": 5}},
                        "severity": 1,
                        "message": "mismatched types",
                    }],
                }),
            ),
            (
                "$/progress",
                json!({"token": "idx", "value": {"kind": "begin", "title": "Indexing", "percentage": 0}}),
            ),
            (
                "$/progress",
                json!({"token": "idx", "value": {"kind": "report", "message": "3/10", "percentage": 30}}),
            ),
            ("$/progress", json!({"token": 9, "value": {"kind": "end"}})),
            (
                "window/showMessage",
                json!({"type": 2, "message": "careful"}),
            ),
            ("custom/unknown", json!({})),
        ];
        for (method, params) in notes {
            peer.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
        }
    });
    let mut events = Vec::new();
    for _ in 0..6 {
        events.push(
            harness
                .events
                .recv_timeout(Duration::from_secs(10))
                .expect("event"),
        );
    }
    let [log, diagnostics, begin, report, end, show] = &events[..] else {
        panic!("six events");
    };
    assert!(matches!(log, ServerEvent::LogMessage { level, message }
        if *level == MessageType::LOG && message == "log line"));
    let ServerEvent::Diagnostics {
        uri: got,
        version,
        diagnostics,
    } = diagnostics
    else {
        panic!("diagnostics");
    };
    assert_eq!(got.as_str(), uri);
    assert_eq!(*version, Some(3));
    assert_eq!(diagnostics[0].message, "mismatched types");
    assert_eq!(diagnostics[0].range.start.line, 1);
    assert!(
        matches!(begin, ServerEvent::Progress { token, title: Some(title), percentage: Some(0), done: false, .. }
        if token == "idx" && title == "Indexing")
    );
    assert!(
        matches!(report, ServerEvent::Progress { message: Some(message), percentage: Some(30), done: false, title: None, .. }
        if message == "3/10")
    );
    assert!(matches!(end, ServerEvent::Progress { token, done: true, .. } if token == "9"));
    assert!(
        matches!(show, ServerEvent::ShowMessage { level, .. } if *level == MessageType::WARNING)
    );
    harness.finish();
}

#[test]
fn losing_the_server_fails_pending_requests_and_reports_exit() {
    let harness = start(json!({}), |message, peer| {
        if message["method"] == "textDocument/hover" {
            peer.hang_up = true;
        }
    });
    let path = file("a.rs");
    let result = block_on(harness.server.hover(&path, &Rope::new(), point(0, 0)));
    assert_eq!(result, Err(LspError::ServerExited));
    let event = harness
        .events
        .recv_timeout(Duration::from_secs(10))
        .expect("event");
    assert!(matches!(event, ServerEvent::Exited { status: None, .. }));
    let later = block_on(harness.server.definition(&path, &Rope::new(), point(0, 0)));
    assert_eq!(later, Err(LspError::ServerExited));
}

#[test]
fn a_failed_handshake_fails_requests_and_drops_notifications() {
    let mut options = FakeOptions::new(json!({}));
    options.fail_initialize = true;
    let harness = start_with(options, ignore);
    let path = file("a.rs");
    harness
        .server
        .did_open(&path, "rust", 1, &Rope::new())
        .expect("open");
    let result = block_on(harness.server.hover(&path, &Rope::new(), point(0, 0)));
    assert!(matches!(result, Err(LspError::Initialize(_))), "{result:?}");
    assert!(harness.server.capabilities().is_none());
    let messages = harness.finish();
    assert_eq!(methods(&messages), ["initialize"]);
}

#[test]
fn shutdown_sends_shutdown_then_exit() {
    let harness = start(json!({}), ignore);
    let messages = harness.finish();
    assert_eq!(
        methods(&messages),
        ["initialize", "initialized", "shutdown", "exit"]
    );
}

#[test]
fn starting_a_missing_executable_reports_not_found() {
    let config = ServerConfig {
        name: "ghost".to_owned(),
        command: PathBuf::from("vireo-definitely-not-installed"),
        args: Vec::new(),
        language_ids: Vec::new(),
    };
    let result = LanguageServer::start(&config, &std::env::temp_dir(), |_| {});
    assert!(matches!(result, Err(LspError::NotFound(_))));
}

#[test]
fn starting_with_a_relative_root_is_rejected() {
    let config = ServerConfig {
        name: "ghost".to_owned(),
        command: PathBuf::from("vireo-definitely-not-installed"),
        args: Vec::new(),
        language_ids: Vec::new(),
    };
    let result = LanguageServer::start(&config, Path::new("relative"), |_| {});
    assert!(matches!(result, Err(LspError::InvalidPath(_))));
}

#[test]
fn a_process_that_exits_is_reported_with_its_status() {
    let (command, args): (&str, [&str; 2]) = if cfg!(windows) {
        ("cmd", ["/C", "exit 3"])
    } else {
        ("sh", ["-c", "exit 3"])
    };
    let config = ServerConfig {
        name: "exiting".to_owned(),
        command: PathBuf::from(command),
        args: args.map(str::to_owned).to_vec(),
        language_ids: Vec::new(),
    };
    let (sender, events) = mpsc::channel();
    let server = LanguageServer::start(&config, &std::env::temp_dir(), move |event| {
        let _ = sender.send(event);
    })
    .expect("start");
    let hover = server.hover(&file("a.rs"), &Rope::new(), point(0, 0));
    assert!(matches!(
        block_on(hover),
        Err(LspError::ServerExited | LspError::Initialize(_))
    ));
    let event = events
        .recv_timeout(Duration::from_secs(10))
        .expect("exit event");
    assert!(
        matches!(
            event,
            ServerEvent::Exited {
                status: Some(3),
                ..
            }
        ),
        "{event:?}"
    );
}

#[test]
fn negotiated_settings_read_the_sync_options() {
    let caps = |value: Value| Negotiated::new(serde_json::from_value(value).expect("capabilities"));
    assert_eq!(caps(json!({})).sync, SyncKind::Full);
    assert_eq!(caps(json!({"textDocumentSync": 0})).sync, SyncKind::None);
    assert_eq!(caps(json!({"textDocumentSync": 1})).sync, SyncKind::Full);
    assert_eq!(
        caps(json!({"textDocumentSync": 2})).sync,
        SyncKind::Incremental
    );
    assert_eq!(
        caps(json!({"textDocumentSync": {"openClose": true}})).sync,
        SyncKind::None
    );
    let wants = caps(json!({"textDocumentSync": {"change": 2, "save": {"includeText": true}}}));
    assert!(wants.save && wants.save_text);
    assert_eq!(
        caps(json!({"positionEncoding": "utf-8"})).encoding,
        PositionEncoding::Utf8
    );
    assert_eq!(
        caps(json!({"positionEncoding": "utf-32"})).encoding,
        PositionEncoding::Utf16
    );
}

/// The folder of the tests, as a server on another machine knows it.
const REMOTE_ROOT: &str = "/srv/work";

fn on_another_machine(
    capabilities: Value,
    on_message: impl FnMut(&Value, &mut Peer) + Send + 'static,
) -> Harness {
    let wiring = Wiring {
        uri_map: Some(UriMap::new(&root(), REMOTE_ROOT).expect("a map")),
        ..Wiring::default()
    };
    start_wired(FakeOptions::new(capabilities), wiring, on_message)
}

#[test]
fn a_server_on_another_machine_is_started_with_its_own_paths_and_no_process_id() {
    let harness = on_another_machine(json!({}), ignore);
    let messages = harness.finish();
    let params = &messages[0]["params"];
    assert_eq!(params["rootUri"], "file:///srv/work");
    assert_eq!(params["workspaceFolders"][0]["uri"], "file:///srv/work");
    assert_eq!(params["workspaceFolders"][0]["name"], "vireo lsp root");
    assert_eq!(params["processId"], Value::Null);
}

#[test]
fn requests_to_a_server_on_another_machine_name_files_as_it_does() {
    let path = file("src").join("a b.rs");
    let rope = Rope::from_str("let url = \"file:///not/a/uri\";");
    let harness = on_another_machine(
        json!({"hoverProvider": true}),
        canned(vec![("textDocument/hover", vec![Value::Null])]),
    );
    harness
        .server
        .did_open(&path, "rust", 1, &rope)
        .expect("open");
    block_on(harness.server.hover(&path, &rope, point(0, 0))).expect("hover");
    harness.server.did_save(&path, None).expect("save");
    harness.server.did_close(&path).expect("close");
    let messages = harness.finish();

    let uris: Vec<&str> = messages
        .iter()
        .filter_map(|message| message["params"]["textDocument"]["uri"].as_str())
        .collect();
    assert_eq!(uris, ["file:///srv/work/src/a%20b.rs"; 3].to_vec());
    // The text of the document is the user's and goes as it is.
    assert_eq!(
        messages[2]["params"]["textDocument"]["text"],
        "let url = \"file:///not/a/uri\";"
    );
}

#[test]
fn answers_of_a_server_on_another_machine_name_files_as_this_one_does() {
    let harness = on_another_machine(
        json!({"definitionProvider": true}),
        canned(vec![(
            "textDocument/definition",
            vec![json!([{
                "uri": "file:///srv/work/lib/b.rs",
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
            }])],
        )]),
    );
    let path = file("a.rs");
    let found =
        block_on(harness.server.definition(&path, &Rope::new(), point(0, 0))).expect("definition");
    harness.finish();
    assert_eq!(found.len(), 1);
    assert_eq!(path_from_uri(&found[0].uri), Some(file("lib").join("b.rs")));
}

#[test]
fn what_a_server_on_another_machine_reports_is_mapped_back() {
    let harness = on_another_machine(json!({}), |message, peer| {
        if message["method"] != "initialized" {
            return;
        }
        peer.send(
            &json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {
                "uri": "file:///srv/work/m.rs",
                "diagnostics": [],
            }}),
        );
        peer.send(&json!({"jsonrpc": "2.0", "id": 90, "method": "workspace/applyEdit", "params": {
            "edit": {"changes": {"file:///srv/work/n.rs": [{
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
                "newText": "x",
            }]}},
        }}));
    });
    let mut seen = Vec::new();
    for _ in 0..2 {
        seen.push(
            harness
                .events
                .recv_timeout(Duration::from_secs(10))
                .expect("event"),
        );
    }
    harness.finish();
    let ServerEvent::Diagnostics { uri, .. } = &seen[0] else {
        panic!("diagnostics first: {seen:?}");
    };
    assert_eq!(path_from_uri(uri), Some(file("m.rs")));
    let ServerEvent::ApplyEdit { edit, .. } = &seen[1] else {
        panic!("an edit second: {seen:?}");
    };
    let edits = file_edits(edit.clone());
    assert_eq!(path_from_uri(&edits[0].uri), Some(file("n.rs")));
}
