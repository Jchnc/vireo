//! The script API of version 1, driven through a host whose "interface" is
//! the test: it reads the requests and answers the questions.

// Helpers unwrap freely: a panic is the failure report in a test.
#![allow(clippy::unwrap_used)]

mod support;

use std::fs;

use ropey::Rope;
use serde_json::json;
use support::{Collector, command_manifest, host, make};
use tempfile::TempDir;
use vireo_extensions::{
    CommandContext, DecorationKind, EditorSnapshot, Event, Folder, Host, Level, Position, Request,
    RowsSide, Selection, TextEdit, Token, Tone,
};

const ID: &str = "acme.demo";

fn start(script: &str, manifest: &str) -> (Host, std::sync::Arc<Collector>, TempDir) {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(vireo_extensions::Limits::default());
    let manifest = format!(
        "{manifest}
{}",
        command_manifest(ID, "run")
    );
    let extension = make(root.path(), ID, &manifest, script);
    host.register(std::slice::from_ref(&extension));
    (host, collector, root)
}

fn run(host: &Host) {
    host.run_command("acme.demo.run", CommandContext::default())
        .unwrap();
}

fn command(script: &str) -> String {
    format!("vireo.commands.register(\"acme.demo.run\", function(ctx)\n{script}\nend)")
}

fn snapshot(text: &str) -> EditorSnapshot {
    EditorSnapshot {
        file: Some("a.rs".into()),
        language: Some("Rust".into()),
        text: Rope::from_str(text),
        selections: vec![Selection {
            anchor: Position::new(0, 2),
            head: Position::new(1, 1),
        }],
        version: 7,
    }
}

fn token_of(request: &Request) -> Token {
    match request {
        Request::Pick { token, .. }
        | Request::Input { token, .. }
        | Request::ReadClipboard { token }
        | Request::ShowMessage {
            token: Some(token), ..
        }
        | Request::Edit {
            token: Some(token), ..
        } => token.clone(),
        other => panic!("not a question: {other:?}"),
    }
}

fn is_question(request: &Request) -> bool {
    matches!(
        request,
        Request::Pick { .. } | Request::Input { .. } | Request::ReadClipboard { .. }
    )
}

#[test]
fn await_turns_callbacks_into_straight_line_code() {
    let (host, collector, _root) = start(
        &command(
            r#"
            vireo.async(function()
                local index = vireo.await(vireo.window.pick, { "red", { label = "green", detail = "go" } }, { placeholder = "Color" })
                local name = vireo.await(vireo.window.input, { prompt = "Name", value = "x" })
                local clip = vireo.await(vireo.clipboard.read)
                vireo.window.show_message(`{index}|{name}|{clip}`)
            end)
            "#,
        ),
        "permissions = [\"clipboard:read\"]\n",
    );
    run(&host);

    let pick = collector.wait_for(1, is_question).remove(0);
    let Request::Pick {
        items, placeholder, ..
    } = &pick
    else {
        panic!("{pick:?}")
    };
    assert_eq!(items[0].label, "red");
    assert_eq!(items[1].detail.as_deref(), Some("go"));
    assert_eq!(placeholder.as_deref(), Some("Color"));
    host.answer(&token_of(&pick), Ok(json!(1)));

    let input = collector.wait_for(2, is_question).remove(1);
    let Request::Input { prompt, value, .. } = &input else {
        panic!("{input:?}")
    };
    assert_eq!((prompt.as_deref(), value.as_str()), (Some("Name"), "x"));
    host.answer(&token_of(&input), Ok(json!("Ada")));

    let clipboard = collector.wait_for(3, is_question).remove(2);
    host.answer(&token_of(&clipboard), Ok(json!("copied")));

    assert_eq!(collector.wait_messages(1), ["2|Ada|copied"]);
}

#[test]
fn the_clipboard_can_be_read_only_with_its_permission() {
    let probe = command(
        "
        vireo.window.show_message(`{vireo.clipboard.read ~= nil}|{vireo.clipboard.write ~= nil}`)
        ",
    );
    let (host, collector, _root) = start(&probe, "");
    run(&host);
    assert_eq!(collector.wait_messages(1), ["false|true"]);

    let (host, collector, _root) = start(
        &probe,
        "permissions = [\"clipboard:read\"]
",
    );
    run(&host);
    assert_eq!(collector.wait_messages(1), ["true|true"]);
}

#[test]
fn a_dismissed_question_gives_nil_and_a_failure_gives_an_error() {
    let (host, collector, _root) = start(
        &command(
            r#"
            vireo.window.pick({ "a" }, function(index, err) vireo.window.show_message(`{index}/{err}`) end)
            vireo.clipboard.read(function(text, err) vireo.window.show_message(`{text}/{err}`) end)
            "#,
        ),
        "permissions = [\"clipboard:read\"]\n",
    );
    run(&host);
    let questions = collector.wait_for(2, is_question);
    host.answer(&token_of(&questions[0]), Ok(json!(null)));
    host.answer(&token_of(&questions[1]), Err("denied".into()));
    assert_eq!(collector.wait_messages(2), ["nil/nil", "nil/denied"]);
}

#[test]
fn messages_offer_actions_and_report_the_choice() {
    let (host, collector, _root) = start(
        &command(
            r#"
            vireo.window.show_message("Plain", "warning")
            vireo.window.show_message("Ask", { level = "error", actions = { "Open", "Later" } }, function(choice)
                vireo.window.set_status("choice", tostring(choice))
            end)
            "#,
        ),
        "",
    );
    run(&host);
    let shown = collector.wait_for(2, |r| matches!(r, Request::ShowMessage { .. }));
    assert!(matches!(
        &shown[0],
        Request::ShowMessage { level: Level::Warning, actions, token: None, .. } if actions.is_empty()
    ));
    let Request::ShowMessage {
        level,
        actions,
        token: Some(token),
        ..
    } = &shown[1]
    else {
        panic!("{:?}", shown[1])
    };
    assert_eq!(*level, Level::Error);
    assert_eq!(actions, &["Open", "Later"]);
    host.answer(token, Ok(json!(1)));
    let status = collector.wait_for(1, |r| matches!(r, Request::SetStatus { .. }));
    assert!(matches!(&status[0], Request::SetStatus { text: Some(text), .. } if text == "2"));
}

#[test]
fn status_items_take_text_icon_and_tooltip() {
    let (host, collector, _root) = start(
        &command(
            r#"
            vireo.window.set_status("words", { text = "12 words", icon = "type", tooltip = "Count" })
            "#,
        ),
        "",
    );
    run(&host);
    let got = collector.wait_for(1, |r| matches!(r, Request::SetStatus { .. }));
    assert_eq!(
        got[0],
        Request::SetStatus {
            extension: ID.into(),
            key: "words".into(),
            text: Some("12 words".into()),
            icon: Some("type".into()),
            tooltip: Some("Count".into()),
        }
    );
}

#[test]
fn the_editor_is_read_from_the_snapshot_the_interface_pushed() {
    let (host, collector, _root) = start(
        &command(
            r#"
            local e = vireo.editor
            local c, s = e.cursor(), e.selection()
            vireo.window.show_message(table.concat({
                e.path(), e.language(), e.line_count(), e.line(2), tostring(e.line(9)),
                `{c.line}:{c.col}`, `{s.from.line}:{s.from.col}-{s.to.line}:{s.to.col}`,
                #e.selections(), e.selected_text(), tostring(e.text() == "abc\ndef\n"),
            }, "|"))
            "#,
        ),
        "",
    );
    host.set_editor(Some(snapshot("abc\ndef\n")));
    run(&host);
    // Selection runs from line 1 column 3 to line 2 column 2 (both counted from 1).
    assert_eq!(
        collector.wait_messages(1),
        ["a.rs|Rust|3|def|nil|2:2|1:3-2:2|1|c\nd|true"]
    );
}

#[test]
fn without_an_editor_reads_give_nil() {
    let (host, collector, _root) = start(
        &command(
            "
            vireo.window.show_message(`{vireo.editor.path()}|{vireo.editor.text()}|{vireo.editor.cursor()}`)
            ",
        ),
        "",
    );
    run(&host);
    assert_eq!(collector.wait_messages(1), ["nil|nil|nil"]);
    host.set_editor(Some(snapshot("x")));
    host.set_editor(None);
}

#[test]
fn edits_are_checked_against_the_document_and_sent_as_one_request() {
    let (host, collector, _root) = start(
        &command(
            r#"
            local from, to = { line = 2, col = 1 }, { line = 2, col = 4 }
            vireo.editor.edit({
                { from = { line = 1, col = 1 }, text = "// " },
                { from = from, to = to, text = "DEF" },
            }, function(ok, err) vireo.window.show_message(`{ok}/{err}`) end)
            print(pcall(vireo.editor.edit, { { from = { line = 9, col = 1 }, text = "x" } }))
            for _, bad in {
                { { from = { line = 1, col = 1 }, to = { line = 1, col = 3 }, text = "" },
                  { from = { line = 1, col = 2 }, text = "" } },
                { { from = { line = 1, col = 9 }, text = "" } },
                { { from = { line = 0, col = 1 }, text = "" } },
                { { from = { line = 1, col = 3 }, to = { line = 1, col = 1 }, text = "" } },
            } do
                local ok, message = pcall(vireo.editor.edit, bad)
                vireo.window.set_status("bad", tostring(ok) .. " " .. tostring(message))
            end
            "#,
        ),
        "",
    );
    host.set_editor(Some(snapshot("abc\ndef\n")));
    run(&host);

    let edit = collector
        .wait_for(1, |r| matches!(r, Request::Edit { .. }))
        .remove(0);
    let Request::Edit {
        file,
        version,
        edits,
        token,
        ..
    } = &edit
    else {
        panic!("{edit:?}")
    };
    assert_eq!((file.as_deref(), *version), (Some("a.rs"), 7));
    assert_eq!(
        edits,
        &[
            TextEdit {
                start: Position::new(0, 0),
                end: Position::new(0, 0),
                text: "// ".into()
            },
            TextEdit {
                start: Position::new(1, 0),
                end: Position::new(1, 3),
                text: "DEF".into()
            },
        ]
    );
    host.answer(token.as_ref().unwrap(), Err("the document changed".into()));
    assert_eq!(collector.wait_messages(1), ["nil/the document changed"]);

    let rejected = collector.wait_for(4, |r| matches!(r, Request::SetStatus { .. }));
    let texts: Vec<String> = rejected
        .into_iter()
        .map(|r| match r {
            Request::SetStatus { text, .. } => text.unwrap(),
            _ => unreachable!(),
        })
        .collect();
    assert!(texts[0].contains("must not overlap"), "{texts:?}");
    assert!(texts[1].contains("past the end of line 1"), "{texts:?}");
    assert!(texts[2].contains("from 1"), "{texts:?}");
    assert!(texts[3].contains("comes before"), "{texts:?}");
    assert_eq!(
        collector
            .requests()
            .iter()
            .filter(|r| matches!(r, Request::Edit { .. }))
            .count(),
        1,
        "rejected edits are never sent"
    );
}

#[test]
fn decorations_are_validated_sorted_and_owned_by_the_extension() {
    let (host, collector, _root) = start(
        &command(
            r#"
            vireo.decorations.set(nil, {
                { line = 3, icon = "bug", tone = "error" },
                { line = 1, highlight = true, tone = "warning" },
                { line = 2, after = "  todo", tone = "info" },
                { line = 2, after = "plain" },
                { from = { line = 1, col = 2 }, to = { line = 1, col = 5 }, underline = true, tone = "error" },
            })
            vireo.decorations.set("b.rs", {})
            vireo.decorations.clear()
            for _, bad in {
                { { line = 1 } },
                { { line = 1, highlight = true, icon = "bug" } },
                { { line = 0, highlight = true } },
                { { line = 1, highlight = true, tone = "loud" } },
                { { line = 1, icon = "Bug!" } },
                { { from = { line = 1, col = 3 }, to = { line = 1, col = 3 }, underline = true } },
            } do
                local ok, message = pcall(vireo.decorations.set, "a.rs", bad)
                vireo.window.set_status("bad", tostring(ok) .. " " .. tostring(message))
            end
            "#,
        ),
        "",
    );
    host.set_editor(Some(snapshot("abc\ndef\n")));
    run(&host);

    let sets = collector.wait_for(3, |r| {
        matches!(
            r,
            Request::Decorate { .. } | Request::ClearDecorations { .. }
        )
    });
    let Request::Decorate { file, items, .. } = &sets[0] else {
        panic!("{:?}", sets[0])
    };
    assert_eq!(file, "a.rs", "nil means the active file");
    let lines: Vec<u32> = items.iter().map(|d| d.start.line).collect();
    assert_eq!(lines, [0, 0, 1, 1, 2]);
    assert!(
        items
            .iter()
            .any(|d| d.kind == DecorationKind::After("plain".into()) && d.tone == Tone::Muted),
        "after text is muted unless told otherwise"
    );
    assert!(items.iter().any(|d| d.kind == DecorationKind::Underline
        && d.start == Position::new(0, 1)
        && d.end == Position::new(0, 4)));
    assert!(
        matches!(&sets[1], Request::Decorate { file, items, .. } if file == "b.rs" && items.is_empty())
    );
    assert!(matches!(&sets[2], Request::ClearDecorations { .. }));

    let statuses = collector.wait_for(6, |r| matches!(r, Request::SetStatus { .. }));
    assert_eq!(statuses.len(), 6, "every malformed list is refused");
}

#[test]
fn rows_between_lines_are_texts_or_pieces_that_may_run_a_command() {
    let (host, collector, _root) = start(
        &command(
            r#"
            vireo.decorations.set(nil, {
                { line = 2, below = "a note" },
                { line = 3, above = {
                    "one",
                    { { text = "ok", tone = "success" }, " and ", { text = "Run", command = "acme.demo.run", args = { name = "x" } } },
                } },
            })
            for _, bad in {
                { { line = 1, above = {} } },
                { { line = 1, above = 3 } },
                { { line = 1, above = { { { tone = "error" } } } } },
                { { line = 1, above = { { { text = "x", tone = "loud" } } } } },
                { { line = 1, above = "a", below = "b" } },
                { { line = 1, highlight = true, above = "a" } },
            } do
                local ok = pcall(vireo.decorations.set, "a.rs", bad)
                vireo.window.set_status("bad", tostring(ok))
            end
            "#,
        ),
        "",
    );
    host.set_editor(Some(snapshot(
        "abc
def
ghi
",
    )));
    run(&host);

    let sets = collector.wait_for(1, |r| matches!(r, Request::Decorate { .. }));
    let Request::Decorate { items, .. } = &sets[0] else {
        panic!("{:?}", sets[0])
    };
    assert_eq!(items.len(), 2);
    let DecorationKind::Rows { side, rows } = &items[0].kind else {
        panic!("{:?}", items[0])
    };
    assert_eq!(
        (*side, rows.len(), items[0].start.line),
        (RowsSide::Below, 1, 1)
    );
    assert_eq!(rows[0][0].text, "a note");
    assert_eq!(rows[0][0].tone, Tone::Muted);
    let DecorationKind::Rows { side, rows } = &items[1].kind else {
        panic!("{:?}", items[1])
    };
    assert_eq!((*side, rows.len(), rows[1].len()), (RowsSide::Above, 2, 3));
    assert_eq!(rows[1][0].tone, Tone::Success);
    assert_eq!(rows[1][2].command.as_deref(), Some("acme.demo.run"));
    assert_eq!(rows[1][2].args, Some(json!({ "name": "x" })));
    assert_eq!(rows[1][1].command, None);

    let statuses = collector.wait_for(6, |r| matches!(r, Request::SetStatus { .. }));
    assert_eq!(statuses.len(), 6, "every malformed block is refused");
}

#[test]
fn using_what_an_undeclared_permission_gives_tells_where_to_declare_it() {
    for (call, permission) in [
        ("vireo.process.run({ \"echo\" }, function() end)", "process"),
        (
            "vireo.workspace.write_file(\"a.txt\", \"x\")",
            "files:write",
        ),
        (
            "vireo.webview.open({ id = \"acme.demo.w\", html = \"x\" })",
            "webview",
        ),
        (
            "vireo.http.get(\"https://example.com\", function() end)",
            "network",
        ),
    ] {
        let (host, collector, _root) = start(&command(call), "");
        host.set_editor(Some(snapshot(
            "abc
",
        )));
        run(&host);
        let errors = collector.wait_for(1, |r| matches!(r, Request::ScriptError { .. }));
        let Request::ScriptError { message, .. } = &errors[0] else {
            panic!("{:?}", errors[0])
        };
        assert!(
            message.contains(&format!("`{permission}` permission")),
            "{call}: {message}"
        );
        assert!(message.contains("extension.toml"), "{message}");
    }
}

#[test]
fn events_reach_subscribers_with_file_and_language() {
    let (host, collector, _root) = start(
        r#"
        vireo.on("change", function(event) vireo.window.show_message(`change {event.file} {event.language}`) end)
        vireo.on("selection", function(event) vireo.window.show_message(`selection {event.file}`) end)
        vireo.on("active_editor", function(event) vireo.window.show_message(`active {event.file}`) end)
        "#,
        "activation = [\"onStartup\"]\n",
    );
    host.activate_on_startup();
    // Wait for the main script to subscribe: the request below is its proof.
    host.emit(Event::ActiveEditorChanged {
        file: Some("a.rs".into()),
        language: None,
    });
    assert_eq!(collector.wait_messages(1), ["active a.rs"]);
    host.emit(Event::Changed {
        file: Some("a.rs".into()),
        language: Some("Rust".into()),
    });
    host.emit(Event::SelectionChanged {
        file: Some("a.rs".into()),
        language: None,
    });
    assert_eq!(
        collector.wait_messages(3)[1..],
        ["change a.rs Rust", "selection a.rs"]
    );
}

#[test]
fn a_change_of_folders_reaches_subscribers_with_no_file() {
    let (host, collector, _root) = start(
        r#"
        vireo.on("folders", function(event) vireo.window.show_message(`folders {event.file}`) end)
        "#,
        "activation = [\"onStartup\"]
",
    );
    host.activate_on_startup();
    host.emit(Event::FoldersChanged);
    assert_eq!(collector.wait_messages(1), ["folders nil"]);
}

#[test]
fn an_unsubscribed_event_does_not_wake_the_extension() {
    let (host, collector, _root) = start(
        r#"
        vireo.on("save", function() vireo.window.show_message("saved") end)
        "#,
        "activation = [\"onStartup\"]\n",
    );
    host.activate_on_startup();
    host.emit(Event::Saved {
        file: "a.rs".into(),
        language: None,
    });
    assert_eq!(collector.wait_messages(1), ["saved"]);
    // The call is counted once its handler has returned.
    while host.profile(ID).unwrap().calls < 1 {
        std::thread::yield_now();
    }
    let before = host.profile(ID).unwrap().calls;
    for _ in 0..50 {
        host.emit(Event::Changed {
            file: None,
            language: None,
        });
    }
    host.emit(Event::Saved {
        file: "b.rs".into(),
        language: None,
    });
    collector.wait_messages(2);
    while host.profile(ID).unwrap().calls < before + 1 {
        std::thread::yield_now();
    }
    assert_eq!(host.profile(ID).unwrap().calls, before + 1);
}

#[test]
fn settings_have_defaults_and_report_changes() {
    let (host, collector, _root) = start(
        &format!(
            "{}\nvireo.on(\"setting\", function(e) vireo.window.show_message(`{{e.key}}={{tostring(e.value)}}`) end)",
            command(
                r#"
                local n = vireo.settings.get("goal")
                vireo.window.show_message(`goal {n} {vireo.settings.get("mode")} {pcall(vireo.settings.get, "nope")}`)
                "#
            )
        ),
        "[[settings]]\nkey = \"goal\"\ntype = \"number\"\ndefault = 500\nmax = 900\n\n\
         [[settings]]\nkey = \"mode\"\ntype = \"enum\"\noptions = [\"words\", \"lines\"]\n",
    );
    run(&host);
    assert_eq!(collector.wait_messages(1), ["goal 500 words false"]);

    let set = |goal: serde_json::Value| {
        let mut values = serde_json::Map::new();
        values.insert("goal".into(), goal);
        host.set_settings(ID, values);
    };
    set(json!(700));
    assert_eq!(collector.wait_messages(2)[1], "goal=700");
    // A value the manifest does not accept reads as the default.
    set(json!(5000));
    assert_eq!(collector.wait_messages(3)[2], "goal=500");
    run(&host);
    assert_eq!(collector.wait_messages(4)[3], "goal 500 words false");
}

#[test]
fn http_and_process_exist_only_with_their_permission() {
    let probe = command(
        "
        vireo.window.show_message(`{vireo.http ~= nil}|{vireo.process ~= nil}`)
        ",
    );
    let (host, collector, _root) = start(&probe, "");
    run(&host);
    assert_eq!(collector.wait_messages(1), ["false|false"]);

    let (host, collector, _root) = start(&probe, "permissions = [\"network\"]\n");
    run(&host);
    assert_eq!(collector.wait_messages(1), ["true|false"]);

    let (host, collector, _root) = start(&probe, "permissions = [\"process\", \"network\"]\n");
    run(&host);
    assert_eq!(collector.wait_messages(1), ["true|true"]);
}

#[test]
fn a_process_runs_off_thread_and_reports_its_output() {
    let (host, collector, _root) = start(
        &command(
            r#"
            vireo.process.run("cargo", { "--version" }, function(result, err)
                vireo.window.show_message(`{result.code}|{string.sub(result.stdout, 1, 5)}|{err}`)
            end)
            vireo.process.run("no-such-program-vireo", {}, function(result, err)
                vireo.window.show_message(`{result}|{err}`)
            end)
            "#,
        ),
        "permissions = [\"process\"]\n",
    );
    run(&host);
    let got = collector.wait_messages(2);
    assert!(got.contains(&"0|cargo|nil".to_owned()), "{got:?}");
    assert!(
        got.iter().any(|m| m.starts_with("nil|cannot start")),
        "{got:?}"
    );
}

#[test]
fn files_are_read_inside_the_project_unless_the_extension_may_leave_it() {
    let project = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    fs::write(project.path().join("notes.txt"), "inside").unwrap();
    fs::create_dir(project.path().join("src")).unwrap();
    fs::write(project.path().join("src").join("main.rs"), "fn main() {}").unwrap();
    fs::write(project.path().join("src").join("lib.rs"), "").unwrap();
    fs::write(outside.path().join("secret.txt"), "outside").unwrap();
    let secret = outside.path().join("secret.txt").display().to_string();
    let script = command(&format!(
        r#"
        vireo.workspace.read_file("notes.txt", function(text, err) vireo.window.show_message(`rel {{text}}`) end)
        vireo.workspace.read_file([==[{secret}]==], function(text, err)
            vireo.window.show_message(`out {{text}} {{err ~= nil}}`)
        end)
        vireo.workspace.find_files("src/*.rs", function(paths)
            table.sort(paths)
            vireo.window.show_message(`found {{#paths}}`)
        end)
        vireo.window.show_message(`folders {{#vireo.workspace.folders()}}`)
        "#
    ));
    for (permissions, expected) in [
        ("", "out nil true"),
        (
            "permissions = [\"files:outside-project\"]\n",
            "out outside false",
        ),
    ] {
        let (host, collector, _root) = start(&script, permissions);
        host.set_folders(vec![Folder::local(project.path())]);
        run(&host);
        let got = collector.wait_messages(4);
        assert!(got.contains(&"rel inside".to_owned()), "{got:?}");
        assert!(got.contains(&expected.to_owned()), "{got:?}");
        assert!(got.contains(&"found 2".to_owned()), "{got:?}");
        assert!(got.contains(&"folders 1".to_owned()), "{got:?}");
    }
}

#[test]
fn opening_a_file_reaches_only_what_reading_reaches() {
    let project = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    fs::write(project.path().join("notes.txt"), "inside").unwrap();
    fs::write(outside.path().join("secret.txt"), "outside").unwrap();
    let secret = outside.path().join("secret.txt").display().to_string();
    let script = command(&format!(
        r#"
        vireo.workspace.open("notes.txt")
        for _, path in {{ [==[{secret}]==], "../secret.txt" }} do
            local ok = pcall(vireo.workspace.open, path)
            vireo.window.show_message(`opened {{ok}}`)
        end
        "#
    ));
    for (permissions, expected) in [
        ("", "opened false"),
        ("permissions = [\"files:outside-project\"]\n", "opened true"),
    ] {
        let (host, collector, _root) = start(&script, permissions);
        host.set_folders(vec![Folder::local(project.path())]);
        run(&host);
        let messages = collector.wait_messages(2);
        assert_eq!(messages[0], expected, "{permissions}");
        let opened = collector.wait_for(1, |request| matches!(request, Request::OpenFile(_)));
        assert!(matches!(&opened[0], Request::OpenFile(path) if path.ends_with("notes.txt")));
        let reached = collector
            .requests()
            .iter()
            .filter(|request| matches!(request, Request::OpenFile(path) if path.ends_with("secret.txt")))
            .count();
        assert_eq!(reached > 0, expected == "opened true", "{permissions}");
    }
}

#[test]
fn the_profile_counts_activation_calls_and_memory() {
    let (host, collector, _root) = start(&command("vireo.window.show_message('hi')"), "");
    assert!(
        host.profile(ID).is_none(),
        "an extension that never ran has no profile"
    );
    run(&host);
    run(&host);
    collector.wait_messages(2);
    // A call is counted once it returns, which can be just after its message arrived.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let profile = loop {
        let profile = host.profile(ID).unwrap();
        if profile.calls >= 2 || std::time::Instant::now() > deadline {
            break profile;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(profile.calls, 2);
    assert!(profile.memory_bytes > 0);
    assert!(profile.max >= profile.mean());
    assert!(profile.total >= profile.max);
    assert!(profile.activation > std::time::Duration::ZERO);
    assert_eq!(host.profiles().len(), 1);
}

#[test]
fn running_a_command_by_id_is_a_request() {
    let (host, collector, _root) = start(
        &command("vireo.commands.run(\"Go to Line\") vireo.clipboard.write(\"x\")"),
        "",
    );
    run(&host);
    let got = collector.wait_for(2, |_| true);
    assert_eq!(
        got[0],
        Request::RunCommand {
            extension: ID.into(),
            id: "Go to Line".into()
        }
    );
    assert_eq!(got[1], Request::WriteClipboard("x".into()));
}

#[test]
fn select_asks_for_a_checked_range_and_a_cursor_is_an_empty_one() {
    let (host, collector, _root) = start(
        &command(
            r#"
            vireo.editor.select({ from = { line = 2, col = 1 }, to = { line = 2, col = 4 } })
            vireo.editor.select({ from = { line = 1, col = 2 } })
            local ok, message = pcall(vireo.editor.select, { from = { line = 3, col = 2 } })
            vireo.window.set_status("bad", tostring(ok) .. " " .. tostring(message))
            "#,
        ),
        "",
    );
    host.set_editor(Some(snapshot("abc\ndef\n")));
    run(&host);
    let got = collector.wait_for(2, |r| matches!(r, Request::Select { .. }));
    let select = |start: Position, end: Position| Request::Select {
        extension: ID.into(),
        file: Some("a.rs".into()),
        start,
        end,
    };
    assert_eq!(got[0], select(Position::new(1, 0), Position::new(1, 3)));
    assert_eq!(got[1], select(Position::new(0, 1), Position::new(0, 1)));
    let status = collector.wait_for(1, |r| matches!(r, Request::SetStatus { .. }));
    assert!(
        matches!(&status[0], Request::SetStatus { text: Some(text), .. } if text.contains("past the end") || text.contains("outside the document")),
        "{status:?}"
    );
}
