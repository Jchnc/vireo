//! Widgets: views a script puts between the lines of an editor with `vireo.decorations.set`.

// Helpers unwrap freely: a panic is the failure report in a test.
#![allow(clippy::unwrap_used)]

mod support;

use std::sync::Arc;

use ropey::Rope;
use support::{Collector, command_manifest, host, make};
use tempfile::TempDir;
use vireo_extensions::{
    CommandContext, DecorationKind, EditorSnapshot, Host, Node, Position, Request, RowsSide,
    Selection, ViewEvent, ViewState, ViewUpdate, ViewValue,
};

const ID: &str = "acme.demo";

fn start(script: &str) -> (Host, Arc<Collector>, TempDir) {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(vireo_extensions::Limits::default());
    let extension = make(root.path(), ID, &command_manifest(ID, "run"), script);
    host.register(std::slice::from_ref(&extension));
    host.set_editor(Some(EditorSnapshot {
        file: Some("a.rs".into()),
        language: Some("Rust".into()),
        text: Rope::from_str("one\ntwo\nthree\nfour\n"),
        selections: vec![Selection {
            anchor: Position::new(0, 0),
            head: Position::new(0, 0),
        }],
        version: 1,
    }));
    (host, collector, root)
}

fn command(script: &str) -> String {
    format!(
        "vireo.commands.register(\"acme.demo.run\", function(ctx)\nlocal ui = vireo.ui\n{script}\nend)"
    )
}

fn run(host: &Host) {
    host.run_command("acme.demo.run", CommandContext::default())
        .unwrap();
}

/// The widgets of the latest `Decorate` the collector holds: side, view, rows asked for.
fn widgets(collector: &Collector, sets: usize) -> Vec<(RowsSide, String, usize)> {
    let set = collector
        .wait_for(sets, |request| matches!(request, Request::Decorate { .. }))
        .pop()
        .unwrap();
    let Request::Decorate { items, .. } = set else {
        unreachable!()
    };
    items
        .iter()
        .filter_map(|item| match &item.kind {
            DecorationKind::Widget { side, view, rows } => Some((*side, view.clone(), *rows)),
            _ => None,
        })
        .collect()
}

/// The next update of `view`; script errors fail the test.
fn update_of(collector: &Collector, view: &str, nth: usize) -> ViewUpdate {
    let found = collector.wait_for(
        nth,
        |request| matches!(request, Request::ViewUpdate(update) if update.view == view),
    );
    match found.into_iter().nth(nth - 1).unwrap() {
        Request::ViewUpdate(update) => update,
        _ => unreachable!(),
    }
}

fn no_update(collector: &Collector, view: &str) -> bool {
    !collector
        .requests()
        .iter()
        .any(|request| matches!(request, Request::ViewUpdate(update) if update.view == view))
}

#[test]
fn an_element_is_drawn_at_once_and_a_function_when_the_widget_is_seen() {
    let script = command(
        r#"
        vireo.decorations.set(nil, {
            { line = 2, key = "now", below = ui.text("3 passed") },
            { line = 3, key = "later", above = function(view)
                return ui.text("on screen")
            end, height = 3 },
            { line = 1, below = "a plain note" },
        })
        "#,
    );
    let (host, collector, _root) = start(&script);
    run(&host);

    let found = widgets(&collector, 1);
    assert_eq!(found.len(), 2);
    let now = found
        .iter()
        .find(|(side, ..)| *side == RowsSide::Below)
        .unwrap();
    let later = found
        .iter()
        .find(|(side, ..)| *side == RowsSide::Above)
        .unwrap();
    assert!(now.1.starts_with("acme.demo.widget#"), "{now:?}");
    assert_ne!(now.1, later.1);
    assert_eq!((now.2, later.2), (0, 3));

    let drawn = update_of(&collector, &now.1, 1);
    let ViewState::Ready(tree) = &drawn.state else {
        panic!("{:?}", drawn.state)
    };
    assert!(matches!(&tree.nodes[..], [Node::Text(text)] if text.content == "3 passed"));

    // The function waits until the interface says the widget is on screen.
    assert!(no_update(&collector, &later.1));
    host.view_event(&later.1, ViewEvent::Show, 1).unwrap();
    let seen = update_of(&collector, &later.1, 1);
    let ViewState::Ready(tree) = &seen.state else {
        panic!("{:?}", seen.state)
    };
    assert!(matches!(&tree.nodes[..], [Node::Text(text)] if text.content == "on screen"));
}

#[test]
fn a_key_that_is_set_again_keeps_its_view() {
    let script = command(
        r#"
        vireo.decorations.set(nil, {
            { line = 1, key = "a", below = ui.text("a") },
            { line = 2, key = "b", below = ui.text("b") },
        })
        "#,
    );
    let (host, collector, _root) = start(&script);
    run(&host);
    let first = widgets(&collector, 1);
    assert_eq!(first.len(), 2);

    // The same keys again: the same views.
    run(&host);
    let second = widgets(&collector, 2);
    let views = |found: &[(RowsSide, String, usize)]| -> Vec<String> {
        found.iter().map(|(_, view, _)| view.clone()).collect()
    };
    assert_eq!(views(&first), views(&second));
}

#[test]
fn a_widget_that_is_no_longer_set_is_dropped_by_the_script() {
    let script = "
        local ui = vireo.ui
        local step = 0
        vireo.commands.register(\"acme.demo.run\", function()
            step += 1
            if step == 1 then
                vireo.decorations.set(nil, {
                    { line = 1, key = \"a\", below = ui.text(\"a\") },
                    { line = 2, key = \"b\", below = ui.text(\"b\") },
                })
            else
                vireo.decorations.set(nil, { { line = 2, key = \"b\", below = ui.text(\"b\") } })
            end
        end)
    ";
    let (host, collector, _root) = start(script);
    run(&host);
    let first = widgets(&collector, 1);
    run(&host);
    let second = widgets(&collector, 2);
    assert_eq!(second.len(), 1);
    assert!(first.iter().any(|(_, view, _)| *view == second[0].1));
    let gone = first
        .iter()
        .find(|(_, view, _)| *view != second[0].1)
        .unwrap();
    // Nothing answers for a view the script dropped but the interface still names.
    host.view_event(&gone.1, ViewEvent::Show, 9).unwrap();
    let answer = update_of(&collector, &gone.1, 2);
    assert!(matches!(answer.state, ViewState::Failed(_)));
}

#[test]
fn a_button_in_a_widget_runs_its_function() {
    let script = command(
        r#"
        vireo.decorations.set(nil, {
            { line = 1, below = ui.button{ label = "Run again", on_click = function()
                vireo.window.show_message("clicked")
            end } },
        })
        "#,
    );
    let (host, collector, _root) = start(&script);
    run(&host);
    let view = widgets(&collector, 1).remove(0).1;
    let drawn = update_of(&collector, &view, 1);
    let ViewState::Ready(tree) = &drawn.state else {
        panic!("{:?}", drawn.state)
    };
    let Node::Button(button) = &tree.nodes[0] else {
        panic!("{:?}", tree.nodes)
    };
    let handler = button.on_click.as_ref().unwrap().to_string();
    host.view_event(
        &view,
        ViewEvent::Run {
            handler,
            value: ViewValue::None,
        },
        2,
    )
    .unwrap();
    assert_eq!(collector.wait_messages(1), ["clicked"]);
}

#[test]
fn mistakes_in_widgets_are_told_to_the_script() {
    let script = command(
        r#"
        for index, bad in {
            { { line = 1, below = ui.text("a") }, { line = 1, below = ui.text("b") } },
            { { line = 1, below = ui.text("a"), height = 0 } },
            { { line = 1, below = ui.text("a"), height = 2.5 } },
        } do
            local ok, message = pcall(vireo.decorations.set, "a.rs", bad)
            vireo.window.set_status("bad" .. index, tostring(ok) .. ": " .. tostring(message))
        end
        "#,
    );
    let (host, collector, _root) = start(&script);
    run(&host);
    let statuses = collector.wait_for(3, |request| matches!(request, Request::SetStatus { .. }));
    let texts: Vec<String> = statuses
        .iter()
        .filter_map(|request| match request {
            Request::SetStatus { text, .. } => text.clone(),
            _ => None,
        })
        .collect();
    assert!(
        texts.iter().all(|text| text.starts_with("false")),
        "{texts:?}"
    );
    assert!(texts[0].contains("two widgets have the key"), "{texts:?}");
    assert!(texts[1].contains("height"), "{texts:?}");
}

#[test]
fn the_ids_of_widgets_that_are_gone_are_used_again() {
    // Every id the interface is shown stays with it for as long as it runs, so a script that
    // swaps its widgets for others again and again must not make a new id each time.
    let script = command(
        r#"
        for i = 1, 40 do
            vireo.decorations.set(nil, { { line = 1, key = "k" .. i, below = ui.text("x") } })
        end
        "#,
    );
    let (host, collector, _root) = start(&script);
    run(&host);
    let sets = collector.wait_for(40, |request| matches!(request, Request::Decorate { .. }));
    let mut views = std::collections::HashSet::new();
    for set in sets {
        let Request::Decorate { items, .. } = set else {
            unreachable!()
        };
        for item in items.iter() {
            if let DecorationKind::Widget { view, .. } = &item.kind {
                views.insert(view.clone());
            }
        }
    }
    assert!(views.len() <= 2, "{views:?}");
}
