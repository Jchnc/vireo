//! Language providers written in Luau, asked through the host the way the interface asks them.

// Helpers unwrap freely: a panic is the failure report in a test.
#![allow(clippy::unwrap_used)]

mod support;

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use futures::executor::block_on;
use ropey::Rope;
use serde_json::json;
use support::{Collector, WAIT, host, make};
use tempfile::TempDir;
use vireo_extensions::{
    Cancel, CommandContext, Document, EditorSnapshot, Host, Position, Provided, ProviderInfo,
    ProviderKind, ProviderRequest, Query, Request, Selection,
};

const ID: &str = "acme.lang";

fn start(script: &str, manifest: &str) -> (Host, Arc<Collector>, TempDir) {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(vireo_extensions::Limits::default());
    let extension = make(root.path(), ID, manifest, script);
    host.register(std::slice::from_ref(&extension));
    host.activate(&extension).unwrap();
    (host, collector, root)
}

/// The one provider of `kind` for Markdown, once the script has registered it.
fn provider(host: &Host, kind: ProviderKind) -> ProviderInfo {
    let until = Instant::now() + WAIT;
    loop {
        if let Some(found) = host.providers(kind, Some("Markdown"), None).pop() {
            return found;
        }
        assert!(
            Instant::now() < until,
            "no {kind:?} provider was registered"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn document(text: &str) -> Document {
    Document {
        path: Some("notes.md".to_owned()),
        language: Some("Markdown".to_owned()),
        version: 3,
        text: Rope::from_str(text),
    }
}

fn request(text: &str, query: Query) -> ProviderRequest {
    ProviderRequest {
        document: document(text),
        query,
        cancel: Cancel::new(),
        indentation: None,
    }
}

fn ask(host: &Host, provider: &ProviderInfo, request: ProviderRequest) -> Result<Provided, String> {
    let provision = host.provide(provider, request);
    block_on(provision.answer).expect("the extension answered")
}

fn at(line: u32, column: u32) -> Query {
    Query::Position(Position::new(line, column))
}

#[test]
fn a_hover_provider_answers_with_what_it_returns() {
    let (host, _, _root) = start(
        r#"
        vireo.languages.register_hover("markdown", function(ctx)
            return "line " .. ctx.position.line .. " col " .. ctx.position.col ..
                " of " .. ctx.doc.line_count() .. ": " .. ctx.doc.line(2)
        end)
        "#,
        "",
    );
    let hover = provider(&host, ProviderKind::Hover);
    let answer = ask(&host, &hover, request("one\ntwo\n", at(1, 2))).unwrap();
    assert_eq!(answer, Provided::Hover("line 2 col 3 of 3: two".to_owned()));
}

#[test]
fn the_document_the_provider_reads_is_the_one_it_was_asked_about() {
    let (host, _, _root) = start(
        r#"
        vireo.languages.register_hover("markdown", function(ctx)
            return ctx.doc.path .. "|" .. ctx.doc.language .. "|" .. ctx.doc.version ..
                "|" .. ctx.doc.text()
        end)
        "#,
        "",
    );
    let hover = provider(&host, ProviderKind::Hover);
    let answer = ask(&host, &hover, request("# Title\n", at(0, 0))).unwrap();
    assert_eq!(
        answer,
        Provided::Hover("notes.md|Markdown|3|# Title".to_owned())
    );
}

#[test]
fn a_completion_provider_gets_the_word_and_the_trigger_and_may_set_its_triggers() {
    let (host, _, _root) = start(
        r##"
        vireo.languages.register_completion("markdown", function(ctx)
            return {
                items = { { label = ctx.word, kind = "keyword", detail = tostring(ctx.trigger) } },
                incomplete = true,
            }
        end, { triggers = { "@", "#" }, timeout_ms = 400 })
        "##,
        "",
    );
    let completion = provider(&host, ProviderKind::Completion);
    assert_eq!(completion.triggers, ['@', '#']);
    assert_eq!(completion.deadline, Duration::from_millis(400));
    let query = Query::Completion {
        position: Position::new(0, 7),
        trigger: Some('@'),
    };
    let Provided::Completion(list) = ask(&host, &completion, request("see @ab_1", query)).unwrap()
    else {
        panic!("not completions");
    };
    assert!(list.incomplete);
    assert_eq!(list.items[0].label, "ab");
    assert_eq!(list.items[0].detail.as_deref(), Some("@"));
}

#[test]
fn a_provider_may_answer_through_the_callback_it_is_given() {
    let (host, collector, _root) = start(
        r#"
        vireo.languages.register_hover("markdown", function(ctx, reply)
            vireo.clipboard.read(function(text)
                reply("clipboard: " .. text)
            end)
        end)
        "#,
        "permissions = [\"clipboard:read\"]\n",
    );
    let hover = provider(&host, ProviderKind::Hover);
    let provision = host.provide(&hover, request("x", at(0, 0)));
    let asked = collector.wait_for(1, |request| {
        matches!(request, Request::ReadClipboard { .. })
    });
    let Request::ReadClipboard { token } = &asked[0] else {
        unreachable!()
    };
    host.answer(token, Ok(json!("copied")));
    let answer = block_on(provision.answer).unwrap().unwrap();
    assert_eq!(answer, Provided::Hover("clipboard: copied".to_owned()));
}

#[test]
fn a_provider_may_wait_with_await_and_answer_by_returning() {
    let (host, collector, _root) = start(
        r#"
        vireo.languages.register_hover("markdown", function(ctx)
            local text = vireo.await(vireo.clipboard.read)
            return "awaited " .. text
        end)
        "#,
        "permissions = [\"clipboard:read\"]\n",
    );
    let hover = provider(&host, ProviderKind::Hover);
    let provision = host.provide(&hover, request("x", at(0, 0)));
    let asked = collector.wait_for(1, |request| {
        matches!(request, Request::ReadClipboard { .. })
    });
    let Request::ReadClipboard { token } = &asked[0] else {
        unreachable!()
    };
    host.answer(token, Ok(json!("later")));
    let answer = block_on(provision.answer).unwrap().unwrap();
    assert_eq!(answer, Provided::Hover("awaited later".to_owned()));
}

#[test]
fn a_provider_that_has_nothing_to_say_answers_at_once() {
    let (host, _, _root) = start(
        r#"vireo.languages.register_hover("markdown", function(ctx) end)"#,
        "",
    );
    let hover = provider(&host, ProviderKind::Hover);
    let answer = ask(&host, &hover, request("x", at(0, 0))).unwrap();
    assert_eq!(answer, Provided::Hover(String::new()));
}

#[test]
fn a_mistake_in_a_provider_is_its_answer_and_not_a_notice() {
    let (host, collector, _root) = start(
        r#"
        vireo.languages.register_hover("markdown", function(ctx)
            error("no luck")
        end)
        vireo.languages.register_symbols("markdown", function(ctx)
            return { { name = 3 } }
        end)
        "#,
        "",
    );
    let hover = provider(&host, ProviderKind::Hover);
    let error = ask(&host, &hover, request("x", at(0, 0))).unwrap_err();
    assert!(error.contains("no luck"), "{error}");
    let symbols = provider(&host, ProviderKind::Symbols);
    let error = ask(&host, &symbols, request("x", Query::Document)).unwrap_err();
    assert!(
        error.contains("symbol 1") && error.contains("`name` must be text"),
        "{error}"
    );
    assert!(
        !collector
            .requests()
            .iter()
            .any(|request| matches!(request, Request::ScriptError { .. })),
        "provider errors are not script errors"
    );
}

#[test]
fn a_provider_that_runs_past_its_deadline_is_stopped_and_the_extension_keeps_working() {
    let (host, collector, _root) = start(
        r#"
        vireo.languages.register_hover("markdown", function(ctx)
            while true do end
        end, { timeout_ms = 100 })
        vireo.languages.register_folding("markdown", function(ctx)
            return { { from = 1, to = 3 } }
        end)
        "#,
        "",
    );
    let hover = provider(&host, ProviderKind::Hover);
    assert_eq!(hover.deadline, Duration::from_millis(100));
    let started = Instant::now();
    let error = ask(&host, &hover, request("x", at(0, 0))).unwrap_err();
    assert!(error.contains("time budget"), "{error}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    let folding = provider(&host, ProviderKind::Folding);
    let answer = ask(&host, &folding, request("a\nb\nc\n", Query::Document)).unwrap();
    assert!(matches!(answer, Provided::Folds(folds) if folds.len() == 1));
    assert!(
        !collector
            .requests()
            .iter()
            .any(|request| matches!(request, Request::ScriptError { .. }))
    );
}

#[test]
fn a_cancelled_request_is_never_run() {
    let (host, collector, _root) = start(
        r#"
        vireo.languages.register_hover("markdown", function(ctx)
            vireo.window.show_message("asked")
        end)
        vireo.languages.register_symbols("markdown", function(ctx)
            vireo.window.show_message("symbols")
            return {}
        end)
        "#,
        "",
    );
    let hover = provider(&host, ProviderKind::Hover);
    let symbols = provider(&host, ProviderKind::Symbols);
    let cancelled = request("x", at(0, 0));
    cancelled.cancel.cancel();
    let provision = host.provide(&hover, cancelled);
    assert!(
        block_on(provision.answer).is_err(),
        "no answer for a cancelled request"
    );
    // The thread works through its queue in order, so once this one is answered the first
    // would have run.
    ask(&host, &symbols, request("x", Query::Document)).unwrap();
    assert_eq!(collector.wait_messages(1), ["symbols"]);
}

#[test]
fn a_request_that_waited_past_its_deadline_is_dropped() {
    let (host, collector, _root) = start(
        r#"
        vireo.commands.register("acme.lang.slow", function()
            local stop = os.clock() + 0.4
            while os.clock() < stop do end
        end)
        vireo.languages.register_hover("markdown", function(ctx)
            vireo.window.show_message("late")
            return "x"
        end, { timeout_ms = 100 })
        vireo.languages.register_folding("markdown", function(ctx)
            vireo.window.show_message("on time")
        end)
        "#,
        "[[commands]]\nid = \"acme.lang.slow\"\ntitle = \"Slow\"\n",
    );
    let hover = provider(&host, ProviderKind::Hover);
    let folding = provider(&host, ProviderKind::Folding);
    host.run_command("acme.lang.slow", CommandContext::default())
        .unwrap();
    let late = host.provide(&hover, request("x", at(0, 0)));
    assert!(block_on(late.answer).is_err(), "dropped, not answered late");
    ask(&host, &folding, request("x", Query::Document)).unwrap();
    assert_eq!(collector.wait_messages(1), ["on time"]);
}

#[test]
fn selectors_take_languages_and_patterns() {
    let (host, _, _root) = start(
        r#"
        vireo.languages.register_hover({ languages = { "toml" }, patterns = { ".env*" } },
            function() return "x" end)
        vireo.languages.register_folding({ "rust", "go" }, function() return {} end)
        "#,
        "",
    );
    let until = Instant::now() + WAIT;
    while !host.has_providers(ProviderKind::Folding) {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        host.providers(ProviderKind::Hover, Some("TOML"), None)
            .len(),
        1
    );
    assert_eq!(
        host.providers(ProviderKind::Hover, None, Some("C:\\app\\.env.local"))
            .len(),
        1
    );
    assert_eq!(
        host.providers(ProviderKind::Hover, Some("Rust"), Some("a.rs")),
        []
    );
    assert_eq!(
        host.providers(ProviderKind::Folding, Some("Go"), None)
            .len(),
        1
    );
}

#[test]
fn registering_wrongly_says_what_to_do() {
    let (_host, collector, _root) = start(
        r#"
        vireo.languages.register_completion("markdown", function() end, { speed = 1 })
        "#,
        "",
    );
    let error = collector.wait_error();
    assert!(
        error.contains("unknown option `speed`") && error.contains("`triggers`"),
        "{error}"
    );
}

#[test]
fn deactivating_an_extension_removes_its_providers() {
    let (host, _, _root) = start(
        r#"vireo.languages.register_hover("markdown", function() return "x" end)"#,
        "",
    );
    provider(&host, ProviderKind::Hover);
    host.deactivate(ID);
    assert!(!host.has_providers(ProviderKind::Hover));
    assert_eq!(
        host.providers(ProviderKind::Hover, Some("Markdown"), None),
        []
    );
}

#[test]
fn formatting_gets_the_indentation_and_may_return_the_whole_text() {
    let (host, _, _root) = start(
        r#"
        vireo.languages.register_formatter("markdown", function(ctx)
            return ctx.doc.text():upper() .. ctx.options.tab_size ..
                (ctx.options.insert_spaces and "s" or "t")
        end)
        "#,
        "",
    );
    let formatter = provider(&host, ProviderKind::Format);
    let mut asked = request("ab", Query::Document);
    asked.indentation = Some((4, true));
    let answer = ask(&host, &formatter, asked).unwrap();
    assert_eq!(answer, Provided::Text("AB4s".to_owned()));
}

#[test]
fn a_diagnostics_collection_reports_the_text_it_was_set_for() {
    let (host, collector, _root) = start(
        r#"
        local lint = vireo.diagnostics.create("todo")
        vireo.commands.register("acme.lang.run", function()
            lint.set("notes.md", {
                { from = { line = 1, col = 1 }, to = { line = 1, col = 5 },
                  message = "Resolve this", severity = "warning", code = "T1",
                  fixes = { { title = "Remove", edits = { { from = { line = 1, col = 1 },
                      to = { line = 1, col = 5 }, text = "" } } } } },
            })
            lint.clear("other.md")
            lint.clear()
        end)
        "#,
        "[[commands]]\nid = \"acme.lang.run\"\ntitle = \"Run\"\n",
    );
    host.set_editor(Some(EditorSnapshot {
        file: Some("notes.md".to_owned()),
        language: Some("Markdown".to_owned()),
        text: Rope::from_str("TODO: x\n"),
        selections: vec![Selection::default()],
        version: 9,
    }));
    host.run_command("acme.lang.run", CommandContext::default())
        .unwrap();
    let set = collector.wait_for(1, |request| matches!(request, Request::Diagnostics { .. }));
    let Request::Diagnostics {
        collection,
        file,
        text,
        items,
        ..
    } = &set[0]
    else {
        unreachable!()
    };
    assert_eq!((collection.as_str(), file.as_str()), ("todo", "notes.md"));
    let (version, rope) = text.as_ref().expect("the file is the active editor");
    assert_eq!((*version, rope.to_string()), (9, "TODO: x\n".to_owned()));
    assert_eq!(items[0].message, "Resolve this");
    assert_eq!(items[0].fixes[0].edits[0].end, Position::new(0, 4));
    let cleared = collector.wait_for(2, |request| {
        matches!(request, Request::ClearDiagnostics { .. })
    });
    assert!(matches!(
        &cleared[1],
        Request::ClearDiagnostics { file: None, collection, .. } if collection == "todo"
    ));
}

#[test]
fn a_bad_diagnostic_is_an_error_naming_it() {
    let (host, collector, _root) = start(
        r#"
        local lint = vireo.diagnostics.create("lint")
        vireo.commands.register("acme.lang.run", function()
            lint.set("a.md", { { message = "no place" } })
        end)
        "#,
        "[[commands]]\nid = \"acme.lang.run\"\ntitle = \"Run\"\n",
    );
    host.run_command("acme.lang.run", CommandContext::default())
        .unwrap();
    let error = collector.wait_error();
    assert!(
        error.contains("diagnostic 1") && error.contains("from"),
        "{error}"
    );
}

#[test]
fn a_command_run_by_a_lens_gets_its_args() {
    let (host, collector, _root) = start(
        r#"
        vireo.commands.register("acme.lang.run", function(ctx)
            vireo.window.show_message(ctx.args.name .. ctx.args.count)
        end)
        "#,
        "[[commands]]\nid = \"acme.lang.run\"\ntitle = \"Run\"\n",
    );
    host.run_command(
        "acme.lang.run",
        CommandContext {
            args: Some(json!({ "name": "n", "count": 2 })),
            ..CommandContext::default()
        },
    )
    .unwrap();
    assert_eq!(collector.wait_messages(1), ["n2"]);
}

#[test]
fn what_an_extension_provides_is_listed_with_what_it_is_for() {
    let (host, _, _root) = start(
        r#"
        vireo.languages.register_hover({ languages = { "toml" }, patterns = { ".env*" } },
            function() return "x" end)
        vireo.languages.register_folding("markdown", function() return {} end)
        "#,
        "",
    );
    provider(&host, ProviderKind::Folding);
    assert_eq!(
        host.provided_by(ID),
        [
            (ProviderKind::Hover, "toml, .env*".to_owned()),
            (ProviderKind::Folding, "markdown".to_owned()),
        ]
    );
    assert_eq!(host.provided_by("acme.other"), []);
}

/// What providers cost, for the commit that adds them: the lookup that runs before every
/// question, and the whole way of one question through the extension's thread and back.
#[test]
#[ignore = "timing"]
fn timing_the_lookup_and_a_question() {
    let (host, _, _root) = start(
        r#"
        vireo.languages.register_hover("markdown", function(ctx) return "x" end)
        vireo.languages.register_hover("toml", function(ctx) return "x" end)
        vireo.languages.register_hover({ patterns = { ".env*", "*.ini" } }, function(ctx) return "x" end)
        "#,
        "",
    );
    let hover = provider(&host, ProviderKind::Hover);
    while host
        .providers(ProviderKind::Hover, Some("TOML"), None)
        .is_empty()
        || host
            .providers(ProviderKind::Hover, None, Some(".env"))
            .is_empty()
    {
        thread::sleep(Duration::from_millis(2));
    }
    let rounds: u32 = 200_000;
    let started = Instant::now();
    for _ in 0..rounds {
        std::hint::black_box(host.providers(ProviderKind::Hover, Some("Rust"), Some("a.rs")));
    }
    eprintln!("lookup, no match:  {:?} each", started.elapsed() / rounds);
    let started = Instant::now();
    for _ in 0..rounds {
        std::hint::black_box(host.providers(ProviderKind::Hover, Some("Markdown"), Some("a.md")));
    }
    eprintln!("lookup, one match: {:?} each", started.elapsed() / rounds);
    let started = Instant::now();
    for _ in 0..rounds {
        std::hint::black_box(host.providers(ProviderKind::Completion, Some("Rust"), None));
    }
    eprintln!(
        "lookup, no provider of the kind: {:?} each",
        started.elapsed() / rounds
    );

    let text = "word ".repeat(20_000);
    let mut times = Vec::new();
    for _ in 0..500 {
        let asked = Instant::now();
        let provision = host.provide(&hover, request(&text, at(0, 3)));
        block_on(provision.answer).unwrap().unwrap();
        times.push(asked.elapsed());
    }
    times.sort();
    eprintln!(
        "a question on a 100 KB document: median {:?}, p95 {:?}",
        times[250], times[475]
    );
}
