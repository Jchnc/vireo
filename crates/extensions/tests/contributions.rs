//! The manifest side of API version 1: the `api` field, permissions and the
//! contributions that need no script.

// Helpers unwrap freely: a panic is the failure report in a test.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use serde_json::json;
use vireo_extensions::{
    Condition, ExtensionError, Manifest, MenuPlace, Permission, SettingKind, ViewLocation, When,
};

const HEAD: &str = "id = \"acme.demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\n";
const COMMAND: &str = "\n[[commands]]\nid = \"acme.demo.run\"\ntitle = \"Run\"\n";

fn parse(extra: &str) -> Result<Manifest, ExtensionError> {
    Manifest::parse(
        &format!("{HEAD}{extra}{COMMAND}"),
        Path::new("extension.toml"),
    )
}

fn error_text(extra: &str) -> String {
    parse(extra).expect_err("rejected").to_string()
}

#[test]
fn the_api_version_defaults_to_the_current_one() {
    assert_eq!(parse("").unwrap().api_version(), "1");
    assert_eq!(parse("api = \"1\"\n").unwrap().api_version(), "1");
    assert_eq!(parse("api = \"1.4\"\n").unwrap().api_version(), "1.4");
}

#[test]
fn an_unsupported_api_is_refused_with_a_clear_message() {
    let newer = error_text("api = \"2\"\n");
    assert!(newer.contains("needs api 2"), "{newer}");
    assert!(newer.contains("update Vireo"), "{newer}");
    assert!(newer.starts_with("extension.toml:4:"), "{newer}");
    let older = error_text("api = \"0\"\n");
    assert!(older.contains("no longer supports"), "{older}");
    for garbage in ["", "x", "1.", "1.x", ".1"] {
        let text = error_text(&format!("api = \"{garbage}\"\n"));
        assert!(text.contains("is invalid"), "{garbage}: {text}");
    }
}

#[test]
fn permissions_are_known_names_listed_once() {
    let manifest = parse(
        "permissions = [\"network\", \"files:outside-project\", \"process\", \"files:write\", \"webview\", \"clipboard:read\"]\n",
    )
    .unwrap();
    assert_eq!(manifest.permissions, Permission::ALL);
    assert!(manifest.has_permission(Permission::Process));
    assert!(!parse("").unwrap().has_permission(Permission::Network));

    assert!(error_text("permissions = [\"root\"]\n").contains("unknown permission `root`"));
    assert!(error_text("permissions = [\"network\", \"network\"]\n").contains("listed twice"));
    for permission in Permission::ALL {
        assert_ne!(permission.describe(), "");
        assert_eq!(permission.to_string(), permission.name());
    }
}

#[test]
fn keybindings_name_a_declared_command_and_valid_keys() {
    let manifest = parse(
        "[[keybindings]]\nkey = \"ctrl-alt-w\"\ncommand = \"acme.demo.run\"\n\
         when = \"editor && language:Rust\"\n\n\
         [[keybindings]]\nkey = \"ctrl-k ctrl--\"\ncommand = \"acme.demo.run\"\n",
    )
    .unwrap();
    assert_eq!(manifest.keybindings.len(), 2);
    let when = manifest.keybindings[0].when.as_ref().unwrap();
    assert_eq!(
        when.0,
        [Condition::Editor, Condition::Language("Rust".into())]
    );
    assert!(manifest.keybindings[1].when.is_none());

    let unknown = error_text("[[keybindings]]\nkey = \"ctrl-w\"\ncommand = \"acme.demo.other\"\n");
    assert!(unknown.contains("not a declared command"), "{unknown}");
    for key in ["", "ctrl-", "hyper-w", "ctrl-w-"] {
        let text = error_text(&format!(
            "[[keybindings]]\nkey = \"{key}\"\ncommand = \"acme.demo.run\"\n"
        ));
        assert!(text.contains("key binding"), "{key}: {text}");
    }
}

#[test]
fn keys_and_status_items_may_name_a_command_of_vireo() {
    let manifest = parse(
        "[[keybindings]]\nkey = \"ctrl-alt-s\"\ncommand = \"vireo.file.save-all\"\n\n\
         [[status_items]]\nid = \"go\"\ntext = \"Go\"\ncommand = \"vireo.go.to-line\"\n",
    )
    .unwrap();
    assert_eq!(manifest.keybindings[0].command, "vireo.file.save-all");
    let unknown =
        error_text("[[keybindings]]\nkey = \"ctrl-w\"\ncommand = \"vireo.file.explode\"\n");
    assert!(unknown.contains("not a declared command"), "{unknown}");
    // A menu item may run one of Vireo's, but not an id that is neither.
    let menu = parse("[[menus]]\nplace = \"tab\"\ncommand = \"vireo.file.save\"\n").unwrap();
    assert_eq!(menu.menus[0].command, "vireo.file.save");
    assert!(
        error_text("[[menus]]\nplace = \"tab\"\ncommand = \"vireo.file.explode\"\n")
            .contains("not a declared command")
    );
    let own = Manifest::parse(
        &format!("{HEAD}\n[[commands]]\nid = \"vireo.file.save\"\ntitle = \"Save\"\n"),
        Path::new("extension.toml"),
    )
    .expect_err("refused");
    assert!(own.to_string().contains("command of Vireo's own"), "{own}");
}

#[test]
fn a_view_is_in_the_sidebar_unless_it_says_it_is_in_the_panel() {
    let views = |location: &str| {
        let extra = format!("[[views]]\nid = \"acme.demo.log\"\ntitle = \"Log\"\n{location}");
        parse(&extra).map(|manifest| manifest.views[0].location)
    };
    assert_eq!(views("").unwrap(), ViewLocation::Sidebar);
    assert_eq!(
        views("location = \"sidebar\"\n").unwrap(),
        ViewLocation::Sidebar
    );
    assert_eq!(
        views("location = \"panel\"\n").unwrap(),
        ViewLocation::Panel
    );
    let wrong = views("location = \"editor\"\n")
        .expect_err("unknown place")
        .to_string();
    assert!(wrong.contains("editor"), "{wrong}");
}

#[test]
fn a_view_declares_tools_that_run_a_command() {
    let view = |tools: &str| {
        parse(&format!(
            "[[views]]\nid = \"acme.demo.log\"\ntitle = \"Log\"\ntools = {tools}\n"
        ))
    };
    let manifest = view(
        "[{ icon = \"refresh-cw\", tooltip = \"Refresh\", command = \"acme.demo.run\" }, \
         { icon = \"save\", tooltip = \"Save all\", command = \"vireo.file.save-all\" }]",
    )
    .unwrap();
    let tools = &manifest.views[0].tools;
    assert_eq!(tools.len(), 2);
    assert_eq!(
        (tools[0].icon.as_str(), tools[0].tooltip.as_str()),
        ("refresh-cw", "Refresh")
    );
    assert_eq!(tools[1].command, "vireo.file.save-all");

    let unknown = view("[{ icon = \"x\", tooltip = \"y\", command = \"acme.demo.other\" }]")
        .expect_err("a command that is not there")
        .to_string();
    assert!(unknown.contains("not a declared command"), "{unknown}");
    let tip = view("[{ icon = \"x\", tooltip = \" \", command = \"acme.demo.run\" }]")
        .expect_err("no tip")
        .to_string();
    assert!(tip.contains("non-empty `tooltip`"), "{tip}");
    let many = format!(
        "[{}]",
        ["{ icon = \"x\", tooltip = \"y\", command = \"acme.demo.run\" }"; 9].join(", ")
    );
    assert!(
        view(&many)
            .expect_err("too many")
            .to_string()
            .contains("more than 8 tools")
    );
    let stray =
        view("[{ icon = \"x\", tooltip = \"y\", command = \"acme.demo.run\", on_click = 1 }]")
            .expect_err("an unknown key")
            .to_string();
    assert!(stray.contains("on_click"), "{stray}");
}

#[test]
fn when_conditions_are_minimal_and_checked() {
    let when = When::try_from("editor && language:rust".to_owned()).unwrap();
    assert!(when.holds(true, Some("Rust")));
    assert!(!when.holds(false, Some("Rust")));
    assert!(!when.holds(true, Some("Go")));
    assert!(!when.holds(true, None));
    assert!(
        When::try_from("language:Go".to_owned())
            .unwrap()
            .holds(false, Some("go"))
    );
    for bad in ["", "focus", "language:", "editor ||"] {
        assert!(When::try_from(bad.to_owned()).is_err(), "{bad}");
    }
    let text = error_text(
        "[[keybindings]]\nkey = \"ctrl-w\"\ncommand = \"acme.demo.run\"\nwhen = \"sidebar\"\n",
    );
    assert!(text.contains("unknown condition `sidebar`"), "{text}");
}

#[test]
fn menu_items_pick_a_place_and_a_declared_command() {
    let manifest = parse(
        "[[menus]]\nplace = \"explorer-folder\"\ncommand = \"acme.demo.run\"\n\n\
         [[menus]]\nplace = \"editor\"\ncommand = \"acme.demo.run\"\nwhen = \"language:Go\"\n",
    )
    .unwrap();
    assert_eq!(manifest.menus[0].place, MenuPlace::ExplorerFolder);
    assert_eq!(manifest.menus[1].place, MenuPlace::Editor);
    assert!(error_text("[[menus]]\nplace = \"tab\"\ncommand = \"nope\"\n").contains("`nope`"));
    assert!(
        error_text("[[menus]]\nplace = \"sidebar\"\ncommand = \"acme.demo.run\"\n")
            .contains("sidebar")
    );
}

#[test]
fn status_items_have_unique_ids_and_declared_commands() {
    let manifest = parse(
        "[[status_items]]\nid = \"words\"\ntext = \"0 words\"\nicon = \"type\"\n\
         tooltip = \"Words\"\ncommand = \"acme.demo.run\"\n",
    )
    .unwrap();
    let item = &manifest.status_items[0];
    assert_eq!(item.id, "words");
    assert_eq!(item.text, "0 words");
    assert_eq!(item.icon.as_deref(), Some("type"));
    assert_eq!(item.command.as_deref(), Some("acme.demo.run"));

    let twice = "[[status_items]]\nid = \"a\"\n\n[[status_items]]\nid = \"a\"\n";
    assert!(error_text(twice).contains("declared twice"));
    let missing = "[[status_items]]\nid = \"a\"\ncommand = \"acme.demo.nope\"\n";
    assert!(error_text(missing).contains("not a declared command"));
}

#[test]
fn settings_are_typed_with_defaults() {
    let manifest = parse(
        "[[settings]]\nkey = \"enabled\"\ntype = \"bool\"\ndefault = true\ndescription = \"On\"\n\n\
         [[settings]]\nkey = \"daily_goal\"\ntype = \"number\"\ndefault = 500\nmin = 0\nmax = 9000\n\n\
         [[settings]]\nkey = \"ratio\"\ntype = \"number\"\ndefault = 0.5\nmax = 1.0\n\n\
         [[settings]]\nkey = \"greeting\"\ntype = \"string\"\ndefault = \"hi\"\ntitle = \"Hello\"\n\n\
         [[settings]]\nkey = \"unit\"\ntype = \"enum\"\noptions = [\"words\", \"characters\"]\n",
    )
    .unwrap();
    let kinds: Vec<&SettingKind> = manifest.settings.iter().map(|s| &s.kind).collect();
    assert_eq!(kinds[0], &SettingKind::Bool { default: true });
    assert_eq!(
        kinds[1],
        &SettingKind::Number {
            default: 500.0,
            min: Some(0.0),
            max: Some(9000.0),
            whole: true,
        }
    );
    assert!(matches!(kinds[2], SettingKind::Number { whole: false, .. }));
    assert_eq!(manifest.settings[1].title, "Daily goal");
    assert_eq!(manifest.settings[3].title, "Hello");
    assert_eq!(
        kinds[4],
        &SettingKind::Choice {
            options: vec!["words".into(), "characters".into()],
            default: "words".into(),
        }
    );

    let defaults: Vec<_> = manifest
        .settings
        .iter()
        .map(vireo_extensions::SettingContribution::default_value)
        .collect();
    assert_eq!(
        defaults,
        [
            json!(true),
            json!(500),
            json!(0.5),
            json!("hi"),
            json!("words")
        ]
    );
}

#[test]
fn settings_accept_only_values_of_their_type_and_range() {
    let manifest = parse(
        "[[settings]]\nkey = \"n\"\ntype = \"number\"\ndefault = 5\nmin = 1\nmax = 10\n\n\
         [[settings]]\nkey = \"c\"\ntype = \"enum\"\noptions = [\"a\", \"b\"]\n",
    )
    .unwrap();
    let (number, choice) = (&manifest.settings[0], &manifest.settings[1]);
    assert!(number.accepts(&json!(7)));
    assert!(!number.accepts(&json!(11)));
    assert!(!number.accepts(&json!(0)));
    assert!(!number.accepts(&json!(2.5)), "a whole setting");
    assert!(!number.accepts(&json!("7")));
    assert!(choice.accepts(&json!("b")));
    assert!(!choice.accepts(&json!("c")));
    assert!(!choice.accepts(&json!(true)));
}

#[test]
fn bad_settings_are_rejected_with_the_key_in_the_message() {
    let cases = [
        ("key = \"Bad\"\ntype = \"bool\"", "setting key `Bad`"),
        ("key = \"a\"\ntype = \"list\"", "unknown type `list`"),
        (
            "key = \"a\"\ntype = \"bool\"\ndefault = 1",
            "`default` must be true or false",
        ),
        (
            "key = \"a\"\ntype = \"number\"\ndefault = \"x\"",
            "`default` must be a number",
        ),
        (
            "key = \"a\"\ntype = \"number\"\nmin = 5\nmax = 1",
            "`min` is larger than `max`",
        ),
        (
            "key = \"a\"\ntype = \"number\"\nmin = 5",
            "outside `min` and `max`",
        ),
        (
            "key = \"a\"\ntype = \"enum\"",
            "non-empty list of `options`",
        ),
        (
            "key = \"a\"\ntype = \"enum\"\noptions = [\"x\"]\ndefault = \"y\"",
            "one of `options`",
        ),
        (
            "key = \"a\"\ntype = \"string\"\ndefault = 3",
            "`default` must be a string",
        ),
    ];
    for (setting, expected) in cases {
        let text = error_text(&format!("[[settings]]\n{setting}\n"));
        assert!(text.contains(expected), "{setting}: {text}");
    }
    let twice = "[[settings]]\nkey = \"a\"\ntype = \"bool\"\n\n[[settings]]\nkey = \"a\"\ntype = \"bool\"\n";
    assert!(error_text(twice).contains("declared twice"));
}

#[test]
fn tasks_are_declared_with_the_process_permission() {
    let manifest = parse(
        "permissions = [\"process\"]\n\n[[tasks]]\nname = \"Check\"\ncommand = \"mdbook\"\n\
         args = [\"test\"]\ncwd = \"docs\"\ngroup = \"test\"\ndefault = true\n\
         problem_matcher = \"generic\"\nenv = { BOOK = \"1\" }\n",
    )
    .unwrap();
    let task = &manifest.tasks[0];
    assert_eq!(
        (task.name.as_str(), task.command.as_str()),
        ("Check", "mdbook")
    );
    assert_eq!(task.args, ["test"]);
    assert!(task.default);
    assert_eq!(task.env["BOOK"], "1");

    let without = error_text("\n[[tasks]]\nname = \"Check\"\ncommand = \"mdbook\"\n");
    assert!(without.contains("`process` permission"), "{without}");
    let twice = error_text(
        "permissions = [\"process\"]\n\n[[tasks]]\nname = \"A\"\ncommand = \"x\"\n\n\
         [[tasks]]\nname = \"A\"\ncommand = \"y\"\n",
    );
    assert!(twice.contains("declared twice"), "{twice}");
    let matcher = error_text(
        "permissions = [\"process\"]\n\n[[tasks]]\nname = \"A\"\ncommand = \"x\"\n\
         problem_matcher = \"perl\"\n",
    );
    assert!(matcher.contains("expected one of"), "{matcher}");
    let outside = error_text(
        "permissions = [\"process\"]\n\n[[tasks]]\nname = \"A\"\ncommand = \"x\"\ncwd = \"../x\"\n",
    );
    assert!(outside.contains("relative path"), "{outside}");
}

#[test]
fn test_providers_and_dependencies_are_checked() {
    let manifest = parse(
        "dependencies = [\"acme.lib\"]\n\n[[test_providers]]\nid = \"acme.demo.checks\"\n\
         name = \"Checks\"\ndebug = true\n",
    )
    .unwrap();
    assert!(manifest.test_providers[0].debug);
    assert_eq!(manifest.dependencies, ["acme.lib"]);
    // Listing providers starts the extension when the Testing view lists tests.
    assert!(
        manifest
            .activation
            .iter()
            .any(|event| event.to_string() == "onTests")
    );

    assert!(
        error_text("[[test_providers]]\nid = \"other.checks\"\nname = \"x\"\n")
            .contains("must start with `acme.demo.`")
    );
    assert!(error_text("dependencies = [\"acme.demo\"]\n").contains("cannot depend on itself"));
    assert!(error_text("dependencies = [\"acme.lib\", \"acme.lib\"]\n").contains("listed twice"));
    assert!(error_text("dependencies = [\"Not Valid\"]\n").contains("is invalid"));
}
