//! The example extensions shipped in `examples/extensions` stay valid.

use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use vireo_extensions::{
    Children, CommandContext, Event, Host, Node, Request, Row, ViewEvent, ViewState, ViewUpdate,
    load_dir,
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
