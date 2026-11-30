//! Views: what a script's render function becomes, and how events reach it.

// Helpers unwrap freely: a panic is the failure report in a test.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tempfile::TempDir;
use vireo_extensions::{
    Children, Extension, ExtensionError, Host, Node, Request, ToolAction, ViewEvent, ViewState,
    ViewTree, ViewUpdate, ViewValue,
};

const WAIT: Duration = Duration::from_secs(20);

struct Rig {
    host: Host,
    updates: Receiver<Request>,
    _root: TempDir,
}

/// An extension `acme.notes` with the view `acme.notes.main` drawn by `script`.
fn rig(script: &str) -> Rig {
    let root = TempDir::new().unwrap();
    let dir = root.path().join("notes");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("extension.toml"),
        "id = \"acme.notes\"\nname = \"Notes\"\nversion = \"1.0.0\"\nmain = \"init.luau\"\n\
         [[views]]\nid = \"acme.notes.main\"\ntitle = \"Notes\"\nicon = \"notebook-pen\"\n",
    )
    .unwrap();
    fs::write(dir.join("init.luau"), script).unwrap();
    let extension = Extension::load(&dir).unwrap();
    let (sender, updates) = mpsc::channel();
    let sender = Mutex::new(sender);
    let host = Host::new(move |request| {
        let _ = sender.lock().unwrap().send(request);
    });
    host.register(&[extension]);
    Rig {
        host,
        updates,
        _root: root,
    }
}

impl Rig {
    fn show(&self) {
        self.send(ViewEvent::Show, 1);
    }

    fn send(&self, event: ViewEvent, seq: u64) {
        self.host.view_event("acme.notes.main", event, seq).unwrap();
    }

    fn click(&self, handler: &str, value: ViewValue, seq: u64) {
        self.send(
            ViewEvent::Run {
                handler: handler.to_owned(),
                value,
            },
            seq,
        );
    }

    /// The next update of the view; script errors fail the test.
    fn update(&self) -> ViewUpdate {
        loop {
            match self.updates.recv_timeout(WAIT).expect("an update") {
                Request::ViewUpdate(update) => return update,
                Request::ScriptError { message, .. } => panic!("script error: {message}"),
                _ => {}
            }
        }
    }

    fn tree(&self) -> Arc<ViewTree> {
        match self.update().state {
            ViewState::Ready(tree) => tree,
            ViewState::Failed(message) => panic!("view failed: {message}"),
        }
    }
}

fn list_of(tree: &ViewTree) -> &vireo_extensions::List {
    tree.nodes
        .iter()
        .find_map(|node| match node {
            Node::List(list) => Some(list),
            _ => None,
        })
        .expect("a list")
}

const NOTES: &str = r#"
local ui = vireo.ui
local clicks = 0
vireo.views.register("acme.notes.main", function(view)
    return {
        ui.section{ title = "Notes", count = 2,
            ui.list{ key = "notes", on_select = function(key) end,
                ui.row{ key = "a", label = "Alpha", description = "first", badge = 3, icon = "file",
                    on_click = function(key) clicks += 1 end },
                ui.row{ key = "b", label = "Beta" },
            },
        },
        ui.button{ key = "go", label = "Count " .. clicks, on_click = function() clicks += 10 end },
    }
end)
"#;

#[test]
fn showing_a_view_starts_the_extension_and_draws_the_tree() {
    let rig = rig(NOTES);
    assert!(!rig.host.is_active("acme.notes"));
    rig.show();
    let update = rig.update();
    assert_eq!(update.extension, "acme.notes");
    assert_eq!(update.view, "acme.notes.main");
    assert!(rig.host.is_active("acme.notes"));
    let ViewState::Ready(tree) = update.state else {
        panic!("view failed");
    };
    let Node::Section(section) = &tree.nodes[0] else {
        panic!("a section first");
    };
    assert_eq!((section.title.as_str(), section.count), ("Notes", Some(2)));
    let Node::List(list) = &section.children[0] else {
        panic!("a list in the section");
    };
    assert_eq!(list.rows.len(), 2);
    assert_eq!(list.rows[0].key, "a");
    assert_eq!(list.rows[0].description.as_deref(), Some("first"));
    assert_eq!(list.rows[0].badge.as_deref(), Some("3"));
    assert!(list.rows[0].on_click.is_some());
    assert!(list.rows[1].on_click.is_none());
}

#[test]
fn an_event_runs_its_function_and_the_view_is_drawn_again() {
    let rig = rig(NOTES);
    rig.show();
    let first = rig.tree();
    let Node::Button(button) = &first.nodes[1] else {
        panic!("a button");
    };
    assert_eq!(button.label, "Count 0");
    let handler = button.on_click.clone().unwrap();
    rig.click(&handler, ViewValue::None, 2);
    let update = rig.update();
    assert_eq!(update.handled, 2);
    let ViewState::Ready(tree) = update.state else {
        panic!("view failed");
    };
    let Node::Button(button) = &tree.nodes[1] else {
        panic!("a button");
    };
    assert_eq!(button.label, "Count 10");
}

#[test]
fn a_draw_that_changes_nothing_hands_back_the_same_tree() {
    let rig = rig(NOTES);
    rig.show();
    let first = rig.tree();
    let Node::Section(section) = &first.nodes[0] else {
        panic!("a section");
    };
    let Node::List(list) = &section.children[0] else {
        panic!("a list");
    };
    // The row's function leaves what is drawn as it is.
    let select = list.on_select.clone().unwrap();
    rig.click(&select, ViewValue::Text("a".to_owned()), 2);
    let update = rig.update();
    assert_eq!(update.handled, 2);
    let ViewState::Ready(second) = update.state else {
        panic!("view failed");
    };
    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn rows_pass_their_key_to_their_function() {
    let rig = rig(r#"
        local ui = vireo.ui
        local seen = "nothing"
        vireo.views.register("acme.notes.main", function()
            return ui.list{ ui.row{ key = "src/main.rs", label = seen, on_click = function(key) seen = key end } }
        end)
        "#);
    rig.show();
    let tree = rig.tree();
    let row = &list_of(&tree).rows[0];
    assert_eq!(row.label, "nothing");
    rig.click(
        &row.on_click.clone().unwrap(),
        ViewValue::Text(row.key.clone()),
        2,
    );
    assert_eq!(list_of(&rig.tree()).rows[0].label, "src/main.rs");
}

#[test]
fn a_refresh_from_an_editor_event_draws_the_view_again() {
    let rig = rig(r#"
        local ui = vireo.ui
        local view_ref
        local title = "one"
        vireo.views.register("acme.notes.main", function(view)
            view_ref = view
            return ui.section{ title = title }
        end)
        vireo.on("save", function() title = "two"; view_ref:refresh() end)
        "#);
    rig.show();
    let Node::Section(section) = &rig.tree().nodes[0] else {
        panic!("a section");
    };
    assert_eq!(section.title, "one");
    rig.host.emit(vireo_extensions::Event::Saved {
        file: "a.rs".to_owned(),
        language: None,
    });
    let Node::Section(section) = &rig.tree().nodes[0] else {
        panic!("a section");
    };
    assert_eq!(section.title, "two");
}

#[test]
fn lazy_children_are_read_when_the_row_is_opened() {
    let rig = rig(r#"
        local ui = vireo.ui
        local reads = 0
        vireo.views.register("acme.notes.main", function()
            return ui.list{
                ui.row{ key = "dir", label = "dir", children = function()
                    reads += 1
                    return { ui.row{ key = "file", label = "file " .. reads } }
                end },
            }
        end)
        "#);
    rig.show();
    let tree = rig.tree();
    let row = &list_of(&tree).rows[0];
    assert_eq!(row.children, Children::Lazy);
    rig.send(
        ViewEvent::Expand {
            row: row.id.clone(),
            open: true,
        },
        2,
    );
    let tree = rig.tree();
    let Children::Loaded(children) = &list_of(&tree).rows[0].children else {
        panic!("children were read");
    };
    assert_eq!(children[0].label, "file 1");
    // Closing it forgets the children again.
    rig.send(
        ViewEvent::Expand {
            row: row.id.clone(),
            open: false,
        },
        3,
    );
    assert_eq!(list_of(&rig.tree()).rows[0].children, Children::Lazy);
}

#[test]
fn what_is_wrong_is_said_in_the_script_words_and_the_view_recovers() {
    let rig = rig(r#"
        local ui = vireo.ui
        local bad = true
        vireo.views.register("acme.notes.main", function()
            if bad then
                bad = false
                return ui.list{ ui.row{ key = "x", label = "a" }, ui.row{ key = "x", label = "b" } }
            end
            return ui.text("fine")
        end)
        "#);
    rig.show();
    match rig.update().state {
        ViewState::Failed(message) => {
            assert!(
                message.contains("two rows of a list have the key `x`"),
                "{message}"
            );
        }
        ViewState::Ready(_) => panic!("duplicate keys are an error"),
    }
    rig.send(ViewEvent::Show, 2);
    let tree = rig.tree();
    assert!(matches!(&tree.nodes[0], Node::Text(text) if text.content == "fine"));
}

#[test]
fn elements_must_come_from_the_helpers() {
    let rig = rig(r#"
        vireo.views.register("acme.notes.main", function() return { { label = "x" } } end)
        "#);
    rig.show();
    match rig.update().state {
        ViewState::Failed(message) => assert!(message.contains("not an element"), "{message}"),
        ViewState::Ready(_) => panic!("a plain table is not an element"),
    }
}

#[test]
fn strings_are_text_and_false_leaves_a_place_out() {
    let rig = rig(r#"
        local ui = vireo.ui
        vireo.views.register("acme.notes.main", function()
            return { "Plain words", false, ui.divider(), ui.text{ content = "**Bold**", markdown = true, tone = "muted" } }
        end)
        "#);
    rig.show();
    let tree = rig.tree();
    assert_eq!(tree.nodes.len(), 3);
    assert!(matches!(&tree.nodes[0], Node::Text(text) if text.content == "Plain words"));
    assert!(matches!(&tree.nodes[1], Node::Divider(_)));
    assert!(matches!(&tree.nodes[2], Node::Text(text) if text.markdown));
}

#[test]
fn a_view_must_be_declared_before_a_script_registers_it() {
    let rig = rig(r#"
        vireo.views.register("acme.notes.other", function() return nil end)
        "#);
    rig.show();
    loop {
        if let Request::ScriptError { message, .. } =
            rig.updates.recv_timeout(WAIT).expect("a request")
        {
            assert!(
                message.contains("not declared in extension.toml"),
                "{message}"
            );
            return;
        }
    }
}

#[test]
fn a_declared_view_the_script_never_registered_says_so() {
    let rig = rig("-- nothing registered");
    rig.show();
    match rig.update().state {
        ViewState::Failed(message) => assert!(message.contains("did not register"), "{message}"),
        ViewState::Ready(_) => panic!("there is nothing to draw"),
    }
}

#[test]
fn unknown_views_and_views_that_do_not_start_the_extension_are_refused() {
    let rig = rig(NOTES);
    assert!(matches!(
        rig.host
            .view_event("acme.notes.nothing", ViewEvent::Show, 1),
        Err(ExtensionError::UnknownView(_))
    ));
    // Events for an extension that is not running are dropped without starting it.
    rig.host
        .view_event(
            "acme.notes.main",
            ViewEvent::Run {
                handler: "x".to_owned(),
                value: ViewValue::None,
            },
            1,
        )
        .unwrap();
    assert!(!rig.host.is_active("acme.notes"));
}

#[test]
fn the_manifest_names_views_and_their_activation() {
    let root = TempDir::new().unwrap();
    let write = |extra: &str| {
        let dir: &Path = root.path();
        fs::write(
            dir.join("extension.toml"),
            format!("id = \"acme.notes\"\nname = \"Notes\"\nversion = \"1.0.0\"\n{extra}"),
        )
        .unwrap();
        Extension::load(dir)
    };
    let loaded = write("[[views]]\nid = \"acme.notes.main\"\ntitle = \"Notes\"\n").unwrap();
    assert_eq!(loaded.manifest.activation.len(), 1);
    assert_eq!(
        loaded.manifest.activation[0].to_string(),
        "onView:acme.notes.main"
    );
    let outside = write("[[views]]\nid = \"other.main\"\ntitle = \"Notes\"\n");
    assert!(
        outside
            .unwrap_err()
            .to_string()
            .contains("must start with `acme.notes.`")
    );
    let twice = write(
        "[[views]]\nid = \"acme.notes.a\"\ntitle = \"A\"\n[[views]]\nid = \"acme.notes.a\"\ntitle = \"B\"\n",
    );
    assert!(twice.unwrap_err().to_string().contains("declared twice"));
    let missing = write("activation = [\"onView:acme.notes.zzz\"]\n");
    assert!(missing.unwrap_err().to_string().contains("not declared"));
}

#[test]
fn a_view_can_set_and_clear_the_count_on_its_icon() {
    let rig = rig(r#"
        vireo.views.register("acme.notes.main", function(view)
            view:set_badge(3)
            view:set_badge(nil)
            return vireo.ui.text("x")
        end)
        "#);
    rig.show();
    let counts: Vec<Option<u32>> = std::iter::from_fn(|| match rig.updates.recv_timeout(WAIT) {
        Ok(Request::ViewBadge { count, .. }) => Some(count),
        Ok(Request::ViewUpdate(_)) | Err(_) => None,
        Ok(_) => Some(Some(u32::MAX)),
    })
    .collect();
    assert_eq!(counts, [Some(3), None]);
}

#[test]
fn a_badge_and_tools_can_be_set_before_the_view_is_drawn() {
    let rig = rig(r#"
        local pressed = 0
        vireo.views.set_badge("acme.notes.main", 4)
        vireo.views.set_tools("acme.notes.main", {
            { icon = "refresh-cw", tooltip = "Refresh", on_click = function() pressed += 1 end },
            { icon = "plus", tooltip = "Add", command = "acme.notes.add", disabled = true },
        })
        vireo.views.register("acme.notes.main", function()
            return vireo.ui.text("pressed " .. pressed)
        end)
        "#);
    rig.show();
    let (mut badge, mut tools) = (None, None);
    loop {
        match rig.updates.recv_timeout(WAIT).expect("a request") {
            Request::ViewBadge { count, .. } => badge = count,
            Request::ViewTools { tools: set, .. } => tools = set,
            Request::ViewUpdate(_) => break,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(badge, Some(4));
    let tools = tools.expect("tools were set");
    assert_eq!(
        tools
            .iter()
            .map(|tool| tool.tooltip.as_str())
            .collect::<Vec<_>>(),
        ["Refresh", "Add"]
    );
    assert!(!tools[0].disabled && tools[1].disabled);
    assert!(matches!(&tools[1].action, ToolAction::Command(id) if id == "acme.notes.add"));
    let ToolAction::Handler(handler) = &tools[0].action else {
        panic!("a function");
    };
    // The function of a tool runs like any other, and the view is drawn again.
    rig.click(handler, ViewValue::None, 2);
    let update = rig.update();
    assert_eq!(update.handled, 2);
    let ViewState::Ready(tree) = update.state else {
        panic!("view failed");
    };
    assert!(matches!(&tree.nodes[0], Node::Text(text) if text.content == "pressed 1"));
}

#[test]
fn tools_are_checked_and_nil_brings_back_the_declared_ones() {
    let rig = rig(r#"
        local _, undeclared = pcall(vireo.views.set_tools, "acme.other.view", {})
        local _, both = pcall(vireo.views.set_tools, "acme.notes.main", {
            { icon = "x", tooltip = "y", command = "a.b", on_click = function() end },
        })
        local _, neither = pcall(vireo.views.set_tools, "acme.notes.main", { { icon = "x", tooltip = "y" } })
        local _, silent = pcall(vireo.views.set_tools, "acme.notes.main", { { icon = "x", tooltip = "" , command = "a.b" } })
        vireo.views.set_tools("acme.notes.main", nil)
        vireo.views.register("acme.notes.main", function()
            return vireo.ui.text(table.concat({ tostring(undeclared), tostring(both), tostring(neither), tostring(silent) }, "|"))
        end)
        "#);
    rig.show();
    let mut reset = false;
    let tree = loop {
        match rig.updates.recv_timeout(WAIT).expect("a request") {
            Request::ViewTools { tools: None, .. } => reset = true,
            Request::ViewUpdate(update) => match update.state {
                ViewState::Ready(tree) => break tree,
                ViewState::Failed(message) => panic!("view failed: {message}"),
            },
            _ => {}
        }
    };
    assert!(reset, "nil puts back the tools of the manifest");
    let Node::Text(text) = &tree.nodes[0] else {
        panic!("a paragraph");
    };
    assert!(
        text.content
            .contains("view `acme.other.view` is not declared"),
        "{}",
        text.content
    );
    assert_eq!(
        text.content
            .matches("needs an `on_click` function or a `command`")
            .count(),
        2
    );
    assert!(
        text.content.contains("`tooltip` must be a string"),
        "{}",
        text.content
    );
}

#[test]
fn a_row_hears_the_rows_selected_with_it_and_a_list_hears_where_rows_were_moved() {
    let rig = rig(r#"
        local ui = vireo.ui
        local seen = "nothing"
        vireo.views.register("acme.notes.main", function()
            return {
                ui.list{
                    multiple = true,
                    on_move = function(keys, target, place)
                        seen = table.concat(keys, "+") .. ">" .. target .. " " .. place
                    end,
                    ui.row{ key = "a", label = seen, on_click = function(key, keys)
                        seen = key .. ":" .. table.concat(keys, ",")
                    end },
                    ui.row{ key = "b", label = "B" },
                },
                ui.link{ label = "Docs", icon = "book-open", on_click = function() seen = "linked" end },
            }
        end)
        "#);
    rig.show();
    let tree = rig.tree();
    let list = list_of(&tree);
    assert!(list.multiple);
    let keys = vec!["a".to_owned(), "b".to_owned()];
    let click = list.rows[0].on_click.clone().unwrap();
    rig.click(
        &click,
        ViewValue::Keys {
            key: "a".to_owned(),
            keys: keys.clone(),
        },
        2,
    );
    let ViewState::Ready(tree) = rig.update().state else {
        panic!("view failed");
    };
    assert_eq!(list_of(&tree).rows[0].label, "a:a,b");

    let moved = list.on_move.clone().unwrap();
    for (after, seq, said) in [(true, 3, "a+b>b after"), (false, 4, "a+b>b before")] {
        rig.click(
            &moved,
            ViewValue::Move {
                keys: keys.clone(),
                target: Some("b".to_owned()),
                after,
                from: "items".to_owned(),
            },
            seq,
        );
        let ViewState::Ready(tree) = rig.update().state else {
            panic!("view failed");
        };
        assert_eq!(list_of(&tree).rows[0].label, said);
    }

    let Node::Link(link) = &tree.nodes[1] else {
        panic!("a link");
    };
    assert_eq!(
        (link.label.as_str(), link.icon.as_deref()),
        ("Docs", Some("book-open"))
    );
    rig.click(&link.on_click.clone().unwrap(), ViewValue::None, 5);
    let ViewState::Ready(tree) = rig.update().state else {
        panic!("view failed");
    };
    assert_eq!(list_of(&tree).rows[0].label, "linked");
}
