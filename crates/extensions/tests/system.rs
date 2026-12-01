//! Timers, calls between extensions, file changes, terminals, progress, marks on files and test
//! providers, driven through a host whose "interface" is the test.

// Helpers unwrap freely: a panic is the failure report in a test.
#![allow(clippy::unwrap_used)]

mod support;

use std::fs;
use std::sync::Arc;

use serde_json::json;
use support::{Collector, command_manifest, host, make};
use tempfile::TempDir;
use vireo_extensions::{
    CommandContext, Folder, Host, Request, TerminalEvent, TestJob, TestRequest, TestRunRequest,
    TestStatus,
};
use vireo_fs::{ChangeKind, PathChange};

const ID: &str = "acme.demo";

fn start(script: &str, manifest: &str) -> (Host, Arc<Collector>, TempDir) {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(vireo_extensions::Limits::default());
    let manifest = format!("{manifest}\n{}", command_manifest(ID, "run"));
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

fn messages(collector: &Collector, count: usize) -> Vec<String> {
    collector.wait_messages(count)
}

fn token(request: &Request) -> vireo_extensions::Token {
    match request {
        Request::ApplyEdits { token, .. }
        | Request::RunTask {
            token: Some(token), ..
        } => token.clone(),
        other => panic!("not a question: {other:?}"),
    }
}

#[test]
fn a_timeout_fires_once_and_can_be_cancelled() {
    let (host, collector, _root) = start(
        &command(
            r#"
            vireo.set_timeout(20, function() vireo.window.show_message("once") end)
            local never = vireo.set_timeout(20, function() vireo.window.show_message("never") end)
            vireo.cancel_timer(never)
            vireo.set_timeout(120, function() vireo.window.show_message("last") end)
            "#,
        ),
        "",
    );
    run(&host);
    assert_eq!(messages(&collector, 2), ["once", "last"]);
}

#[test]
fn an_interval_repeats_until_it_is_cancelled() {
    let (host, collector, _root) = start(
        &command(
            r"
            local ticks = 0
            local id
            id = vireo.set_interval(50, function()
                ticks += 1
                vireo.window.show_message(`tick {ticks}`)
                if ticks == 3 then vireo.cancel_timer(id) end
            end)
            ",
        ),
        "",
    );
    run(&host);
    assert_eq!(messages(&collector, 3), ["tick 1", "tick 2", "tick 3"]);
    std::thread::sleep(std::time::Duration::from_millis(250));
    assert_eq!(collector.wait_messages(3).len(), 3);
}

#[test]
fn timers_are_checked() {
    let (host, collector, _root) = start(
        &command(
            r"
            local ok, err = pcall(vireo.set_interval, 10, function() end)
            vireo.window.show_message(tostring(err))
            local ok2, err2 = pcall(vireo.set_timeout, -1, function() end)
            vireo.window.show_message(tostring(err2))
            ",
        ),
        "",
    );
    run(&host);
    let seen = messages(&collector, 2);
    assert!(seen[0].contains("at least 50 ms"), "{seen:?}");
    assert!(seen[1].contains("not negative"), "{seen:?}");
}

#[test]
fn files_are_written_renamed_and_deleted_inside_the_folders_only() {
    let project = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let escape = outside.path().join("escape.txt");
    let (host, collector, _root) = start(
        &command(&format!(
            r#"
            vireo.async(function()
                local ok, err = vireo.await(vireo.workspace.write_file, "gen/out/a.txt", "hello")
                vireo.window.show_message(`write {{tostring(ok)}}`)
                ok, err = vireo.await(vireo.workspace.rename, "gen/out/a.txt", "gen/b.txt")
                vireo.window.show_message(`rename {{tostring(ok)}}`)
                ok, err = vireo.await(vireo.workspace.write_file, [==[{escape}]==], "no")
                vireo.window.show_message(`outside {{tostring(ok)}} {{tostring(err)}}`)
                ok, err = vireo.await(vireo.workspace.delete, "gen")
                vireo.window.show_message(`delete {{tostring(ok)}}`)
                ok, err = vireo.await(vireo.workspace.delete, ".")
                vireo.window.show_message(`root {{tostring(ok)}} {{tostring(err)}}`)
            end)
            "#,
            escape = escape.display()
        )),
        "permissions = [\"files:write\"]\n",
    );
    host.set_folders(vec![Folder::local(project.path())]);
    run(&host);
    let seen = messages(&collector, 5);
    assert_eq!(seen[0], "write true");
    assert_eq!(seen[1], "rename true");
    assert!(seen[2].starts_with("outside nil "), "{seen:?}");
    assert!(seen[2].contains("files:outside-project"), "{seen:?}");
    assert_eq!(seen[3], "delete true");
    assert!(seen[4].starts_with("root nil "), "{seen:?}");
    assert!(seen[4].contains("open folder"), "{seen:?}");
    assert!(!escape.exists());
    assert!(!project.path().join("gen").exists());
}

#[test]
fn without_the_permission_a_script_cannot_change_files() {
    let (host, collector, _root) = start(
        &command(
            "vireo.window.show_message(tostring(vireo.workspace.write_file) .. tostring(vireo.workspace.apply_edit))",
        ),
        "",
    );
    run(&host);
    assert_eq!(messages(&collector, 1), ["nilnil"]);
}

#[test]
fn an_edit_across_files_reaches_the_interface_and_hears_the_outcome() {
    let project = TempDir::new().unwrap();
    fs::write(project.path().join("a.toml"), "version = \"1.0.0\"\n").unwrap();
    fs::write(project.path().join("b.toml"), "version = \"1.0.0\"\n").unwrap();
    let (host, collector, _root) = start(
        &command(
            r#"
            vireo.workspace.apply_edit({
                title = "Bump",
                preview = true,
                files = {
                    { path = "a.toml", edits = { { from = { line = 1, col = 12 }, to = { line = 1, col = 17 }, text = "1.1.0" } } },
                    { path = "b.toml", edits = { { from = { line = 1, col = 12 }, to = { line = 1, col = 17 }, text = "1.1.0" } } },
                },
            }, function(result, err)
                vireo.window.show_message(`{result and result.applied}|{err}`)
            end)
            "#,
        ),
        "permissions = [\"files:write\"]\n",
    );
    host.set_folders(vec![Folder::local(project.path())]);
    run(&host);
    let request = collector
        .wait_for(1, |request| matches!(request, Request::ApplyEdits { .. }))
        .remove(0);
    let Request::ApplyEdits {
        title,
        preview,
        files,
        ..
    } = &request
    else {
        panic!("{request:?}")
    };
    assert_eq!(title.as_deref(), Some("Bump"));
    assert!(preview);
    assert_eq!(files.len(), 2);
    assert!(files[0].path.ends_with("a.toml"));
    let edit = &files[0].edits[0];
    assert_eq!((edit.start.line, edit.start.column), (0, 11));
    assert_eq!((edit.end.line, edit.end.column), (0, 16));
    host.answer(&token(&request), Ok(json!({ "applied": 2, "skipped": [] })));
    assert_eq!(messages(&collector, 1), ["2|nil"]);
}

#[test]
fn a_watch_hears_batches_that_match_its_globs_until_stopped() {
    let project = TempDir::new().unwrap();
    let (host, collector, _root) = start(
        &command(
            r#"
            local watch
            watch = vireo.workspace.watch({ "src/**/*.rs", "*.toml" }, function(changes)
                local seen = {}
                for _, change in changes do
                    table.insert(seen, change.kind .. ":" .. change.path:match("[^/\\]+$"))
                end
                vireo.window.show_message(table.concat(seen, ","))
                if #seen == 1 then watch:stop() end
            end)
            vireo.window.show_message("ready")
            "#,
        ),
        "",
    );
    host.set_folders(vec![Folder::local(project.path())]);
    run(&host);
    assert_eq!(messages(&collector, 1), ["ready"]);
    let at = |name: &str, kind| PathChange {
        path: project.path().join(name),
        kind,
    };
    host.files_changed(vec![
        at("src/main.rs", ChangeKind::Modified),
        at("notes.txt", ChangeKind::Created),
        at("Cargo.toml", ChangeKind::Removed),
    ]);
    assert_eq!(
        messages(&collector, 2)[1],
        "changed:main.rs,deleted:Cargo.toml"
    );
    // The first batch had two changes, so the watch was not stopped and hears a single one,
    // which stops it.
    host.files_changed(vec![at("src/lib.rs", ChangeKind::Created)]);
    assert_eq!(messages(&collector, 3)[2], "created:lib.rs");
    host.files_changed(vec![at("src/lib.rs", ChangeKind::Modified)]);
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert_eq!(collector.wait_messages(3).len(), 3);
}

#[test]
fn a_terminal_is_opened_typed_into_and_heard_from() {
    let (host, collector, _root) = start(
        &command(
            r#"
            local term = vireo.terminals.open{
                name = "Build", command = "make", args = { "all" }, env = { CI = "1" },
                on_output = function(lines) vireo.window.show_message("out " .. table.concat(lines, "|")) end,
                on_exit = function(code) vireo.window.show_message("exit " .. tostring(code)) end,
            }
            term:send("y\n")
            term:close()
            "#,
        ),
        "permissions = [\"process\"]\n",
    );
    run(&host);
    let opened = collector
        .wait_for(1, |request| matches!(request, Request::OpenTerminal { .. }))
        .remove(0);
    let Request::OpenTerminal { id, spec, .. } = opened else {
        panic!()
    };
    assert_eq!(spec.name, "Build");
    assert_eq!(spec.command.as_deref(), Some("make"));
    assert_eq!(spec.args, ["all"]);
    assert_eq!(spec.env, [("CI".to_owned(), "1".to_owned())]);
    assert!(spec.show);
    let typed = collector.wait_for(1, |request| {
        matches!(request, Request::TerminalInput { .. })
    });
    assert!(matches!(&typed[0], Request::TerminalInput { text, .. } if text == "y\n"));
    collector.wait_for(1, |request| {
        matches!(request, Request::CloseTerminal { .. })
    });

    host.terminal_event(ID, id, TerminalEvent::Output(vec!["a".into(), "b".into()]));
    host.terminal_event(ID, id, TerminalEvent::Exited(Some(2)));
    host.terminal_event(ID, id, TerminalEvent::Output(vec!["late".into()]));
    assert_eq!(messages(&collector, 2), ["out a|b", "exit 2"]);
}

#[test]
fn terminals_and_tasks_need_the_process_permission() {
    let (host, collector, _root) = start(
        &command("vireo.window.show_message(tostring(vireo.terminals) .. tostring(vireo.tasks))"),
        "",
    );
    run(&host);
    assert_eq!(messages(&collector, 1), ["nilnil"]);
}

#[test]
fn a_task_is_run_by_name_and_its_end_is_heard() {
    let (host, collector, _root) = start(
        &command(
            r#"
            vireo.tasks.run("Lint", function(result, err)
                vireo.window.show_message(`{result.outcome} {result.code}`)
            end)
            "#,
        ),
        "permissions = [\"process\"]\n",
    );
    run(&host);
    let request = collector
        .wait_for(1, |request| matches!(request, Request::RunTask { .. }))
        .remove(0);
    assert!(matches!(&request, Request::RunTask { name, .. } if name == "Lint"));
    host.answer(
        &token(&request),
        Ok(json!({ "outcome": "failed", "code": 3 })),
    );
    assert_eq!(messages(&collector, 1), ["failed 3"]);
}

#[test]
fn progress_is_shown_updated_and_cancelled() {
    let (host, collector, _root) = start(
        &command(
            r#"
            local p = vireo.window.progress{ title = "Indexing", cancellable = true, on_cancel = function()
                vireo.window.show_message("cancelled")
            end }
            p:update{ detail = "half", fraction = 0.5 }
            p:done()
            "#,
        ),
        "",
    );
    run(&host);
    let progress = collector.wait_for(3, |request| matches!(request, Request::Progress { .. }));
    let Request::Progress {
        id,
        title,
        cancellable,
        done,
        ..
    } = &progress[0]
    else {
        panic!()
    };
    assert_eq!(
        (title.as_str(), *cancellable, *done),
        ("Indexing", true, false)
    );
    assert!(matches!(
        &progress[1],
        Request::Progress { detail: Some(detail), percent: Some(50), .. } if detail == "half"
    ));
    assert!(matches!(&progress[2], Request::Progress { done: true, .. }));
    // Done ended it: a cancel that arrives late reaches nothing.
    host.cancel_progress(ID, *id);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(
        !collector
            .requests()
            .iter()
            .any(|request| matches!(request, Request::ShowMessage { .. }))
    );
}

#[test]
fn a_cancellable_progress_needs_a_way_to_hear_the_cancel() {
    let (host, collector, _root) = start(
        &command(
            r#"
            local ok, err = pcall(vireo.window.progress, { title = "x", cancellable = true })
            vireo.window.show_message(tostring(err))
            "#,
        ),
        "",
    );
    run(&host);
    assert!(messages(&collector, 1)[0].contains("on_cancel"));
}

#[test]
fn marks_on_files_are_set_and_cleared() {
    let project = TempDir::new().unwrap();
    let (host, collector, _root) = start(
        &command(
            r#"
            vireo.explorer.decorate({
                { path = "src/main.rs", badge = "M", tone = "warning", tooltip = "Changed" },
                { path = "docs", badge = "12345", tone = "info" },
            })
            vireo.explorer.clear()
            "#,
        ),
        "",
    );
    host.set_folders(vec![Folder::local(project.path())]);
    run(&host);
    let marks = collector.wait_for(2, |request| {
        matches!(request, Request::DecorateFiles { .. })
    });
    let Request::DecorateFiles { marks: first, .. } = &marks[0] else {
        panic!()
    };
    assert_eq!(first.len(), 2);
    assert!(first[0].path.ends_with("main.rs"));
    assert_eq!(first[0].badge.as_deref(), Some("M"));
    assert_eq!(first[0].tooltip.as_deref(), Some("Changed"));
    assert_eq!(first[1].badge.as_deref(), Some("123"));
    assert!(matches!(&marks[1], Request::DecorateFiles { marks, .. } if marks.is_empty()));
}

#[test]
fn a_test_provider_lists_runs_and_reports() {
    let (host, collector, _root) = start(
        r#"
        vireo.testing.register("acme.demo.checks", {
            discover = function(provider)
                provider:set({
                    { name = "math", children = {
                        { id = "math.add", name = "adds", file = "t.lua", line = 3 },
                        { id = "math.sub", name = "subtracts" },
                    } },
                })
            end,
            run = function(provider, request)
                request:output("running\n")
                for _, id in request.ids do
                    request:report({ id = id, status = id == "math.add" and "passed" or "failed", took = 12, message = "boom" })
                end
            end,
        })
        "#,
        "activation = [\"onTests\"]\n[[test_providers]]\nid = \"acme.demo.checks\"\nname = \"Checks\"\n",
    );
    host.test_request("acme.demo.checks", TestRequest::Discover)
        .unwrap();
    let listed = collector
        .wait_for(1, |request| matches!(request, Request::TestsListed { .. }))
        .remove(0);
    let Request::TestsListed { tests, .. } = listed else {
        panic!()
    };
    assert_eq!(tests.len(), 2);
    assert_eq!(tests[0].groups, ["math"]);
    assert_eq!(
        (tests[0].file.as_deref(), tests[0].line),
        (Some("t.lua"), Some(3))
    );
    collector.wait_for(1, |request| {
        matches!(
            request,
            Request::TestJobEnded {
                job: TestJob::Discover,
                error: None,
                ..
            }
        )
    });

    host.test_request(
        "acme.demo.checks",
        TestRequest::Run(TestRunRequest {
            run: 7,
            ids: vec!["math.add".into(), "math.sub".into()],
            debug: false,
        }),
    )
    .unwrap();
    let printed = collector.wait_for(1, |request| matches!(request, Request::TestOutput { .. }));
    assert!(matches!(
        &printed[0],
        Request::TestOutput { run: 7, text, .. } if text == "running\n"
    ));
    let results = collector.wait_for(2, |request| matches!(request, Request::TestResults { .. }));
    let Request::TestResults {
        run,
        results: first,
        ..
    } = &results[0]
    else {
        panic!()
    };
    assert_eq!(*run, 7);
    assert_eq!(first[0].status, TestStatus::Passed);
    assert_eq!(first[0].took_ms, Some(12));
    assert!(matches!(
        &results[1],
        Request::TestResults { results, .. } if results[0].status == TestStatus::Failed
    ));
    collector.wait_for(1, |request| {
        matches!(
            request,
            Request::TestJobEnded {
                job: TestJob::Run(7),
                error: None,
                ..
            }
        )
    });
}

#[test]
fn a_failing_provider_function_ends_the_job_with_its_message() {
    let (host, collector, _root) = start(
        r#"
        vireo.testing.register("acme.demo.checks", {
            discover = function() error("no tool installed") end,
            run = function() end,
        })
        "#,
        "[[test_providers]]\nid = \"acme.demo.checks\"\nname = \"Checks\"\n",
    );
    host.test_request("acme.demo.checks", TestRequest::Discover)
        .unwrap();
    let ended = collector
        .wait_for(1, |request| matches!(request, Request::TestJobEnded { .. }))
        .remove(0);
    let Request::TestJobEnded { error, .. } = ended else {
        panic!()
    };
    assert!(error.unwrap().contains("no tool installed"));
}

fn two_extensions(provider: &str, consumer: &str) -> (Host, Arc<Collector>, TempDir) {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(vireo_extensions::Limits::default());
    let a = make(root.path(), "acme.maths", "", provider);
    let manifest = format!(
        "dependencies = [\"acme.maths\"]\n{}",
        command_manifest("acme.user", "run")
    );
    let b = make(root.path(), "acme.user", &manifest, consumer);
    host.register(&[a, b]);
    (host, collector, root)
}

#[test]
fn an_extension_calls_the_functions_another_exports() {
    let (host, collector, _root) = two_extensions(
        r#"
        vireo.extensions.export({
            double = function(n) return n * 2 end,
            describe = function(options) return { name = options.name, tags = { "a", "b" } } end,
            slow = function(n)
                vireo.set_timeout(30, function() end)
                local later = vireo.await(function(cb) vireo.set_timeout(30, function() cb(n + 1) end) end)
                return later
            end,
            fails = function() error("nope") end,
        })
        "#,
        r#"
        vireo.commands.register("acme.user.run", function()
            local maths = vireo.extensions.get("acme.maths")
            maths.double(21, function(value, err) vireo.window.show_message(`double {value} {err}`) end)
            maths.describe({ name = "x" }, function(value) vireo.window.show_message(`{value.name} {#value.tags}`) end)
            maths.slow(1, function(value) vireo.window.show_message(`slow {value}`) end)
            maths.fails(function(value, err) vireo.window.show_message(`fails {value} {err}`) end)
            maths.missing(function(value, err) vireo.window.show_message(`missing {err}`) end)
        end)
        "#,
    );
    host.run_command("acme.user.run", CommandContext::default())
        .unwrap();
    let mut seen = messages(&collector, 5);
    seen.sort();
    assert_eq!(seen[0], "double 42 nil");
    assert!(
        seen[1].starts_with("fails nil ") && seen[1].contains("nope"),
        "{seen:?}"
    );
    assert!(seen[2].contains("does not export `missing`"), "{seen:?}");
    assert_eq!(seen[3], "slow 2");
    assert_eq!(seen[4], "x 2");
}

#[test]
fn only_declared_dependencies_can_be_called_and_missing_ones_are_nil() {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(vireo_extensions::Limits::default());
    let manifest = format!(
        "dependencies = [\"acme.absent\"]\n{}",
        command_manifest(ID, "run")
    );
    let extension = make(
        root.path(),
        ID,
        &manifest,
        &command(
            r#"
            vireo.window.show_message(tostring(vireo.extensions.get("acme.absent")))
            local ok, err = pcall(vireo.extensions.get, "acme.other")
            vireo.window.show_message(tostring(err))
            "#,
        ),
    );
    host.register(&[extension]);
    run(&host);
    let seen = messages(&collector, 2);
    assert_eq!(seen[0], "nil");
    assert!(seen[1].contains("dependencies"), "{seen:?}");
}

#[test]
fn git_questions_about_a_folder_without_a_repository_fail_with_a_message() {
    let project = TempDir::new().unwrap();
    let (host, collector, _root) = start(
        &command(
            r"
            vireo.git.branch(function(name, err) vireo.window.show_message(`{name}|{err}`) end)
            ",
        ),
        "",
    );
    host.set_folders(vec![Folder::local(project.path())]);
    run(&host);
    let seen = messages(&collector, 1);
    assert!(seen[0].starts_with("nil|"), "{seen:?}");
}
