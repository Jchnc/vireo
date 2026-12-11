// Helpers unwrap freely: a panic is the failure report in a test.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;

use tempfile::TempDir;
use vireo_extensions::{Activation, Extension, ExtensionError, Manifest, load_dir};

const FULL: &str = r#"
id = "acme.word-count"
name = "Word Count"
version = "1.0.0-beta.1"
description = "Counts words"
authors = ["Ada"]
main = "init.luau"
activation = ["onStartup", "onCommand:acme.word-count.count", "onLanguage:Rust", "onSave"]
permissions = ["process"]

[[themes]]
path = "themes/dusk.toml"

[[languages]]
name = "Rust"
extensions = ["rsx"]
file_names = ["Justfile"]
line_comment = "//"

[[language_servers]]
language = "Python"
name = "ruff"
command = "ruff"
args = ["server"]

[[commands]]
id = "acme.word-count.count"
title = "Count Words"
"#;

const MINIMAL: &str = "id = \"acme.min\"\nname = \"Min\"\nversion = \"0.1.0\"\n";

fn parse(source: &str) -> Result<Manifest, ExtensionError> {
    Manifest::parse(source, Path::new("extension.toml"))
}

fn error_text(source: &str) -> String {
    parse(source)
        .expect_err("the manifest must be rejected")
        .to_string()
}

#[test]
fn parses_a_full_manifest() {
    let manifest = parse(FULL).unwrap();
    assert_eq!(manifest.id, "acme.word-count");
    assert_eq!(manifest.version, "1.0.0-beta.1");
    assert_eq!(manifest.authors, ["Ada"]);
    assert_eq!(manifest.main.as_deref(), Some("init.luau"));
    assert_eq!(manifest.themes[0].path, "themes/dusk.toml");
    assert_eq!(manifest.languages[0].extensions, ["rsx"]);
    assert_eq!(manifest.languages[0].file_names, ["Justfile"]);
    assert_eq!(manifest.languages[0].line_comment.as_deref(), Some("//"));
    assert_eq!(manifest.language_servers[0].args, ["server"]);
    assert_eq!(
        manifest.activation,
        [
            Activation::OnStartup,
            Activation::OnCommand("acme.word-count.count".into()),
            Activation::OnLanguage("Rust".into()),
            Activation::OnSave,
        ]
    );
    assert_eq!(
        manifest.palette_title(&manifest.commands[0]),
        "Word Count: Count Words"
    );
}

#[test]
fn minimal_manifest_has_empty_defaults() {
    let manifest = parse(MINIMAL).unwrap();
    assert!(manifest.main.is_none());
    assert!(manifest.themes.is_empty() && manifest.commands.is_empty());
    assert_eq!(manifest.activation, []);
}

#[test]
fn activation_defaults_to_every_declared_command() {
    let manifest = parse(&format!(
        "{MINIMAL}[[commands]]\nid = \"acme.min.a\"\ntitle = \"A\"\n\
         [[commands]]\nid = \"acme.min.b\"\ntitle = \"B\"\n"
    ))
    .unwrap();
    assert_eq!(
        manifest.activation,
        [
            Activation::OnCommand("acme.min.a".into()),
            Activation::OnCommand("acme.min.b".into()),
        ]
    );
}

#[test]
fn explicit_activation_is_kept() {
    let manifest = parse(&format!(
        "activation = [\"onSave\"]\n{MINIMAL}[[commands]]\nid = \"acme.min.a\"\ntitle = \"A\"\n"
    ))
    .unwrap();
    assert_eq!(manifest.activation, [Activation::OnSave]);
}

#[test]
fn rejects_missing_required_fields() {
    for field in ["id", "name", "version"] {
        let source = MINIMAL
            .lines()
            .filter(|line| !line.starts_with(field))
            .collect::<Vec<_>>()
            .join(
                "
",
            );
        let text = error_text(&source);
        assert!(text.contains(&format!("missing field `{field}`")), "{text}");
    }
}

#[test]
fn rejects_unknown_fields_with_a_line() {
    let text = error_text(&format!("{MINIMAL}colour = \"red\"\n"));
    assert!(text.starts_with("extension.toml:4"), "{text}");
    assert!(text.contains("unknown field `colour`"), "{text}");

    let text = error_text(&format!(
        "{MINIMAL}[[themes]]\npath = \"a.toml\"\nextra = 1\n"
    ));
    assert!(text.contains("unknown field `extra`"), "{text}");
}

#[test]
fn reports_syntax_errors_with_a_line() {
    let text = error_text("id = \"a\"\nname = \n");
    assert!(text.starts_with("extension.toml:2"), "{text}");
}

#[test]
fn rejects_invalid_ids() {
    for id in [
        "",
        "Acme.Count",
        "acme..count",
        ".acme",
        "acme.",
        "acme_count",
        "-a",
        "a-.b",
        "ac me",
    ] {
        let text = error_text(&MINIMAL.replace("acme.min", id));
        assert!(text.contains("is invalid"), "`{id}`: {text}");
        assert!(text.contains("extension.toml:"), "`{id}`: {text}");
    }
    assert!(parse(&MINIMAL.replace("acme.min", "solo")).is_ok());
    assert!(parse(&MINIMAL.replace("acme.min", "a1.b-2.c")).is_ok());
}

#[test]
fn rejects_invalid_versions() {
    for version in [
        "1",
        "1.0",
        "1.0.0.0",
        "v1.0.0",
        "1.x.0",
        "1.0.0-",
        "1.0.0-a b",
        "",
    ] {
        let text = error_text(&MINIMAL.replace("0.1.0", version));
        assert!(
            text.contains("version") && text.contains("invalid"),
            "`{version}`: {text}"
        );
    }
    assert!(parse(&MINIMAL.replace("0.1.0", "10.20.30-rc.1")).is_ok());
}

#[test]
fn rejects_an_empty_name() {
    let text = error_text(&MINIMAL.replace("\"Min\"", "\"  \""));
    assert!(text.contains("`name` must not be empty"), "{text}");
}

#[test]
fn rejects_paths_that_leave_the_extension() {
    for path in [
        "../x.luau",
        "/abs.luau",
        "a/../../x.luau",
        "C:/x.luau",
        "a\\\\b.luau",
        "./x.luau",
        "",
        "a//b.luau",
    ] {
        let text = error_text(&format!("main = \"{path}\"\n{MINIMAL}"));
        assert!(text.contains("relative path"), "`{path}`: {text}");
    }
    let text = error_text(&format!("{MINIMAL}[[themes]]\npath = \"../dusk.toml\"\n"));
    assert!(text.contains("relative path"), "{text}");
}

#[test]
fn rejects_themes_that_are_not_toml() {
    let text = error_text(&format!("{MINIMAL}[[themes]]\npath = \"dusk.json\"\n"));
    assert!(text.contains("must be a `.toml` file"), "{text}");
}

#[test]
fn rejects_icon_themes_that_are_not_json() {
    let text = error_text(&format!(
        "{MINIMAL}[[icon_themes]]
path = \"icons.toml\"
"
    ));
    assert!(text.contains("must be a `.json` file"), "{text}");
    let text = error_text(&format!(
        "{MINIMAL}[[icon_themes]]
path = \"../icons.json\"
"
    ));
    assert!(text.contains("relative path"), "{text}");
}

#[test]
fn rejects_bad_language_entries() {
    let cases = [
        (
            "name = \"\"\nextensions = [\"a\"]",
            "`name` must not be empty",
        ),
        ("name = \"Rust\"", "declares nothing"),
        (
            "name = \"Rust\"\nextensions = [\".rs\"]",
            "without a leading dot",
        ),
        (
            "name = \"Rust\"\nextensions = [\"\"]",
            "without a leading dot",
        ),
        (
            "name = \"Rust\"\nfile_names = [\"a/b\"]",
            "plain, non-empty name",
        ),
        ("name = \"Rust\"\nline_comment = \"\"", "`line_comment`"),
    ];
    for (body, expected) in cases {
        let text = error_text(&format!("{MINIMAL}[[languages]]\n{body}\n"));
        assert!(text.contains(expected), "{body}: {text}");
    }
}

#[test]
fn rejects_incomplete_language_servers() {
    let text = error_text(&format!(
        "{MINIMAL}[[language_servers]]\nlanguage = \"Python\"\nname = \"ruff\"\ncommand = \"\"\n"
    ));
    assert!(text.contains("`command` must not be empty"), "{text}");
}

#[test]
fn rejects_bad_commands() {
    let cases = [
        (
            "id = \"other.run\"\ntitle = \"Run\"",
            "must start with `acme.min.`",
        ),
        (
            "id = \"acme.min.\"\ntitle = \"Run\"",
            "must start with `acme.min.`",
        ),
        (
            "id = \"acme.min.Run\"\ntitle = \"Run\"",
            "command id `acme.min.Run` is invalid",
        ),
        ("id = \"acme.min.run\"\ntitle = \" \"", "non-empty `title`"),
    ];
    for (body, expected) in cases {
        let text = error_text(&format!("{MINIMAL}[[commands]]\n{body}\n"));
        assert!(text.contains(expected), "{body}: {text}");
        assert!(text.contains("extension.toml:"), "{text}");
    }
    let text = error_text(&format!(
        "{MINIMAL}[[commands]]\nid = \"acme.min.run\"\ntitle = \"A\"\n\
         [[commands]]\nid = \"acme.min.run\"\ntitle = \"B\"\n"
    ));
    assert!(text.contains("declared twice"), "{text}");
}

#[test]
fn permissions_are_named_and_unknown_ones_are_errors() {
    let manifest = parse(
        "id = \"a.b\"
name = \"N\"
version = \"1.0.0\"
permissions = [\"network\", \"process\"]
",
    )
    .unwrap();
    assert_eq!(
        manifest.permissions,
        [
            vireo_extensions::Permission::Network,
            vireo_extensions::Permission::Process
        ]
    );
    assert_eq!(manifest.permissions[0].name(), "network");
    assert_ne!(manifest.permissions[0].describe(), "");
    let text = error_text(
        "id = \"a.b\"
name = \"N\"
version = \"1.0.0\"
permissions = [\"everything\"]
",
    );
    assert!(text.contains("unknown permission `everything`"), "{text}");
}

#[test]
fn rejects_bad_activation_events() {
    for event in [
        "onFocus",
        "onCommand:",
        "onLanguage:",
        "onCommand",
        "startup",
    ] {
        let text = error_text(&format!("activation = [\"{event}\"]\n{MINIMAL}"));
        assert!(
            text.contains("unknown activation event"),
            "`{event}`: {text}"
        );
    }
    let text = error_text(&format!(
        "activation = [\"onCommand:acme.min.ghost\"]\n{MINIMAL}"
    ));
    assert!(text.contains("not declared"), "{text}");
}

fn write_extension(root: &Path, folder: &str, manifest: &str) {
    let dir = root.join(folder);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("extension.toml"), manifest).unwrap();
}

fn manifest_with(id: &str, extra: &str) -> String {
    format!("{extra}id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\n")
}

#[test]
fn load_checks_that_referenced_files_exist() {
    let root = TempDir::new().unwrap();
    let main = "main = \"init.luau\"\n";
    write_extension(root.path(), "a", &manifest_with("a", main));
    let error = Extension::load(&root.path().join("a"))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("main script `init.luau` does not exist"),
        "{error}"
    );
    assert!(error.contains("extension.toml:1"), "{error}");

    fs::write(root.path().join("a/init.luau"), "").unwrap();
    let extension = Extension::load(&root.path().join("a")).unwrap();
    assert_eq!(
        extension.main_path(),
        Some(root.path().join("a").join("init.luau"))
    );

    let themed = format!(
        "{}[[themes]]\npath = \"themes/dusk.toml\"\n",
        manifest_with("b", "")
    );
    write_extension(root.path(), "b", &themed);
    let error = Extension::load(&root.path().join("b"))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("theme `themes/dusk.toml` does not exist"),
        "{error}"
    );
    fs::create_dir_all(root.path().join("b/themes")).unwrap();
    fs::write(root.path().join("b/themes/dusk.toml"), "").unwrap();
    let extension = Extension::load(&root.path().join("b")).unwrap();
    assert_eq!(
        extension.theme_paths(),
        [root.path().join("b").join("themes/dusk.toml")]
    );
}

#[test]
fn contributed_icon_themes_must_exist() {
    let root = TempDir::new().unwrap();
    let themed = format!(
        "{}[[icon_themes]]
path = \"icons/dusk.json\"
",
        manifest_with("c", "")
    );
    write_extension(root.path(), "c", &themed);
    let error = Extension::load(&root.path().join("c"))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("icon theme `icons/dusk.json` does not exist"),
        "{error}"
    );
    fs::create_dir_all(root.path().join("c/icons")).unwrap();
    fs::write(root.path().join("c/icons/dusk.json"), "{}").unwrap();
    let extension = Extension::load(&root.path().join("c")).unwrap();
    assert_eq!(
        extension.icon_theme_paths(),
        [root.path().join("c").join("icons/dusk.json")]
    );
}

#[test]
fn load_rejects_a_directory_named_like_a_file() {
    let root = TempDir::new().unwrap();
    write_extension(
        root.path(),
        "a",
        &manifest_with("a", "main = \"init.luau\"\n"),
    );
    fs::create_dir(root.path().join("a/init.luau")).unwrap();
    let error = Extension::load(&root.path().join("a"))
        .unwrap_err()
        .to_string();
    assert!(error.contains("is not a file"), "{error}");
}

#[test]
fn load_dir_separates_good_from_bad() {
    let root = TempDir::new().unwrap();
    write_extension(root.path(), "zeta", &manifest_with("zeta", ""));
    write_extension(root.path(), "alpha", &manifest_with("alpha", ""));
    write_extension(root.path(), "broken", "id = [");
    write_extension(
        root.path(),
        "bad-field",
        &manifest_with("bad-field", "bogus = 1\n"),
    );
    fs::create_dir(root.path().join("no-manifest")).unwrap();
    fs::write(root.path().join("stray-file.txt"), "x").unwrap();

    let (extensions, errors) = load_dir(root.path());
    let ids: Vec<&str> = extensions.iter().map(|e| e.manifest.id.as_str()).collect();
    assert_eq!(ids, ["alpha", "zeta"]);
    assert_eq!(errors.len(), 2);
    let text: Vec<String> = errors.iter().map(ToString::to_string).collect();
    assert!(
        text.iter()
            .any(|e| e.contains("bad-field") && e.contains("bogus")),
        "{text:?}"
    );
    assert!(text.iter().any(|e| e.contains("broken")), "{text:?}");
}

#[test]
fn load_dir_rejects_the_later_duplicate_id() {
    let root = TempDir::new().unwrap();
    write_extension(root.path(), "b-copy", &manifest_with("same", ""));
    write_extension(root.path(), "a-original", &manifest_with("same", ""));

    let (extensions, errors) = load_dir(root.path());
    assert_eq!(extensions.len(), 1);
    assert!(extensions[0].dir.ends_with("a-original"));
    assert_eq!(errors.len(), 1);
    assert!(matches!(&errors[0], ExtensionError::Duplicate { id, .. } if id == "same"));
    let text = errors[0].to_string();
    assert!(
        text.contains("b-copy") && text.contains("a-original"),
        "{text}"
    );
}

#[test]
fn load_dir_tolerates_a_missing_directory() {
    let root = TempDir::new().unwrap();
    let (extensions, errors) = load_dir(&root.path().join("nope"));
    assert!(extensions.is_empty() && errors.is_empty());
}

#[test]
fn rejects_snippets_that_are_not_toml_or_have_no_language() {
    let text = error_text(&format!(
        "{MINIMAL}[[snippets]]\nlanguage = \"Markdown\"\npath = \"snippets.json\"\n"
    ));
    assert!(text.contains("must be a `.toml` file"), "{text}");
    let text = error_text(&format!(
        "{MINIMAL}[[snippets]]\nlanguage = \" \"\npath = \"snippets.toml\"\n"
    ));
    assert!(text.contains("need a `language`"), "{text}");
}

#[test]
fn snippets_are_read_with_the_extension_and_a_bad_file_names_its_line() {
    let root = TempDir::new().unwrap();
    let manifest = format!(
        "{}[[snippets]]\nlanguage = \"Markdown\"\npath = \"snippets/markdown.toml\"\n",
        manifest_with("s", "")
    );
    write_extension(root.path(), "s", &manifest);
    let dir = root.path().join("s");
    let error = Extension::load(&dir).unwrap_err().to_string();
    assert!(
        error.contains("snippets file `snippets/markdown.toml` does not exist"),
        "{error}"
    );

    fs::create_dir_all(dir.join("snippets")).unwrap();
    fs::write(
        dir.join("snippets/markdown.toml"),
        "[[snippet]]\nname = \"Rule\"\nprefix = \"hr\"\nbody = 1\n",
    )
    .unwrap();
    let error = Extension::load(&dir).unwrap_err().to_string();
    assert!(
        error.contains("snippets `snippets/markdown.toml`: line 4"),
        "{error}"
    );

    fs::write(
        dir.join("snippets/markdown.toml"),
        "[[snippet]]\nname = \"Rule\"\nprefix = \"hr\"\nbody = \"---\"\n",
    )
    .unwrap();
    let extension = Extension::load(&dir).unwrap();
    assert_eq!(extension.snippets.len(), 1);
    assert_eq!(extension.snippets[0].language, "Markdown");
    assert_eq!(extension.snippets[0].snippets[0].body, "---");
}

const DEBUGGER: &str = r#"
id = "acme.dbg"
name = "Dbg"
version = "1.0.0"
permissions = ["process"]

[[debuggers]]
type = "dbg"
label = "Dbg"
languages = ["Dbg"]
program = "dbg-adapter"
args = ["--stdio"]

[[debuggers.attributes]]
name = "mode"
description = "How to run."
choices = ["fast", "slow"]

[[debuggers.configurations]]
label = "Dbg: launch"
[debuggers.configurations.body]
name = "Debug it"
"#;

#[test]
fn a_debugger_is_read_and_its_configurations_name_their_debugger() {
    let manifest = parse(DEBUGGER).unwrap();
    let debugger = &manifest.debuggers[0];
    assert_eq!(debugger.kind, "dbg");
    assert_eq!(debugger.attributes[0].choices, ["fast", "slow"]);
    // A configuration that does not say which debugger it is for is for this one.
    assert_eq!(debugger.configurations[0].body["adapter"], "dbg");
    // It starts the extension when a session of it begins.
    assert_eq!(manifest.activation, [Activation::OnDebug("dbg".into())]);
}

#[test]
fn rejects_bad_debuggers() {
    let swap = |from: &str, to: &str| DEBUGGER.replace(from, to);
    assert!(error_text(&swap("type = \"dbg\"", "type = \"codelldb\"")).contains("Vireo's own"));
    assert!(error_text(&swap("type = \"dbg\"", "type = \"Dbg 1\"")).contains("invalid"));
    assert!(
        error_text(&swap("permissions = [\"process\"]\n", "")).contains("`process` permission")
    );
    assert!(
        error_text(&swap("program = \"dbg-adapter\"", "program = \"../out\""))
            .contains("inside the extension folder")
    );
    assert!(
        error_text(&swap("program = \"dbg-adapter\"\nargs = [\"--stdio\"]", ""))
            .contains("needs a `program`")
    );
    assert!(
        error_text(&swap(
            "label = \"Dbg\"\nlanguages",
            "label = \" \"\nlanguages"
        ))
        .contains("non-empty `label`")
    );
    assert!(
        error_text(&swap(
            "name = \"Debug it\"",
            "name = \"Debug it\"\ntype = \"other\""
        ))
        .contains("not `dbg`")
    );
    assert!(error_text(&format!("{DEBUGGER}\n[[debuggers]]\ntype = \"dbg\"\nlabel = \"Again\"\naddress = \"127.0.0.1:1\"\n"))
        .contains("declared twice"));
}

#[test]
fn an_adapter_that_runs_already_needs_no_permission() {
    let source = "id = \"acme.dbg\"\nname = \"Dbg\"\nversion = \"1.0.0\"\n[[debuggers]]\ntype = \"dbg\"\nlabel = \"Dbg\"\naddress = \"127.0.0.1:4711\"\n";
    assert!(parse(source).is_ok());
    let bad = source.replace("127.0.0.1:4711", "localhost");
    assert!(error_text(&bad).contains("must be `host:port`"));
}

#[test]
fn an_extension_cannot_take_the_id_of_one_that_comes_with_vireo() {
    let error = parse("id = \"vireo.rust\"\nname = \"Mine\"\nversion = \"0.1.0\"\n")
        .expect_err("refused")
        .to_string();
    assert!(error.contains("comes with Vireo"), "{error}");
    // Other ids in the namespace are free: examples and the extensions of Vireo's own use them.
    assert!(parse("id = \"vireo.my-tool\"\nname = \"Mine\"\nversion = \"0.1.0\"\n").is_ok());
}

#[test]
fn a_language_server_needs_the_process_permission() {
    let server =
        "[[language_servers]]\nlanguage = \"Python\"\nname = \"ruff\"\ncommand = \"ruff\"\n";
    let text = error_text(&format!("{MINIMAL}{server}"));
    assert!(text.contains("`process` permission"), "{text}");
    let granted = MINIMAL.replace(
        "version = \"0.1.0\"\n",
        "version = \"0.1.0\"\npermissions = [\"process\"]\n",
    );
    assert!(parse(&format!("{granted}{server}")).is_ok());
}

#[test]
fn an_adapter_on_another_computer_needs_the_network_permission() {
    let adapter = |address: &str, permissions: &str| {
        format!(
            "id = \"acme.dbg\"\nname = \"Dbg\"\nversion = \"1.0.0\"\n{permissions}\n[[debuggers]]\ntype = \"dbg\"\nlabel = \"Dbg\"\naddress = \"{address}\"\n"
        )
    };
    for address in [
        "localhost:4711",
        "127.0.0.1:4711",
        "127.9.0.2:4711",
        "[::1]:4711",
    ] {
        assert!(parse(&adapter(address, "")).is_ok(), "{address}");
    }
    for address in [
        "adapter.example:4711",
        "192.0.2.7:4711",
        "[2001:db8::1]:4711",
    ] {
        let text = error_text(&adapter(address, ""));
        assert!(text.contains("`network` permission"), "{address}: {text}");
        let granted = adapter(address, "permissions = [\"network\"]");
        assert!(parse(&granted).is_ok(), "{address}");
    }
}
