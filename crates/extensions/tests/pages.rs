//! Pages, web pages and the editors that open in them.

// Helpers unwrap freely: a panic is the failure report in a test.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use tempfile::TempDir;
use vireo_extensions::{
    DocumentChange, DocumentSnapshot, Extension, ExtensionError, Host, Manifest, Node, Request,
    ViewEvent, ViewState, WebSource,
};

const WAIT: Duration = Duration::from_secs(20);

const MANIFEST: &str = r#"id = "acme.board"
name = "Board"
version = "1.0.0"
main = "init.luau"
permissions = ["webview"]

[[pages]]
id = "acme.board.main"
title = "Board"
icon = "layout-dashboard"

[[pages]]
id = "acme.board.web"
title = "Web"
webview = "web/index.html"

[[editors]]
id = "acme.board.editor"
title = "Board"
patterns = ["*.board.json"]
page = "acme.board.main"
default = true
"#;

struct Rig {
    host: Host,
    requests: Receiver<Request>,
    _root: TempDir,
}

fn rig(manifest: &str, script: &str) -> Rig {
    let root = TempDir::new().unwrap();
    let dir = root.path().join("board");
    fs::create_dir_all(dir.join("web")).unwrap();
    fs::write(dir.join("extension.toml"), manifest).unwrap();
    fs::write(dir.join("web").join("index.html"), "<p>hi</p>").unwrap();
    fs::write(dir.join("init.luau"), script).unwrap();
    let extension = Extension::load(&dir).unwrap();
    let (sender, requests) = mpsc::channel();
    let sender = Mutex::new(sender);
    let host = Host::new(move |request| {
        let _ = sender.lock().unwrap().send(request);
    });
    host.register(&[extension]);
    Rig {
        host,
        requests,
        _root: root,
    }
}

impl Rig {
    fn next(&self, keep: impl Fn(&Request) -> bool) -> Request {
        loop {
            let request = self.requests.recv_timeout(WAIT).expect("a request");
            if let Request::ScriptError { message, .. } = &request {
                panic!("script error: {message}");
            }
            if keep(&request) {
                return request;
            }
        }
    }

    /// The next tree of the page `key`, as the texts of its paragraphs.
    fn texts(&self, key: &str) -> Vec<String> {
        let Request::ViewUpdate(update) = self
            .next(|request| matches!(request, Request::ViewUpdate(update) if update.view == key))
        else {
            unreachable!()
        };
        match update.state {
            ViewState::Ready(tree) => tree
                .nodes
                .iter()
                .filter_map(|node| match node {
                    Node::Text(text) => Some(text.content.clone()),
                    _ => None,
                })
                .collect(),
            ViewState::Failed(message) => panic!("the page failed: {message}"),
        }
    }
}

#[test]
fn a_page_starts_the_extension_and_each_instance_is_drawn_apart() {
    let rig = rig(
        MANIFEST,
        r#"
        vireo.pages.register("acme.board.main", function(page)
            return vireo.ui.text(`{page.id} for {page.instance or "none"}`)
        end)
        "#,
    );
    assert!(!rig.host.is_active("acme.board"));
    rig.host
        .view_event("acme.board.main", ViewEvent::Show, 1)
        .unwrap();
    assert_eq!(rig.texts("acme.board.main"), ["acme.board.main for none"]);
    rig.host
        .view_event("acme.board.main#a.board.json", ViewEvent::Show, 2)
        .unwrap();
    assert_eq!(
        rig.texts("acme.board.main#a.board.json"),
        ["acme.board.main for a.board.json"]
    );
    rig.host
        .view_event("acme.board.main#b.board.json", ViewEvent::Show, 3)
        .unwrap();
    assert_eq!(
        rig.texts("acme.board.main#b.board.json"),
        ["acme.board.main for b.board.json"]
    );
}

#[test]
fn a_script_opens_a_page_it_made_up_and_changes_its_tab() {
    let rig = rig(
        MANIFEST,
        r#"
        vireo.pages.open("acme.board.tool", {
            title = "Tool", icon = "wrench", instance = "one",
            render = function(page)
                page:set_title("Renamed")
                return vireo.ui.text("tool")
            end,
        })
        "#,
    );
    // The page is opened by the main script, which runs when the extension starts.
    rig.host
        .view_event("acme.board.main", ViewEvent::Show, 1)
        .unwrap();
    let Request::OpenPage {
        page,
        instance,
        title,
        icon,
        web,
        ..
    } = rig.next(|request| matches!(request, Request::OpenPage { .. }))
    else {
        unreachable!()
    };
    assert_eq!(page, "acme.board.tool");
    assert_eq!(instance.as_deref(), Some("one"));
    assert_eq!(title.as_deref(), Some("Tool"));
    assert_eq!(icon.as_deref(), Some("wrench"));
    assert_eq!(web, None);
    // The interface shows the tab of the instance, which draws it.
    rig.host
        .view_event("acme.board.tool#one", ViewEvent::Show, 2)
        .unwrap();
    let Request::PageMeta { key, title, .. } =
        rig.next(|request| matches!(request, Request::PageMeta { .. }))
    else {
        unreachable!()
    };
    assert_eq!(rig.texts("acme.board.tool#one"), ["tool"]);
    assert_eq!(
        (key.as_str(), title.as_deref()),
        ("acme.board.tool#one", Some("Renamed"))
    );
}

#[test]
fn opening_a_page_that_nothing_describes_says_what_to_do() {
    let rig = rig(MANIFEST, r#"vireo.pages.open("acme.board.missing")"#);
    rig.host
        .view_event("acme.board.main", ViewEvent::Show, 1)
        .unwrap();
    let Request::ScriptError { message, .. } = rig
        .requests
        .iter()
        .find(|request| matches!(request, Request::ScriptError { .. }))
        .unwrap()
    else {
        unreachable!()
    };
    assert!(message.contains("has no render function"), "{message}");
}

#[test]
fn a_web_page_hears_what_the_page_posts_and_posts_back() {
    let rig = rig(
        MANIFEST,
        r#"
        vireo.webview.register("acme.board.web", {
            on_message = function(message, panel)
                panel:post({ echo = message.text, instance = panel.instance })
            end,
        })
        vireo.webview.open({ id = "acme.board.inline", html = "<p>x</p>", title = "Inline" })
        "#,
    );
    rig.host
        .view_event("acme.board.web", ViewEvent::Show, 1)
        .unwrap();
    let Request::OpenPage {
        page, web, title, ..
    } = rig.next(|request| matches!(request, Request::OpenPage { .. }))
    else {
        unreachable!()
    };
    assert_eq!(page, "acme.board.inline");
    assert_eq!(web, Some(WebSource::Html("<p>x</p>".to_owned())));
    assert_eq!(title.as_deref(), Some("Inline"));
    rig.host
        .webview_message("acme.board.web", serde_json::json!({ "text": "hello" }))
        .unwrap();
    let Request::WebviewPost { key, message, .. } =
        rig.next(|request| matches!(request, Request::WebviewPost { .. }))
    else {
        unreachable!()
    };
    assert_eq!(key, "acme.board.web");
    assert_eq!(message["echo"], "hello");
}

const ECHO: &str = r#"
    vireo.webview.register("acme.board.web", {
        on_message = function(message, panel)
            panel:post({ echo = message.text })
        end,
    })
"#;

/// The echoes the script posted, in order, until `count` of them came.
fn echoes(rig: &Rig, count: usize) -> Vec<String> {
    (0..count)
        .map(
            |_| match rig.next(|request| matches!(request, Request::WebviewPost { .. })) {
                Request::WebviewPost { message, .. } => {
                    message["echo"].as_str().unwrap().to_owned()
                }
                other => panic!("{other:?}"),
            },
        )
        .collect()
}

#[test]
fn a_page_that_speaks_before_its_script_runs_is_heard_once_it_does() {
    let rig = rig(MANIFEST, ECHO);
    // The page loads while the script starts, and it may say its first word before then.
    rig.host
        .webview_message("acme.board.web", serde_json::json!({ "text": "first" }))
        .unwrap();
    rig.host
        .webview_message("acme.board.web", serde_json::json!({ "text": "second" }))
        .unwrap();
    rig.host
        .view_event("acme.board.web", ViewEvent::Show, 1)
        .unwrap();
    rig.host
        .webview_message("acme.board.web", serde_json::json!({ "text": "third" }))
        .unwrap();
    assert_eq!(echoes(&rig, 3), ["first", "second", "third"]);
}

#[test]
fn what_a_page_said_to_a_script_that_is_not_running_is_forgotten_with_its_tab() {
    let rig = rig(MANIFEST, ECHO);
    rig.host
        .webview_message(
            "acme.board.web#gone",
            serde_json::json!({ "text": "stale" }),
        )
        .unwrap();
    rig.host
        .webview_message(
            "acme.board.web#kept",
            serde_json::json!({ "text": "fresh" }),
        )
        .unwrap();
    rig.host.page_closed("acme.board.web#gone").unwrap();
    rig.host
        .view_event("acme.board.web#kept", ViewEvent::Show, 1)
        .unwrap();
    assert_eq!(echoes(&rig, 1), ["fresh"]);
}

#[test]
fn a_script_that_never_starts_does_not_gather_messages_without_end() {
    let rig = rig(MANIFEST, ECHO);
    let message = serde_json::json!({ "text": "again" });
    let kept = (0..10_000)
        .take_while(|_| {
            rig.host
                .webview_message("acme.board.web", message.clone())
                .is_ok()
        })
        .count();
    assert!((1..10_000).contains(&kept), "{kept} messages were kept");
}

#[test]
fn a_script_hears_that_the_tab_of_its_page_was_closed() {
    let rig = rig(
        MANIFEST,
        r#"
        vireo.pages.register("acme.board.main", function(page)
            return vireo.ui.text("board")
        end, { on_close = function(page)
            vireo.window.show_message(`closed {page.instance or "main"}`)
        end })
        vireo.webview.register("acme.board.web", {
            on_close = function(panel) vireo.window.show_message("web closed") end,
        })
        "#,
    );
    let message =
        |rig: &Rig| match rig.next(|request| matches!(request, Request::ShowMessage { .. })) {
            Request::ShowMessage { text, .. } => text,
            other => panic!("{other:?}"),
        };
    // A tab that was never drawn has nothing to close.
    rig.host.page_closed("acme.board.main").unwrap();
    rig.host
        .view_event("acme.board.main#a.json", ViewEvent::Show, 1)
        .unwrap();
    assert_eq!(rig.texts("acme.board.main#a.json"), ["board"]);
    rig.host.page_closed("acme.board.main#a.json").unwrap();
    assert_eq!(message(&rig), "closed a.json");
    rig.host
        .webview_message("acme.board.web", serde_json::json!({}))
        .unwrap();
    rig.host.page_closed("acme.board.web").unwrap();
    assert_eq!(message(&rig), "web closed");
}

#[test]
fn without_the_permission_there_is_no_webview() {
    let manifest = MANIFEST
        .replace("permissions = [\"webview\"]\n", "")
        .replace("webview = \"web/index.html\"\n", "");
    let rig = rig(
        &manifest,
        r#"vireo.pages.register("acme.board.main", function() return vireo.ui.text(vireo.webview and "yes" or "no") end)"#,
    );
    rig.host
        .view_event("acme.board.main", ViewEvent::Show, 1)
        .unwrap();
    assert_eq!(rig.texts("acme.board.main"), ["no"]);
}

#[test]
fn a_page_reads_and_changes_the_document_it_edits() {
    let rig = rig(
        MANIFEST,
        r#"
        vireo.pages.register("acme.board.main", function(page)
            local document = page.document
            local first = document:text()
            return {
                vireo.ui.text(`{document.path}: {first} {tostring(document:dirty())}`),
                vireo.ui.button{ key = "edit", label = "Edit", on_click = function()
                    document:set_text(first .. "!")
                end },
                vireo.ui.button{ key = "save", label = "Save", on_click = function() document:save() end },
            }
        end)
        "#,
    );
    let key = "acme.board.main#C:/work/a.board.json";
    rig.host.set_document(
        key,
        Some(DocumentSnapshot {
            path: "C:/work/a.board.json".to_owned(),
            text: "{}".into(),
            saved: "{}".into(),
        }),
    );
    rig.host.view_event(key, ViewEvent::Show, 1).unwrap();
    assert_eq!(rig.texts(key), ["C:/work/a.board.json: {} false"]);
    rig.host
        .view_event(
            key,
            ViewEvent::Run {
                handler: "edit#on_click".to_owned(),
                value: vireo_extensions::ViewValue::None,
            },
            2,
        )
        .unwrap();
    let Request::Document { change, .. } =
        rig.next(|request| matches!(request, Request::Document { .. }))
    else {
        unreachable!()
    };
    assert_eq!(change, DocumentChange::Set("{}!".to_owned()));
    // What was set is what the next draw reads, though the interface has not answered yet.
    assert_eq!(rig.texts(key), ["C:/work/a.board.json: {}! true"]);
    // The interface changes it under the page, which draws it again.
    rig.host.set_document(
        key,
        Some(DocumentSnapshot {
            path: "C:/work/a.board.json".to_owned(),
            text: "{\"a\":1}".into(),
            saved: "{\"a\":1}".into(),
        }),
    );
    rig.host.document_changed(key).unwrap();
    assert_eq!(rig.texts(key), ["C:/work/a.board.json: {\"a\":1} false"]);
}

#[test]
fn the_manifest_checks_pages_and_editors() {
    let parse = |extra: &str| {
        let text = format!("id = \"acme.board\"\nname = \"Board\"\nversion = \"1.0.0\"\n{extra}");
        Manifest::parse(&text, Path::new("extension.toml"))
    };
    let error = |extra: &str| match parse(extra) {
        Ok(_) => panic!("{extra} should not parse"),
        Err(ExtensionError::Manifest { message, .. }) => message,
        Err(other) => panic!("{other}"),
    };
    let page = "[[pages]]\nid = \"acme.board.main\"\ntitle = \"Board\"\n";
    assert!(parse(page).is_ok());
    assert!(error("[[pages]]\nid = \"main\"\ntitle = \"Board\"\n").contains("must start with"));
    assert!(error(&format!("{page}{page}")).contains("declared twice"));
    assert!(
        error("[[pages]]\nid = \"acme.board.w\"\ntitle = \"W\"\nwebview = \"w.html\"\n")
            .contains("`webview` permission")
    );
    assert!(
        error(
            "permissions = [\"webview\"]\n[[pages]]\nid = \"acme.board.w\"\ntitle = \"W\"\nwebview = \"../w.html\"\n"
        )
        .contains("relative path")
    );
    assert!(
        error(&format!(
            "{page}[[editors]]\nid = \"acme.board.e\"\ntitle = \"E\"\npatterns = [\"*.board.json\"]\npage = \"acme.board.other\"\n"
        ))
        .contains("not a declared page")
    );
    assert!(
        error(&format!(
            "{page}[[editors]]\nid = \"acme.board.e\"\ntitle = \"E\"\npatterns = [\"dir/*.json\"]\npage = \"acme.board.main\"\n"
        ))
        .contains("file name pattern")
    );
    assert!(
        error(&format!(
            "{page}[[editors]]\nid = \"acme.board.e\"\ntitle = \"E\"\npatterns = []\npage = \"acme.board.main\"\n"
        ))
        .contains("at least one pattern")
    );
    // A page starts the extension by default.
    let manifest = parse(page).unwrap();
    assert_eq!(
        manifest
            .activation
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["onPage:acme.board.main"]
    );
}

#[test]
fn an_unshown_page_does_not_start_the_extension() {
    let rig = rig(MANIFEST, "vireo.log('started')");
    assert!(!rig.host.is_active("acme.board"));
    assert!(
        rig.host
            .view_event("acme.board.unknown", ViewEvent::Show, 1)
            .is_err()
    );
}
