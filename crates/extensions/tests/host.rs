// Helpers unwrap freely: a panic is the failure report in a test.
#![allow(clippy::unwrap_used)]

use std::fmt::Debug;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event as TraceEvent, Metadata, Subscriber};
use vireo_extensions::{
    CommandContext, Event, ExtensionError, Folder, Level, Limits, MAX_TEXT_BYTES, Request,
};

mod support;

use support::{Collector, WAIT, command_manifest, host, make, quick_limits};

fn messages(texts: &[&str]) -> Vec<String> {
    texts.iter().map(ToString::to_string).collect()
}

#[test]
fn activation_runs_main_once_in_a_named_thread() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.hello",
        "",
        "vireo.window.show_message(vireo.extension.id .. ' ' .. vireo.extension.name .. ' ' .. vireo.extension.version, 'warning')",
    );
    host.activate(&ext).unwrap();
    host.activate(&ext).unwrap();
    assert!(host.is_active("acme.hello"));

    let requests = collector.wait_for(1, |_| true);
    assert_eq!(
        requests[0],
        Request::ShowMessage {
            extension: "acme.hello".into(),
            level: Level::Warning,
            text: "acme.hello Test acme.hello 1.0.0".into(),
            actions: Vec::new(),
            token: None,
        }
    );
    // A third, synchronized activation proves the script did not run twice.
    host.activate(&ext).unwrap();
    thread::sleep(Duration::from_millis(100));
    assert_eq!(collector.requests().len(), 1);
    assert_eq!(
        collector.seen.lock().unwrap()[0].1.as_deref(),
        Some("ext-acme.hello")
    );
}

#[test]
fn one_extension_stops_without_touching_the_others() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let first = make(
        root.path(),
        "acme.first",
        "",
        "vireo.window.show_message('first')",
    );
    let second = make(
        root.path(),
        "acme.second",
        "",
        "vireo.window.show_message('second')",
    );
    host.activate(&first).unwrap();
    host.activate(&second).unwrap();
    collector.wait_messages(2);

    host.deactivate("acme.first");
    host.deactivate("acme.unknown");
    assert!(!host.is_active("acme.first"));
    assert!(host.is_active("acme.second"));

    // Starting it again runs its script again, in a fresh VM.
    host.activate(&first).unwrap();
    assert!(host.is_active("acme.first"));
    assert_eq!(collector.wait_messages(3).len(), 3);
}

#[test]
fn stopping_one_extension_returns_promptly_even_while_its_script_runs() {
    let root = TempDir::new().unwrap();
    let (host, _collector) = host(Limits {
        time_budget: Duration::from_secs(60),
        ..Limits::default()
    });
    let idle = make(root.path(), "acme.idle", "", "vireo.log('idle')");
    let busy = make(root.path(), "acme.busy", "", "while true do end");
    host.activate(&idle).unwrap();
    host.activate(&busy).unwrap();
    thread::sleep(Duration::from_millis(100));

    let started = Instant::now();
    host.deactivate("acme.idle");
    host.deactivate("acme.busy");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(!host.is_active("acme.idle") && !host.is_active("acme.busy"));
}

#[test]
fn the_profile_counts_what_an_extension_has_cost() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.cost",
        &command_manifest("acme.cost", "go"),
        "vireo.commands.register('acme.cost.go', function() vireo.window.show_message('x') end)",
    );
    assert!(host.profile("acme.cost").is_none());
    host.activate(&ext).unwrap();
    host.register(&[ext]);
    let started = host.profile("acme.cost").unwrap();
    assert_eq!(started.calls, 0);
    for _ in 0..3 {
        host.run_command("acme.cost.go", CommandContext::default())
            .unwrap();
    }
    collector.wait_messages(3);
    // The count follows the message by a moment: the call ends after it.
    let deadline = Instant::now() + WAIT;
    while host.profile("acme.cost").unwrap().calls < 3 {
        assert!(Instant::now() < deadline, "the calls were not counted");
        thread::sleep(Duration::from_millis(5));
    }
    let profile = host.profile("acme.cost").unwrap();
    assert_eq!(profile.calls, 3);
    assert!(profile.total >= profile.max && profile.max > Duration::ZERO);
    assert!(profile.memory_bytes > 0);
    assert!(profile.mean() <= profile.max);
}

#[test]
fn commands_receive_context_and_issue_requests() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.words",
        &command_manifest("acme.words", "count"),
        r#"
        vireo.commands.register("acme.words.count", function(ctx)
            local words = 0
            for _ in string.gmatch(ctx.text or "", "%S+") do words += 1 end
            vireo.window.set_status("words", words .. " words")
            vireo.window.set_status("gone", nil)
            vireo.window.show_message(`{ctx.file}|{ctx.language}|{ctx.selection}|{ctx.text == nil}`)
            vireo.editor.insert("ins")
            vireo.editor.replace_selection("rep")
            vireo.workspace.open("src/main.rs")
        end)
        "#,
    );
    host.set_folders(vec![Folder::local(root.path())]);
    host.register(std::slice::from_ref(&ext));
    assert!(!host.is_active("acme.words"), "activation is lazy");

    host.run_command(
        "acme.words.count",
        CommandContext {
            file: Some("a.rs".into()),
            language: Some("Rust".into()),
            selection: "sel".into(),
            text: Some("one two  three".into()),
            ..CommandContext::default()
        },
    )
    .unwrap();
    assert!(host.is_active("acme.words"));

    let got = collector.wait_for(5, |request| !matches!(request, Request::OpenFile(_)));
    let id = || "acme.words".to_owned();
    assert_eq!(
        got,
        vec![
            Request::SetStatus {
                extension: id(),
                key: "words".into(),
                text: Some("3 words".into()),
                icon: None,
                tooltip: None,
            },
            Request::SetStatus {
                extension: id(),
                key: "gone".into(),
                text: None,
                icon: None,
                tooltip: None,
            },
            Request::ShowMessage {
                extension: id(),
                level: Level::Info,
                text: "a.rs|Rust|sel|false".into(),
                actions: Vec::new(),
                token: None,
            },
            Request::InsertText("ins".into()),
            Request::ReplaceSelection("rep".into()),
        ]
    );
    let opened = collector.wait_for(1, |request| matches!(request, Request::OpenFile(_)));
    assert!(
        matches!(&opened[..], [Request::OpenFile(path)] if Path::new(path).ends_with("src/main.rs")),
        "{opened:?}"
    );
}

#[test]
fn absent_context_fields_are_nil_and_big_documents_are_dropped() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.ctx",
        &command_manifest("acme.ctx", "show"),
        r#"
        vireo.commands.register("acme.ctx.show", function(ctx)
            vireo.window.show_message(`{ctx.file == nil} {ctx.language == nil} {#ctx.selection} {ctx.text == nil}`)
        end)
        "#,
    );
    host.register(std::slice::from_ref(&ext));
    host.run_command("acme.ctx.show", CommandContext::default())
        .unwrap();
    host.run_command(
        "acme.ctx.show",
        CommandContext {
            text: Some("x".repeat(MAX_TEXT_BYTES)),
            ..CommandContext::default()
        },
    )
    .unwrap();
    host.run_command(
        "acme.ctx.show",
        CommandContext {
            text: Some("x".repeat(MAX_TEXT_BYTES + 1)),
            ..CommandContext::default()
        },
    )
    .unwrap();
    assert_eq!(
        collector.wait_messages(3),
        messages(&["true true 0 true", "true true 0 false", "true true 0 true"])
    );
}

#[test]
fn unknown_and_non_lazy_commands_are_rejected() {
    let root = TempDir::new().unwrap();
    let (host, _collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.eager",
        &format!(
            "activation = [\"onStartup\"]\n{}",
            command_manifest("acme.eager", "go")
        ),
        "",
    );
    host.register(std::slice::from_ref(&ext));

    assert!(matches!(
        host.run_command("acme.nothing", CommandContext::default()),
        Err(ExtensionError::UnknownCommand(_))
    ));
    let error = host
        .run_command("acme.eager.go", CommandContext::default())
        .unwrap_err();
    assert!(
        matches!(error, ExtensionError::NotActivated { .. }),
        "{error}"
    );

    host.activate_on_startup();
    assert!(host.is_active("acme.eager"));
    host.run_command("acme.eager.go", CommandContext::default())
        .unwrap();
}

#[test]
fn registering_an_undeclared_command_raises_in_the_script() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.undeclared",
        "",
        r#"
        local ok, err = pcall(vireo.commands.register, "acme.undeclared.ghost", function() end)
        vireo.window.show_message(tostring(ok) .. ": " .. tostring(err))
        vireo.commands.register("acme.undeclared.other", function() end)
        "#,
    );
    host.activate(&ext).unwrap();
    let texts = collector.wait_messages(1);
    assert!(texts[0].starts_with("false: "), "{texts:?}");
    assert!(
        texts[0].contains("not declared in extension.toml"),
        "{texts:?}"
    );
    let message = collector.wait_error();
    assert!(message.contains("main script failed"), "{message}");
    assert!(
        message.contains("`acme.undeclared.other` is not declared"),
        "{message}"
    );
    assert!(!message.contains("stack traceback"), "{message}");
}

#[test]
fn a_command_the_script_forgot_to_register_is_an_error() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.forgot",
        &command_manifest("acme.forgot", "run"),
        "",
    );
    host.register(std::slice::from_ref(&ext));
    host.run_command("acme.forgot.run", CommandContext::default())
        .unwrap();
    assert!(collector.wait_error().contains("did not register"));
}

#[test]
fn script_errors_are_reported_and_the_extension_survives() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.errors",
        &format!(
            "{}{}",
            command_manifest("acme.errors", "boom"),
            command_manifest("acme.errors", "fine")
        ),
        r#"
        vireo.commands.register("acme.errors.boom", function() error("kaboom") end)
        vireo.commands.register("acme.errors.fine", function() vireo.window.show_message("fine") end)
        "#,
    );
    host.register(std::slice::from_ref(&ext));
    host.run_command("acme.errors.boom", CommandContext::default())
        .unwrap();
    let message = collector.wait_error();
    assert!(
        message.contains("command `acme.errors.boom` failed"),
        "{message}"
    );
    assert!(message.contains("kaboom"), "{message}");
    assert!(message.contains("init.luau"), "{message}");

    host.run_command("acme.errors.fine", CommandContext::default())
        .unwrap();
    assert_eq!(collector.wait_messages(1), messages(&["fine"]));
}

#[test]
fn a_syntax_error_in_main_is_reported() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(root.path(), "acme.syntax", "", "local = = 1");
    host.activate(&ext).unwrap();
    let message = collector.wait_error();
    assert!(message.contains("main script failed"), "{message}");
    assert!(message.contains("syntax error"), "{message}");
}

#[test]
fn events_reach_only_subscribers_and_onsave_activates_lazily() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let saver = make(
        root.path(),
        "acme.saver",
        "activation = [\"onSave\"]\n",
        r#"
        vireo.on("save", function(e) vireo.window.show_message(`saved {e.file} {e.language}`) end)
        vireo.on("save", function(e) vireo.window.show_message("second handler") end)
        "#,
    );
    let opener = make(
        root.path(),
        "acme.opener",
        "activation = [\"onStartup\"]\n",
        r#"vireo.on("open", function(e) vireo.window.show_message(`opened {e.file} {e.language == nil}`) end)"#,
    );
    host.register(&[saver, opener]);
    host.activate_on_startup();
    assert!(host.is_active("acme.opener") && !host.is_active("acme.saver"));

    host.emit(Event::Saved {
        file: "a.rs".into(),
        language: Some("Rust".into()),
    });
    assert!(host.is_active("acme.saver"), "onSave starts the extension");
    assert_eq!(
        collector.wait_messages(2),
        messages(&["saved a.rs Rust", "second handler"])
    );

    host.emit(Event::Opened {
        file: "b.txt".into(),
        language: None,
    });
    assert_eq!(
        collector.wait_messages(3)[2],
        "opened b.txt true",
        "the save-only subscriber must not see open events and vice versa"
    );
    assert_eq!(collector.requests().len(), 3);
}

#[test]
fn onlanguage_activates_on_open_ignoring_case() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.lang",
        "activation = [\"onLanguage:Rust\"]\n",
        r#"vireo.on("open", function(e) vireo.window.show_message(e.file) end)"#,
    );
    host.register(&[ext]);

    host.emit(Event::Opened {
        file: "a.py".into(),
        language: Some("Python".into()),
    });
    host.emit(Event::Saved {
        file: "a.py".into(),
        language: None,
    });
    assert!(!host.is_active("acme.lang"));

    host.emit(Event::Opened {
        file: "main.rs".into(),
        language: Some("rust".into()),
    });
    assert_eq!(collector.wait_messages(1), messages(&["main.rs"]));
}

#[test]
fn unknown_events_and_levels_are_script_errors() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.badargs",
        "",
        r#"
        local _, e1 = pcall(vireo.on, "close", function() end)
        local _, e2 = pcall(vireo.window.show_message, "x", "fatal")
        local ok3 = pcall(vireo.window.show_message)
        vireo.window.show_message(tostring(e1) .. " | " .. tostring(e2) .. " | " .. tostring(ok3))
        "#,
    );
    host.activate(&ext).unwrap();
    let text = &collector.wait_messages(1)[0];
    assert!(text.contains("unknown event `close`"), "{text}");
    assert!(text.contains("invalid level `fatal`"), "{text}");
    assert!(text.ends_with("| false"), "{text}");
}

#[test]
fn an_infinite_loop_is_interrupted_and_the_extension_stays_usable() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.loop",
        &format!(
            "{}{}{}",
            command_manifest("acme.loop", "spin"),
            command_manifest("acme.loop", "stubborn"),
            command_manifest("acme.loop", "ok")
        ),
        r#"
        vireo.commands.register("acme.loop.spin", function() while true do end end)
        vireo.commands.register("acme.loop.stubborn", function()
            while true do pcall(function() while true do end end) end
        end)
        vireo.commands.register("acme.loop.ok", function() vireo.window.show_message("alive") end)
        "#,
    );
    host.register(std::slice::from_ref(&ext));

    for command in ["acme.loop.spin", "acme.loop.stubborn"] {
        let started = Instant::now();
        host.run_command(command, CommandContext::default())
            .unwrap();
        let before = collector.requests().len();
        let message = collector.wait_error_after(before);
        let took = started.elapsed();
        assert!(message.contains("time budget of 2s"), "{message}");
        assert!(took >= Duration::from_secs(2), "stopped early: {took:?}");
        assert!(took < Duration::from_secs(5), "too slow: {took:?}");
    }

    host.run_command("acme.loop.ok", CommandContext::default())
        .unwrap();
    assert_eq!(collector.wait_messages(1), messages(&["alive"]));
}

impl Collector {
    /// Waits for a script error that arrived after the first `skip` requests.
    fn wait_error_after(&self, skip: usize) -> String {
        let deadline = Instant::now() + WAIT;
        let mut seen = self.seen.lock().unwrap();
        loop {
            if let Some(message) = seen
                .iter()
                .skip(skip)
                .find_map(|(request, _)| match request {
                    Request::ScriptError { message, .. } => Some(message.clone()),
                    _ => None,
                })
            {
                return message;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "timed out waiting for a script error");
            seen = self.changed.wait_timeout(seen, left).unwrap().0;
        }
    }
}

#[test]
fn a_slow_main_script_does_not_block_the_caller() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits {
        time_budget: Duration::from_secs(3),
        ..Limits::default()
    });
    let ext = make(root.path(), "acme.slowmain", "", "while true do end");
    host.activate(&ext).unwrap();
    // The caller was let go while the script was still running: its failure, which only the end
    // of its time budget brings, was not there yet. How long it took to start the thread and the
    // VM does not matter, which is why this is no limit on the time `activate` took.
    assert!(
        !collector
            .requests()
            .iter()
            .any(|request| matches!(request, Request::ScriptError { .. })),
        "the caller waited for the script"
    );
    assert!(collector.wait_error().contains("main script failed"));
}

#[test]
fn each_handler_gets_its_own_time_budget() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(quick_limits());
    let ext = make(
        root.path(),
        "acme.handlers",
        "activation = [\"onSave\"]\n",
        r#"
        vireo.on("save", function() while true do end end)
        vireo.on("save", function() vireo.window.show_message("second ran") end)
        "#,
    );
    host.register(&[ext]);
    host.emit(Event::Saved {
        file: "a".into(),
        language: None,
    });
    assert_eq!(collector.wait_messages(1), messages(&["second ran"]));
    assert!(collector.wait_error().contains("`save` handler failed"));
}

#[test]
fn a_memory_bomb_is_stopped_and_the_vm_recovers() {
    let root = TempDir::new().unwrap();
    // A long time budget proves the memory limit, not the clock, ends the script.
    let (host, collector) = host(Limits {
        time_budget: Duration::from_secs(30),
        ..Limits::default()
    });
    let ext = make(
        root.path(),
        "acme.bomb",
        &format!(
            "{}{}",
            command_manifest("acme.bomb", "bomb"),
            command_manifest("acme.bomb", "ok")
        ),
        r#"
        vireo.commands.register("acme.bomb.bomb", function()
            local hoard = {}
            while true do hoard[#hoard + 1] = string.rep("x", 1024 * 1024) .. #hoard end
        end)
        vireo.commands.register("acme.bomb.ok", function()
            local s = string.rep("y", 1024 * 1024)
            vireo.window.show_message("fine " .. #s)
        end)
        "#,
    );
    host.register(std::slice::from_ref(&ext));
    let started = Instant::now();
    host.run_command("acme.bomb.bomb", CommandContext::default())
        .unwrap();
    let message = collector.wait_error();
    assert!(message.contains("out of memory"), "{message}");
    assert!(started.elapsed() < Duration::from_secs(20));

    host.run_command("acme.bomb.ok", CommandContext::default())
        .unwrap();
    assert_eq!(collector.wait_messages(1), messages(&["fine 1048576"]));
}

#[test]
fn the_default_limits_are_two_seconds_and_64_mib() {
    let limits = Limits::default();
    assert_eq!(limits.time_budget, Duration::from_secs(2));
    assert_eq!(limits.memory_bytes, 64 * 1024 * 1024);
}

#[test]
fn the_sandbox_hides_the_system_and_freezes_the_api() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.sandbox",
        "",
        r#"
        local report = {}
        for _, name in
            { "io", "debug", "package", "loadstring", "load", "dofile", "loadfile" }
        do
            report[#report + 1] = name .. "=" .. type(_G[name])
        end
        report[#report + 1] = "os.execute=" .. type(os.execute)
        report[#report + 1] = "os.getenv=" .. type(os.getenv)
        report[#report + 1] = "os.remove=" .. type(os.remove)
        report[#report + 1] = "os.time=" .. type(os.time)
        report[#report + 1] = "frozen_string=" .. tostring(not pcall(function() string.rep = nil end))
        report[#report + 1] = "frozen_vireo=" .. tostring(not pcall(function() vireo.window = nil end))
        report[#report + 1] = "frozen_print=" .. tostring(not pcall(function() vireo.window.set_status = nil end))
        vireo.window.show_message(table.concat(report, ","))
        "#,
    );
    host.activate(&ext).unwrap();
    let text = collector.wait_messages(1).remove(0);
    let report: Vec<&str> = text.split(',').collect();
    for name in [
        "io",
        "debug",
        "package",
        "loadstring",
        "load",
        "dofile",
        "loadfile",
    ] {
        assert!(
            report.contains(&format!("{name}=nil").as_str()),
            "{name}: {text}"
        );
    }
    for name in ["os.execute", "os.getenv", "os.remove"] {
        assert!(
            report.contains(&format!("{name}=nil").as_str()),
            "{name}: {text}"
        );
    }
    assert!(report.contains(&"os.time=function"), "{text}");
    for check in ["frozen_string", "frozen_vireo", "frozen_print"] {
        assert!(
            report.contains(&format!("{check}=true").as_str()),
            "{check}: {text}"
        );
    }
}

#[test]
fn scripts_cannot_see_each_others_globals() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let writer = make(root.path(), "acme.writer", "", "shared = 'leak'");
    let reader = make(
        root.path(),
        "acme.reader",
        "",
        "vireo.window.show_message(tostring(shared))",
    );
    host.activate(&writer).unwrap();
    host.activate(&reader).unwrap();
    assert_eq!(collector.wait_messages(1), messages(&["nil"]));
}

#[test]
fn require_loads_modules_from_the_extension_folder_only() {
    let root = TempDir::new().unwrap();
    fs::write(root.path().join("outside.luau"), "return 'outside'").unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.require",
        "",
        r#"
        local util = require("lib/util")
        local again = require("./lib/util.luau")
        local pkg = require("pkg")
        vireo.window.show_message(`{util.greet("x")} same={util == again} count={util.loads} pkg={pkg}`)
        for _, name in { "../outside", "lib/../../outside", "/etc/passwd", "C:/x", "lib\\util", "", "missing", "pkg/" } do
            local ok, err = pcall(require, name)
            vireo.window.show_message(`{name} -> {tostring(ok)}: {tostring(err):gsub("\n.*", "")}`)
        end
        "#,
    );
    fs::create_dir_all(ext.dir.join("lib")).unwrap();
    fs::create_dir_all(ext.dir.join("pkg")).unwrap();
    fs::write(
        ext.dir.join("lib/util.luau"),
        "loads = (loads or 0) + 1\nreturn { greet = function(n) return 'hi ' .. n end, loads = loads }",
    )
    .unwrap();
    fs::write(ext.dir.join("pkg/init.luau"), "return 'pkg-init'").unwrap();

    host.activate(&ext).unwrap();
    let texts = collector.wait_messages(9);
    assert_eq!(texts[0], "hi x same=true count=1 pkg=pkg-init");
    for line in &texts[1..] {
        assert!(line.contains("-> false"), "{line}");
    }
    assert!(
        texts[1].contains("inside the extension folder"),
        "{}",
        texts[1]
    );
    assert!(
        texts[2].contains("inside the extension folder"),
        "{}",
        texts[2]
    );
    assert!(texts[7].contains("missing"), "{}", texts[7]);
}

#[test]
fn require_detects_cycles_and_reports_module_errors() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.cycle",
        "",
        r#"
        local ok1, e1 = pcall(require, "a")
        local ok2, e2 = pcall(require, "broken")
        vireo.window.show_message(tostring(ok1) .. tostring(e1):gsub("\n.*", ""))
        vireo.window.show_message(tostring(ok2) .. tostring(e2):gsub("\n.*", ""))
        "#,
    );
    fs::write(ext.dir.join("a.luau"), "return require('b')").unwrap();
    fs::write(ext.dir.join("b.luau"), "return require('a')").unwrap();
    fs::write(ext.dir.join("broken.luau"), "error('module failed')").unwrap();
    host.activate(&ext).unwrap();
    let texts = collector.wait_messages(2);
    assert!(texts[0].contains("cyclic require"), "{texts:?}");
    assert!(texts[1].contains("module failed"), "{texts:?}");
}

#[cfg(unix)]
#[test]
fn require_does_not_follow_symlinks_out_of_the_folder() {
    let root = TempDir::new().unwrap();
    fs::write(root.path().join("secret.luau"), "return 'secret'").unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.link",
        "",
        r#"
        local ok, err = pcall(require, "escape")
        vireo.window.show_message(tostring(ok) .. ": " .. tostring(err):gsub("\n.*", ""))
        "#,
    );
    std::os::unix::fs::symlink(root.path().join("secret.luau"), ext.dir.join("escape.luau"))
        .unwrap();
    host.activate(&ext).unwrap();
    let text = &collector.wait_messages(1)[0];
    assert!(
        text.starts_with("false") && text.contains("outside the extension folder"),
        "{text}"
    );
}

#[derive(Default)]
struct Captured(Mutex<Vec<String>>);

struct LogSubscriber {
    next_id: AtomicU64,
}

struct MessageOf(String);

impl Visit for MessageOf {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

fn captured() -> &'static Captured {
    static LOG: OnceLock<Captured> = OnceLock::new();
    LOG.get_or_init(Captured::default)
}

impl Subscriber for LogSubscriber {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(self.next_id.fetch_add(1, Ordering::Relaxed))
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &TraceEvent<'_>) {
        let mut message = MessageOf(String::new());
        event.record(&mut message);
        captured().0.lock().unwrap().push(message.0);
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

#[test]
fn print_and_log_go_to_tracing_with_the_extension_id() {
    // Global because the script runs on its own thread.
    tracing::subscriber::set_global_default(LogSubscriber {
        next_id: AtomicU64::new(1),
    })
    .expect("this test binary installs the only subscriber");

    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(
        root.path(),
        "acme.logger",
        "",
        r#"
        print("printed", 42, nil, true)
        vireo.log("logged", { 1 })
        vireo.window.show_message("done")
        "#,
    );
    host.activate(&ext).unwrap();
    collector.wait_messages(1);
    let lines = captured().0.lock().unwrap().clone();
    assert!(
        lines.contains(&"[acme.logger] printed 42 nil true".to_owned()),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("[acme.logger] logged table: ")),
        "{lines:?}"
    );
}

#[test]
fn extensions_run_independently() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits {
        time_budget: Duration::from_secs(3),
        ..Limits::default()
    });
    let slow = make(
        root.path(),
        "acme.slow",
        &command_manifest("acme.slow", "spin"),
        r#"vireo.commands.register("acme.slow.spin", function() while true do end end)"#,
    );
    let quick = make(
        root.path(),
        "acme.quick",
        &command_manifest("acme.quick", "ping"),
        r#"vireo.commands.register("acme.quick.ping", function() vireo.window.show_message("pong") end)"#,
    );
    host.register(&[slow, quick]);

    host.run_command("acme.slow.spin", CommandContext::default())
        .unwrap();
    let started = Instant::now();
    host.run_command("acme.quick.ping", CommandContext::default())
        .unwrap();
    assert_eq!(collector.wait_messages(1), messages(&["pong"]));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(
        !collector
            .requests()
            .iter()
            .any(|request| matches!(request, Request::ScriptError { .. })),
        "the slow extension is still running"
    );
    let seen = collector.seen.lock().unwrap();
    assert_eq!(seen[0].1.as_deref(), Some("ext-acme.quick"));
    drop(seen);
    assert!(collector.wait_error().contains("time budget"));
}

#[test]
fn deactivate_all_interrupts_running_scripts_and_allows_reactivation() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits {
        time_budget: Duration::from_secs(60),
        ..Limits::default()
    });
    let ext = make(
        root.path(),
        "acme.stop",
        &command_manifest("acme.stop", "spin"),
        r#"
        vireo.commands.register("acme.stop.spin", function() while true do end end)
        vireo.window.show_message("started")
        "#,
    );
    host.register(std::slice::from_ref(&ext));
    host.run_command("acme.stop.spin", CommandContext::default())
        .unwrap();
    collector.wait_messages(1);

    let started = Instant::now();
    host.deactivate_all();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!host.is_active("acme.stop"));
    assert!(
        !collector
            .requests()
            .iter()
            .any(|request| matches!(request, Request::ScriptError { .. })),
        "shutdown is not an error"
    );

    host.activate(&ext).unwrap();
    assert_eq!(collector.wait_messages(2).len(), 2);
}

#[test]
fn dropping_the_host_stops_its_threads() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits {
        time_budget: Duration::from_secs(60),
        ..Limits::default()
    });
    let ext = make(
        root.path(),
        "acme.drop",
        "",
        "vireo.window.show_message('up') while true do end",
    );
    host.activate(&ext).unwrap();
    collector.wait_messages(1);
    let started = Instant::now();
    drop(host);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_missing_main_file_is_reported_not_fatal() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let ext = make(root.path(), "acme.gone", "", "");
    fs::remove_file(ext.dir.join("init.luau")).unwrap();
    host.activate(&ext).unwrap();
    assert!(collector.wait_error().contains("main script failed"));
}

const SPIN: &str = "
local function spin(seconds)
    local start = os.clock()
    while os.clock() - start < seconds do end
end
vireo.commands.register('acme.slow.go', function() spin(0.05) end)
vireo.commands.register('acme.slow.fail', function() error('nope') end)
";

#[test]
fn the_monitor_sees_why_it_started_what_took_long_and_what_failed() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits {
        slow_call: Duration::from_millis(20),
        slow_limit: 2,
        ..Limits::default()
    });
    let manifest = format!(
        "{}{}",
        command_manifest("acme.slow", "go"),
        command_manifest("acme.slow", "fail")
    );
    let ext = make(root.path(), "acme.slow", &manifest, SPIN);
    host.register(std::slice::from_ref(&ext));
    assert!(host.activity("acme.slow").is_none());

    host.run_command("acme.slow.go", CommandContext::default())
        .unwrap();
    let deadline = Instant::now() + WAIT;
    while host
        .activity("acme.slow")
        .is_none_or(|a| a.profile.calls < 1)
    {
        assert!(Instant::now() < deadline, "the call was not counted");
        thread::sleep(Duration::from_millis(5));
    }
    host.begin_capture("acme.slow");
    host.run_command("acme.slow.fail", CommandContext::default())
        .unwrap();
    collector.wait_error();
    host.run_command("acme.slow.go", CommandContext::default())
        .unwrap();
    // One warning for two slow calls within the minute.
    let warned = collector.wait_for(1, |request| {
        matches!(request, Request::SlowExtension { .. })
    });
    assert_eq!(
        warned,
        [Request::SlowExtension {
            extension: "acme.slow".to_owned(),
            calls: 2
        }]
    );

    let activity = host.activity("acme.slow").unwrap();
    assert_eq!(activity.reason, "onCommand:acme.slow.go");
    assert_eq!((activity.slow_calls, activity.recent_slow), (2, 2));
    assert_eq!(activity.profile.calls, 3);
    assert_eq!(activity.errors.len(), 1);
    assert!(activity.errors[0].message.contains("nope"));
    assert!(activity.history.iter().any(|second| !second.is_zero()));
    assert_eq!(host.activities().len(), 1);

    let costs = host.end_capture("acme.slow");
    let names: Vec<&str> = costs.iter().map(|cost| cost.name.as_str()).collect();
    assert_eq!(
        names,
        ["command `acme.slow.go`", "command `acme.slow.fail`"]
    );
    assert_eq!((costs[0].calls, costs[1].calls), (1, 1));
    assert_eq!(host.end_capture("acme.slow").len(), 0);
}

#[test]
fn the_monitor_counts_the_views_and_pages_an_extension_registers() {
    let root = TempDir::new().unwrap();
    let (host, _collector) = host(Limits::default());
    let manifest = "[[views]]\nid = \"acme.held.list\"\ntitle = \"List\"\n\n[[pages]]\nid = \"acme.held.board\"\ntitle = \"Board\"\n";
    let script = "
vireo.views.register('acme.held.list', function() return {} end)
vireo.pages.register('acme.held.board', function() return {} end)
";
    let ext = make(root.path(), "acme.held", manifest, script);
    host.activate(&ext).unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        let holds = host.activity("acme.held").unwrap().holds;
        if holds.views == 1 && holds.pages == 1 {
            assert_eq!(holds.web_pages, 0);
            break;
        }
        assert!(Instant::now() < deadline, "{holds:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// What an extension under development does over and over: it is stopped and started again each
/// time one of its files is saved, with whatever its script had running.
#[test]
fn an_extension_can_be_reloaded_over_and_over() {
    const RELOADS: usize = 50;
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let manifest = command_manifest("acme.busy", "run");
    let script = r#"
        local ticks = 0
        vireo.commands.register("acme.busy.run", function() ticks += 1 end)
        vireo.set_interval(50, function() ticks += 1 end)
        vireo.set_timeout(60000, function() end)
        vireo.workspace.watch({ "**/*.toml" }, function() ticks += 1 end)
        vireo.on("save", function() ticks += 1 end)
        vireo.window.show_message("up")
    "#;
    let ext = make(root.path(), "acme.busy", &manifest, script);
    host.register(std::slice::from_ref(&ext));
    let mut slowest = Duration::ZERO;
    for round in 1..=RELOADS {
        let started = Instant::now();
        host.deactivate("acme.busy");
        host.register(std::slice::from_ref(&ext));
        host.activate(&ext).unwrap();
        collector.wait_messages(round);
        host.run_command("acme.busy.run", CommandContext::default())
            .unwrap();
        slowest = slowest.max(started.elapsed());
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "reload {round} took {:?}",
            started.elapsed()
        );
    }
    assert!(
        slowest < Duration::from_secs(2),
        "slowest reload: {slowest:?}"
    );
    assert!(
        !collector
            .requests()
            .iter()
            .any(|request| matches!(request, Request::ScriptError { .. })),
        "{:?}",
        collector.requests()
    );
}

#[test]
fn a_command_in_the_namespace_of_another_extension_goes_to_its_owner() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    let script = |who: &str| {
        format!(
            "vireo.commands.register('acme.tools.run', function() vireo.window.show_message('{who}') end)"
        )
    };
    // `acme` declares a command that is inside the namespace of `acme.tools`.
    let squatter = make(
        root.path(),
        "acme",
        &command_manifest("acme.tools", "run"),
        &script("squatter"),
    );
    let owner = make(
        root.path(),
        "acme.tools",
        &command_manifest("acme.tools", "run"),
        &script("owner"),
    );
    for (round, order) in [
        [squatter.clone(), owner.clone()],
        [owner.clone(), squatter.clone()],
    ]
    .into_iter()
    .enumerate()
    {
        host.register(&order);
        host.run_command("acme.tools.run", CommandContext::default())
            .unwrap();
        let got = collector.wait_for(round + 1, |_| true);
        assert!(
            matches!(got.last(), Some(Request::ShowMessage { text, .. }) if text == "owner"),
            "{got:?}"
        );
        assert!(!host.is_active("acme"));
    }
}
