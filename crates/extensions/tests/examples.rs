//! The example extensions shipped in `examples/extensions` stay valid.

use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use ropey::Rope;
use vireo_extensions::{
    Cancel, Children, CommandContext, DecorationKind, Document, EditorSnapshot, Event, Host, Node,
    Position, Provided, ProviderKind, ProviderRequest, Query, Request, Row, Selection, ViewEvent,
    ViewState, ViewUpdate, load_dir,
};

fn examples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/extensions")
}

#[test]
fn examples_load_without_errors() {
    let (extensions, errors) = load_dir(&examples());
    assert!(errors.is_empty(), "{errors:?}");
    let mut ids: Vec<_> = extensions.iter().map(|e| e.manifest.id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(
        ids,
        [
            "vireo.dart-debugger",
            "vireo.dusk-theme",
            "vireo.env-guard",
            "vireo.harbor-light",
            "vireo.inline-previews",
            "vireo.kanban",
            "vireo.kdl-language",
            "vireo.margin-notes",
            "vireo.project-pulse",
            "vireo.release-helper",
            "vireo.session-files",
            "vireo.word-count"
        ]
    );
}

#[test]
fn word_count_counts_the_selection() {
    let (extensions, _) = load_dir(&examples());
    let (sender, received) = mpsc::channel();
    let host = Host::new(move |request| {
        let _ = sender.send(request);
    });
    host.register(&extensions);
    let context = CommandContext {
        selection: "one two  three\nfour".to_owned(),
        ..CommandContext::default()
    };
    host.run_command("vireo.word-count.count", context)
        .expect("declared command");
    match received
        .recv_timeout(Duration::from_secs(10))
        .expect("a reply")
    {
        Request::ShowMessage { text, .. } => assert_eq!(text, "4 words in the selection."),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn margin_notes_marks_status_and_jumps() {
    let (extensions, _) = load_dir(&examples());
    let (sender, received) = mpsc::channel();
    let host = Host::new(move |request| {
        let _ = sender.send(request);
    });
    host.register(&extensions);
    host.set_editor(Some(EditorSnapshot {
        file: Some("main.rs".into()),
        language: Some("Rust".into()),
        text: Rope::from_str(
            "fn main() {}
// TODO: later
let x = 1; // FIXME wrong
// todo is not a tag
",
        ),
        selections: vec![Selection::default()],
        version: 1,
    }));
    host.activate_on_startup();

    let mut marks = None;
    let mut status = None;
    while marks.is_none() || status.is_none() {
        match received
            .recv_timeout(Duration::from_secs(10))
            .expect("a request")
        {
            Request::Decorate { file, items, .. } => marks = Some((file, items)),
            Request::SetStatus { text, key, .. } => status = Some((key, text)),
            other => panic!("unexpected {other:?}"),
        }
    }
    let (file, items) = marks.unwrap();
    assert_eq!(file, "main.rs");
    let lines: Vec<u32> = items.iter().map(|mark| mark.start.line).collect();
    assert_eq!(lines, [1, 2]);
    assert!(
        items
            .iter()
            .all(|mark| matches!(&mark.kind, DecorationKind::Icon(name) if name == "list-todo"))
    );
    assert_eq!(status, Some(("count".into(), Some("2 notes".into()))));

    host.run_command("vireo.margin-notes.next", CommandContext::default())
        .expect("declared command");
    match received
        .recv_timeout(Duration::from_secs(10))
        .expect("a request")
    {
        Request::Select { start, .. } => assert_eq!(start, Position::new(1, 0)),
        other => panic!("unexpected {other:?}"),
    }
    host.emit(Event::Changed {
        file: None,
        language: None,
    });
}

const PREVIEWS: &str = "vireo.inline-previews";

/// The widgets of the `Decorate` the previews put on an editor of `file`, with what each was
/// drawn as. The other examples decorate the same files, and the one that speaks last must not
/// stand for the previews: `margin-notes` sends an empty list for every file.
fn widget_trees(
    received: &mpsc::Receiver<Request>,
    file: &str,
    wanted: usize,
) -> Vec<(
    u32,
    vireo_extensions::RowsSide,
    Arc<vireo_extensions::ViewTree>,
)> {
    let mut views = Vec::new();
    let mut drawn = std::collections::HashMap::new();
    loop {
        if views.len() >= wanted && views.iter().all(|(_, _, view)| drawn.contains_key(view)) {
            break;
        }
        match received
            .recv_timeout(Duration::from_secs(10))
            .expect("a request")
        {
            Request::Decorate {
                extension,
                file: at,
                items,
            } if extension == PREVIEWS && at == file => {
                views = items
                    .iter()
                    .filter_map(|mark| match &mark.kind {
                        DecorationKind::Widget { side, view, .. } => {
                            Some((mark.start.line, *side, view.clone()))
                        }
                        _ => None,
                    })
                    .collect();
            }
            Request::ViewUpdate(update) => {
                if let ViewState::Ready(tree) = update.state {
                    drawn.insert(update.view, tree);
                }
            }
            _ => {}
        }
    }
    views
        .into_iter()
        .map(|(line, side, view)| (line, side, Arc::clone(&drawn[&view])))
        .collect()
}

#[test]
fn inline_previews_draws_pictures_colors_and_charts_between_lines() {
    let (extensions, _) = load_dir(&examples());
    let project = tempfile::tempdir().expect("a folder");
    let (sender, received) = mpsc::channel();
    let host = Host::new(move |request| {
        let _ = sender.send(request);
    });
    host.register(&extensions);
    host.set_folders(vec![vireo_extensions::Folder::local(project.path())]);
    let readme = project.path().join("docs").join("readme.md");
    host.set_editor(Some(EditorSnapshot {
        file: Some(readme.display().to_string()),
        language: Some("Markdown".into()),
        text: Rope::from_str(
            "# Notes\n![logo](../img/logo.png) and ![site](https://example.org/a.png)\ncolor: #3366cc and #fff, not #define\n",
        ),
        selections: vec![Selection {
            anchor: Position::new(2, 0),
            head: Position::new(2, 0),
        }],
        version: 1,
    }));
    host.activate_on_startup();

    let found = widget_trees(&received, &readme.display().to_string(), 2);
    assert_eq!(found.len(), 2);
    // The picture of the project is under the line that names it; the address is left alone.
    let (line, side, tree) = &found[0];
    assert_eq!((*line, *side), (1, vireo_extensions::RowsSide::Below));
    let Node::Stack(stack) = &tree.nodes[0] else {
        panic!("{:?}", tree.nodes)
    };
    assert_eq!(stack.children.len(), 1);
    assert!(matches!(
        &stack.children[0],
        Node::Image(image)
            if image.source == vireo_extensions::ImageSource::Project("img/logo.png".to_owned())
    ));
    // Under the line of the cursor, a swatch for each color, which `#define` is not.
    let (line, _, tree) = &found[1];
    assert_eq!(*line, 2);
    let Node::Stack(stack) = &tree.nodes[0] else {
        panic!("{:?}", tree.nodes)
    };
    assert_eq!(stack.children.len(), 2);

    let data = project.path().join("data.csv");
    host.set_editor(Some(EditorSnapshot {
        file: Some(data.display().to_string()),
        language: None,
        text: Rope::from_str("day,sales,returns,note\n1,10,2,a\n2,14,1,b\n3,9,4,c\n4,21,2,d\n"),
        selections: vec![Selection::default()],
        version: 1,
    }));
    host.emit(Event::ActiveEditorChanged {
        file: Some(data.display().to_string()),
        language: None,
    });
    let found = widget_trees(&received, &data.display().to_string(), 1);
    let (line, _, tree) = &found[0];
    assert_eq!(*line, 0);
    let Node::Columns(columns) = &tree.nodes[0] else {
        panic!("{:?}", tree.nodes)
    };
    // `day`, `sales` and `returns` are numbers; `note` is not.
    assert_eq!(columns.children.len(), 3);
}

fn labels(nodes: &[Node], out: &mut Vec<String>) {
    for node in nodes {
        match node {
            Node::Section(section) => labels(&section.children, out),
            Node::List(list) => rows(&list.rows, out),
            _ => {}
        }
    }
}

fn rows(list: &[Arc<Row>], out: &mut Vec<String>) {
    for row in list {
        out.push(row.label.clone());
        if let Children::Loaded(children) = &row.children {
            rows(children, out);
        }
    }
}

#[test]
fn session_files_groups_what_was_opened_by_language() {
    let (extensions, _) = load_dir(&examples());
    let (sender, received) = mpsc::channel();
    let host = Host::new(move |request| {
        let _ = sender.send(request);
    });
    host.register(&extensions);
    host.activate_on_startup();
    for (file, language) in [
        (r"C:\Work\src\main.rs", Some("Rust")),
        (r"C:\Work\notes.txt", None),
    ] {
        host.emit(Event::Opened {
            file: file.to_owned(),
            language: language.map(str::to_owned),
        });
    }
    host.emit(Event::Saved {
        file: r"C:\Work\src\main.rs".to_owned(),
        language: Some("Rust".to_owned()),
    });
    host.view_event("vireo.session-files.main", ViewEvent::Show, 1)
        .expect("declared view");
    let tree = loop {
        match received
            .recv_timeout(Duration::from_secs(10))
            .expect("an update")
        {
            Request::ViewUpdate(ViewUpdate {
                state: ViewState::Ready(tree),
                ..
            }) => break tree,
            Request::ViewUpdate(ViewUpdate {
                state: ViewState::Failed(message),
                ..
            }) => panic!("the view failed: {message}"),
            _ => {}
        }
    };
    let mut found = Vec::new();
    labels(&tree.nodes, &mut found);
    assert_eq!(found, ["Plain text", "notes.txt", "Rust", "main.rs"]);
}

#[test]
fn examples_pass_the_checks() {
    for example in [
        "dart-debugger",
        "dusk-theme",
        "harbor-light",
        "margin-notes",
        "session-files",
        "word-count",
    ] {
        let report = vireo_extensions::check(&examples().join(example));
        assert_eq!(report.findings, [], "{example}");
    }
}

#[test]
fn release_helper_previews_a_bump_across_the_files_that_have_a_version() {
    let project = tempfile::tempdir().expect("a folder");
    std::fs::write(
        project.path().join("Cargo.toml"),
        "[package]\nname = \"x\"\nversion = \"1.4.9\"\n",
    )
    .expect("manifest");
    std::fs::write(
        project.path().join("package.json"),
        "{\n  \"name\": \"x\",\n  \"version\": \"1.4.9\"\n}\n",
    )
    .expect("package");
    let (extensions, _) = load_dir(&examples());
    let (sender, received) = mpsc::channel();
    let host = Host::new(move |request| {
        let _ = sender.send(request);
    });
    host.register(&extensions);
    host.set_folders(vec![vireo_extensions::Folder::local(project.path())]);
    host.run_command("vireo.release-helper.bump", CommandContext::default())
        .expect("declared command");

    let mut edit = None;
    while edit.is_none() {
        match received
            .recv_timeout(Duration::from_secs(20))
            .expect("a request")
        {
            Request::Pick { items, token, .. } => {
                let labels: Vec<_> = items.iter().map(|item| item.label.as_str()).collect();
                assert_eq!(labels, ["patch", "minor", "major"]);
                assert_eq!(items[1].detail.as_deref(), Some("1.4.9 \u{2192} 1.5.0"));
                host.answer(&token, Ok(serde_json::json!(1)));
            }
            Request::ApplyEdits {
                title,
                preview,
                files,
                ..
            } => edit = Some((title, preview, files)),
            // The view's data is read first, and git has nothing to say here.
            _ => {}
        }
    }
    let (title, preview, files) = edit.unwrap();
    assert_eq!(title.as_deref(), Some("Bump the version to 1.5.0"));
    assert!(preview);
    assert_eq!(files.len(), 2);
    let cargo = &files[0].edits[0];
    assert_eq!((cargo.start.line, cargo.start.column), (2, 11));
    assert_eq!((cargo.end.line, cargo.end.column), (2, 16));
    assert_eq!(cargo.text, "1.5.0");
    let package = &files[1].edits[0];
    assert_eq!((package.start.line, package.start.column), (2, 14));
    host.deactivate_all();
}

#[test]
fn the_kdl_language_pack_has_nothing_to_report() {
    // Loads the grammar and compiles each query, as `vireo ext check` does.
    let report = vireo_extensions::check(&examples().join("kdl-language"));
    assert_eq!(report.findings, []);
}

#[test]
fn kanban_draws_a_board_and_moves_a_card_between_columns() {
    use vireo_extensions::{DocumentChange, DocumentSnapshot, ViewValue};

    let (extensions, _) = load_dir(&examples());
    let (sender, received) = mpsc::channel();
    let host = Host::new(move |request| {
        let _ = sender.send(request);
    });
    host.register(&extensions);
    let board =
        std::fs::read_to_string(examples().join("kanban/welcome.board.json")).expect("read");
    let key = "vireo.kanban.board#C:/boards/welcome.board.json";
    host.set_document(
        key,
        Some(DocumentSnapshot {
            path: "C:/boards/welcome.board.json".to_owned(),
            text: board.as_str().into(),
            saved: board.as_str().into(),
        }),
    );
    host.view_event(key, ViewEvent::Show, 1).expect("shown");
    let tree = loop {
        match received
            .recv_timeout(Duration::from_secs(10))
            .expect("an update")
        {
            Request::ViewUpdate(ViewUpdate {
                state: ViewState::Ready(tree),
                ..
            }) => break tree,
            Request::ViewUpdate(ViewUpdate {
                state: ViewState::Failed(message),
                ..
            }) => panic!("the board failed: {message}"),
            _ => {}
        }
    };
    let columns = tree
        .nodes
        .iter()
        .find_map(|node| match node {
            Node::Columns(columns) if columns.id == "board" => Some(columns),
            _ => None,
        })
        .expect("the columns of the board");
    assert_eq!(columns.children.len(), 4);
    // The cards of "done" take the first card of "todo" at its start.
    let Node::Stack(done) = &columns.children[3] else {
        panic!("a column is a stack");
    };
    let Node::Section(section) = &done.children[0] else {
        panic!("a section");
    };
    let Node::List(list) = &section.children[0] else {
        panic!("a list");
    };
    let handler = list.on_move.as_ref().expect("a list that takes cards");
    host.view_event(
        key,
        ViewEvent::Run {
            handler: handler.to_string(),
            value: ViewValue::Move {
                keys: vec!["c1".to_owned()],
                target: Some("c6".to_owned()),
                after: false,
                from: "todo".to_owned(),
            },
        },
        2,
    )
    .expect("sent");
    let change = loop {
        if let Request::Document { change, .. } = received
            .recv_timeout(Duration::from_secs(10))
            .expect("a change")
        {
            break change;
        }
    };
    let DocumentChange::Set(text) = change else {
        panic!("the board is set");
    };
    // The card now comes before the one it was dropped on, in the last column, and no longer
    // stands in the first.
    let first = text.find("\"c1\"").expect("c1");
    assert!(text.rfind("\"c1\"") == Some(first), "{text}");
    assert!(
        first > text.find("\"id\": \"review\"").expect("review"),
        "{text}"
    );
    assert!(first < text.find("\"c6\"").expect("c6"), "{text}");
}

/// A `.env` file with one mistake of each kind the example knows.
const ENV: &str = "## Server\nPORT = 3000\nhost=0.0.0.0   \nGREETING=hello world\nPORT=4000\nURL=http://${HOST}:${PORT}/${MISSING}\n\n\n## Secrets\nAPI_TOKEN=abc123\nBROKEN\nEMPTY=\nRESULT=${API_TOKEN}\n";

/// A host with Env Guard running on `ENV`.
fn env_guard() -> (Host, mpsc::Receiver<Request>) {
    let (extensions, errors) = load_dir(&examples());
    assert!(errors.is_empty(), "{errors:?}");
    let (sender, received) = mpsc::channel();
    let host = Host::new(move |request| {
        let _ = sender.send(request);
    });
    host.register(&extensions);
    host.set_editor(Some(EditorSnapshot {
        file: Some(".env".into()),
        language: Some("Dotenv".into()),
        text: Rope::from_str(ENV),
        selections: vec![Selection::default()],
        version: 4,
    }));
    host.emit(Event::Opened {
        file: ".env".into(),
        language: Some("Dotenv".into()),
    });
    (host, received)
}

/// What the provider of `kind` answers about `ENV`.
fn ask_env(host: &Host, kind: ProviderKind, query: Query) -> Provided {
    let until = std::time::Instant::now() + Duration::from_secs(10);
    let provider = loop {
        if let Some(found) = host.providers(kind, Some("Dotenv"), Some(".env")).pop() {
            break found;
        }
        assert!(std::time::Instant::now() < until, "no {kind:?} provider");
        std::thread::sleep(Duration::from_millis(5));
    };
    let provision = host.provide(
        &provider,
        ProviderRequest {
            document: Document {
                path: Some(".env".into()),
                language: Some("Dotenv".into()),
                version: 4,
                text: Rope::from_str(ENV),
            },
            query,
            cancel: Cancel::new(),
            indentation: Some((4, true)),
        },
    );
    futures::executor::block_on(provision.answer)
        .expect("an answer")
        .unwrap_or_else(|error| panic!("{kind:?}: {error}"))
}

fn at(line: u32, column: u32) -> Query {
    Query::Position(Position::new(line, column))
}

#[test]
fn env_guard_reports_each_kind_of_mistake_with_the_fix_that_goes_with_it() {
    let (_host, received) = env_guard();
    let items = loop {
        match received
            .recv_timeout(Duration::from_secs(10))
            .expect("a request")
        {
            Request::Diagnostics { items, .. } => break items,
            Request::ProvidersChanged { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    };
    let codes: Vec<(&str, u32)> = items
        .iter()
        .map(|item| (item.code.as_deref().unwrap_or(""), item.span.from.line))
        .collect();
    for expected in [
        ("duplicate-key", 4),
        ("lowercase-key", 2),
        ("trailing-space", 2),
        ("unquoted-space", 3),
        ("undefined-reference", 5),
        ("empty-value", 11),
        ("syntax", 10),
    ] {
        assert!(
            codes.contains(&expected),
            "{expected:?} is not in {codes:?}"
        );
    }
    let rename = items
        .iter()
        .find(|item| item.code.as_deref() == Some("lowercase-key"))
        .expect("the lowercase key");
    assert_eq!(rename.fixes[0].title, "Rename to HOST");
    assert_eq!(rename.fixes[0].edits[0].text, "HOST");
}

#[test]
fn env_guard_formats_and_explains_a_file() {
    let (host, _received) = env_guard();
    let Provided::Text(text) = ask_env(&host, ProviderKind::Format, Query::Document) else {
        panic!("not text");
    };
    assert!(text.starts_with("## Server\nPORT=3000\nhost=0.0.0.0\nGREETING=hello world\n"));
    assert!(text.contains("\n\n## Secrets\n"), "{text}");
    assert!(text.ends_with("RESULT=${API_TOKEN}\n"));

    // The cursor inside `${PORT}` of the URL; the last line that sets a key counts.
    let Provided::Hover(hover) = ask_env(&host, ProviderKind::Hover, at(5, 23)) else {
        panic!("not a hover");
    };
    assert_eq!(hover, "**PORT** is set on line 5 to `4000`.");
    let Provided::Locations(places) = ask_env(&host, ProviderKind::Definition, at(5, 23)) else {
        panic!("not locations");
    };
    assert_eq!(places[0].span.from, Position::new(4, 0));
    let Provided::Hints(hints) = ask_env(
        &host,
        ProviderKind::InlayHints,
        Query::Range {
            from: Position::new(0, 0),
            to: Position::new(12, 0),
        },
    ) else {
        panic!("not hints");
    };
    let labels: Vec<&str> = hints.iter().map(|hint| hint.label.as_str()).collect();
    assert!(labels.contains(&"\u{2192} 4000"), "{labels:?}");
    // A secret is not written out.
    assert!(
        labels.contains(&"\u{2192} \u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}"),
        "{labels:?}"
    );
}

#[test]
fn env_guard_lists_sections_keys_folds_and_uses() {
    let (host, _received) = env_guard();
    let Provided::Symbols(symbols) = ask_env(&host, ProviderKind::Symbols, Query::Document) else {
        panic!("not symbols");
    };
    let names: Vec<(&str, Option<&str>)> = symbols
        .iter()
        .map(|symbol| (symbol.name.as_str(), symbol.container.as_deref()))
        .collect();
    assert_eq!(names[0], ("Server", None));
    assert!(names.contains(&("PORT", Some("Server"))), "{names:?}");
    assert!(names.contains(&("API_TOKEN", Some("Secrets"))), "{names:?}");
    let Provided::Folds(folds) = ask_env(&host, ProviderKind::Folding, Query::Document) else {
        panic!("not folds");
    };
    assert_eq!(folds[0].start, 0);
    let Provided::Lenses(lenses) = ask_env(&host, ProviderKind::CodeLens, Query::Document) else {
        panic!("not lenses");
    };
    let port = lenses
        .iter()
        .find(|lens| lens.line == 4)
        .expect("PORT is used");
    assert_eq!(port.title, "1 use");
    assert_eq!(port.command.as_deref(), Some("vireo.env-guard.show-uses"));
}

#[test]
fn env_guard_completes_references_and_keys() {
    let (host, _received) = env_guard();
    // Right after the `${` of `${MISSING}`: the keys the file sets.
    let Provided::Completion(list) = ask_env(
        &host,
        ProviderKind::Completion,
        Query::Completion {
            position: Position::new(5, 31),
            trigger: Some('{'),
        },
    ) else {
        panic!("not completions");
    };
    assert!(list.items.iter().any(|item| item.label == "GREETING"));
}

/// The Dart debugger example on a host whose requests are collected.
fn dart_host() -> (Host, mpsc::Receiver<Request>) {
    let (extensions, _) = load_dir(&examples());
    let (sender, received) = mpsc::channel();
    let host = Host::new(move |request| {
        let _ = sender.send(request);
    });
    host.register(&extensions);
    (host, received)
}

#[test]
fn the_dart_debugger_runs_a_program_in_the_package_it_belongs_to() {
    let work = tempfile::tempdir().expect("a folder");
    let package = work.path().join("app");
    std::fs::create_dir_all(package.join("bin")).expect("folders");
    std::fs::write(
        package.join("pubspec.yaml"),
        "name: app
",
    )
    .expect("pubspec");
    let program = package.join("bin/main.dart");
    std::fs::write(
        &program,
        "void main() {}
",
    )
    .expect("program");
    let (host, _received) = dart_host();
    host.set_folders(vec![vireo_extensions::Folder::local(work.path())]);

    let config = serde_json::json!({
        "name": "Run", "type": "dart",
        "program": program.display().to_string(),
        "cwd": work.path().display().to_string(),
    });
    let answer = host
        .resolve_debug_config("dart", config)
        .expect("a debugger of an extension");
    let resolved = futures::executor::block_on(answer)
        .expect("the script answered")
        .expect("no error")
        .expect("not given up");
    assert_eq!(resolved["cwd"], package.display().to_string());
    assert_eq!(resolved["program"], program.display().to_string());
}

#[test]
fn the_dart_debugger_gives_up_when_there_is_nothing_to_run() {
    let work = tempfile::tempdir().expect("a folder");
    let (host, received) = dart_host();
    host.set_folders(vec![vireo_extensions::Folder::local(work.path())]);

    let config = serde_json::json!({ "name": "Run", "type": "dart" });
    let answer = host
        .resolve_debug_config("dart", config)
        .expect("a debugger");
    let resolved = futures::executor::block_on(answer).expect("the script answered");
    assert_eq!(resolved, Ok(None));
    match received
        .recv_timeout(Duration::from_secs(10))
        .expect("a notice")
    {
        Request::ShowMessage { text, .. } => assert!(text.contains("Open the Dart file")),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn the_dart_debugger_shows_what_the_session_does_and_talks_to_its_adapter() {
    let (host, received) = dart_host();
    // The extension runs once something asks it to.
    let answer = host
        .resolve_debug_config(
            "dart",
            serde_json::json!({ "name": "Run", "type": "dart", "request": "attach" }),
        )
        .expect("a debugger");
    let _ = futures::executor::block_on(answer);

    host.debug_event(
        "vireo.dart-debugger",
        vireo_extensions::DebugEvent::Stopped {
            reason: "breakpoint".to_owned(),
            description: None,
            thread: Some(1),
            location: None,
        },
    );
    match received
        .recv_timeout(Duration::from_secs(10))
        .expect("a status")
    {
        Request::SetStatus { key, text, .. } => {
            assert_eq!(key, "dart");
            assert_eq!(text.as_deref(), Some("Dart: paused (breakpoint)"));
        }
        other => panic!("unexpected {other:?}"),
    }

    host.run_command("vireo.dart-debugger.vm-info", CommandContext::default())
        .expect("a declared command");
    match received
        .recv_timeout(Duration::from_secs(10))
        .expect("a request")
    {
        Request::DebugRequest {
            command, arguments, ..
        } => {
            assert_eq!(command, "callService");
            assert_eq!(arguments, serde_json::json!({ "method": "getVM" }));
        }
        other => panic!("unexpected {other:?}"),
    }
}
