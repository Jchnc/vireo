//! The example extensions shipped in `examples/extensions` stay valid.

use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use ropey::Rope;
use vireo_extensions::{
    Children, CommandContext, DecorationKind, EditorSnapshot, Event, Host, Node, Position, Request,
    Row, Selection, ViewEvent, ViewState, ViewUpdate, load_dir,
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
            "vireo.dusk-theme",
            "vireo.harbor-light",
            "vireo.margin-notes",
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
