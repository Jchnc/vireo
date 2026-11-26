use std::fs;
use std::path::Path;

use super::{Found, Programs, Tool, discover, discover_with, find_node};
use crate::{ArrowParens, Indent, Options, Quotes, Semicolons, TrailingCommas};

fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temporary folder");
    for (name, text) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("folder");
        fs::write(path, text).expect("file");
    }
    dir
}

fn found(dir: &tempfile::TempDir, file: &str) -> Option<Found> {
    discover(&dir.path().join(file))
}

fn options_of(found: &Found) -> Options {
    let mut options = Options::default();
    found.apply(&mut options);
    options
}

#[test]
fn reads_a_json_prettierrc() {
    let dir = project(&[(
        ".prettierrc",
        r#"{ "printWidth": 100, "tabWidth": 4, "singleQuote": true, "semi": false,
             "trailingComma": "es5", "bracketSpacing": false, "arrowParens": "avoid" }"#,
    )]);
    let found = found(&dir, "src/a.ts").expect("found");
    assert_eq!(found.tool, Tool::Prettier);
    assert_eq!(found.path, dir.path().join(".prettierrc"));
    let options = options_of(&found);
    assert_eq!(options.print_width, 100);
    assert_eq!(options.indent, Indent::Spaces(4));
    assert_eq!(options.quotes, Quotes::Single);
    assert_eq!(options.semicolons, Semicolons::AsNeeded);
    assert_eq!(options.trailing_commas, TrailingCommas::Es5);
    assert!(!options.bracket_spacing);
    assert_eq!(options.arrow_parens, ArrowParens::AsNeeded);
}

#[test]
fn reads_a_yaml_prettierrc_and_its_comments() {
    let dir = project(&[(
        ".prettierrc.yaml",
        "# style\nsemi: false\nsingleQuote: true # why not\nprintWidth: 90\nuseTabs: true\n",
    )]);
    let options = options_of(&found(&dir, "a.js").expect("found"));
    assert_eq!(options.semicolons, Semicolons::AsNeeded);
    assert_eq!(options.quotes, Quotes::Single);
    assert_eq!(options.print_width, 90);
    assert_eq!(options.indent, Indent::Tabs);
}

#[test]
fn reads_a_toml_prettierrc() {
    let dir = project(&[(".prettierrc.toml", "tabWidth = 3\nsemi = false\n")]);
    let options = options_of(&found(&dir, "a.js").expect("found"));
    assert_eq!(options.indent, Indent::Spaces(3));
    assert_eq!(options.semicolons, Semicolons::AsNeeded);
}

#[test]
fn reads_the_prettier_key_of_package_json() {
    let dir = project(&[(
        "package.json",
        r#"{ "name": "x", "prettier": { "singleQuote": true } }"#,
    )]);
    assert_eq!(
        options_of(&found(&dir, "a.js").expect("found")).quotes,
        Quotes::Single
    );
    let without = project(&[("package.json", r#"{ "name": "x" }"#)]);
    assert!(found(&without, "a.js").is_none());
}

#[test]
fn applies_the_overrides_that_match_the_file() {
    let dir = project(&[(
        ".prettierrc.json",
        r#"{ "semi": true,
             "overrides": [
               { "files": "*.test.js", "options": { "semi": false } },
               { "files": ["legacy/**/*.js"], "excludeFiles": "legacy/keep/*.js", "options": { "singleQuote": true, "tabWidth": 8 } }
             ] }"#,
    )]);
    let semi = |file: &str| options_of(&found(&dir, file).expect("found")).semicolons;
    assert_eq!(semi("src/a.test.js"), Semicolons::AsNeeded);
    assert_eq!(semi("src/a.js"), Semicolons::Always);
    let legacy = options_of(&found(&dir, "legacy/x/a.js").expect("found"));
    assert_eq!(legacy.quotes, Quotes::Single);
    assert_eq!(legacy.indent, Indent::Spaces(8));
    let kept = options_of(&found(&dir, "legacy/keep/a.js").expect("found"));
    assert_eq!(kept.quotes, Quotes::Double);
}

#[test]
fn the_nearest_folder_wins_and_a_file_in_it_beats_a_package_key() {
    let dir = project(&[
        (".prettierrc", r#"{ "printWidth": 120 }"#),
        ("web/.prettierrc", r#"{ "printWidth": 60 }"#),
        (
            "web/package.json",
            r#"{ "prettier": { "printWidth": 40 } }"#,
        ),
    ]);
    assert_eq!(
        options_of(&found(&dir, "web/src/a.js").expect("found")).print_width,
        60
    );
    assert_eq!(
        options_of(&found(&dir, "lib/a.js").expect("found")).print_width,
        120
    );
}

#[test]
fn what_prettier_leaves_out_is_its_default() {
    let dir = project(&[(".prettierrc", r#"{ "singleQuote": true }"#)]);
    let found = found(&dir, "a.js").expect("found");
    let mut options = Options {
        semicolons: Semicolons::AsNeeded,
        trailing_commas: TrailingCommas::None,
        ..Options::default()
    };
    found.apply(&mut options);
    assert_eq!(options.semicolons, Semicolons::Always);
    assert_eq!(options.trailing_commas, TrailingCommas::All);
    // The indentation is the editor's, which follows `.editorconfig`.
    assert_eq!(options.indent, Indent::Spaces(2));
}

#[test]
fn reads_biome_json_with_comments_and_biomes_defaults() {
    let dir = project(&[(
        "biome.jsonc",
        r#"{
          // formatting
          "formatter": { "indentStyle": "space", "indentWidth": 4, "lineWidth": 110 },
          "javascript": { "formatter": { "quoteStyle": "single", "semicolons": "asNeeded", "trailingCommas": "es5", "arrowParentheses": "asNeeded" } }
        }"#,
    )]);
    let found = found(&dir, "a.ts").expect("found");
    assert_eq!(found.tool, Tool::Biome);
    let options = options_of(&found);
    assert_eq!(options.indent, Indent::Spaces(4));
    assert_eq!(options.print_width, 110);
    assert_eq!(options.quotes, Quotes::Single);
    assert_eq!(options.semicolons, Semicolons::AsNeeded);
    assert_eq!(options.trailing_commas, TrailingCommas::Es5);
    assert_eq!(options.arrow_parens, ArrowParens::AsNeeded);

    // Biome indents with tabs unless told otherwise.
    let bare = project(&[("biome.json", "{}")]);
    assert_eq!(options_of(&found_in(&bare)).indent, Indent::Tabs);
}

fn found_in(dir: &tempfile::TempDir) -> Found {
    discover(&dir.path().join("a.ts")).expect("found")
}

#[test]
fn reads_dprint_json() {
    let dir = project(&[(
        "dprint.json",
        r#"{ "lineWidth": 100, "indentWidth": 4, "typescript": { "quoteStyle": "preferSingle", "semiColons": "asi", "trailingCommas": "never" } }"#,
    )]);
    let found = found(&dir, "a.ts").expect("found");
    assert_eq!(found.tool, Tool::Dprint);
    let options = options_of(&found);
    assert_eq!(options.print_width, 100);
    assert_eq!(options.indent, Indent::Spaces(4));
    assert_eq!(options.quotes, Quotes::Single);
    assert_eq!(options.semicolons, Semicolons::AsNeeded);
    assert_eq!(options.trailing_commas, TrailingCommas::None);
}

#[test]
fn a_file_that_is_not_a_configuration_is_passed_over() {
    let dir = project(&[
        ("src/.prettierrc", "{ not json at all"),
        (".prettierrc", r#"{ "semi": false }"#),
    ]);
    // The broken file says nothing, and the next folder up is asked.
    let broken = found(&dir, "src/a.js").expect("found");
    assert_eq!(broken.path, dir.path().join(".prettierrc"));
    assert!(discover(Path::new("nowhere/at/all.js")).is_none());
}

#[test]
fn a_configuration_that_is_a_program_is_found_and_left_unread() {
    let dir = project(&[("prettier.config.js", "module.exports = { semi: false };")]);
    let found = found(&dir, "src/a.ts").expect("found");
    assert_eq!(found.tool, Tool::Prettier);
    assert!(found.unread);
    assert_eq!(found.path, dir.path().join("prettier.config.js"));
    // What the program would say is not guessed: the options stay what they were.
    assert_eq!(options_of(&found), Options::default());
}

#[test]
fn a_configuration_that_is_a_program_is_run_when_node_is_given() {
    let Some(node) = find_node() else { return };
    let dir = project(&[
        (
            ".prettierrc.cjs",
            "module.exports = { semi: false, singleQuote: true, overrides: [\
             { files: '*.md', options: { printWidth: 40 } }] };",
        ),
        ("src/keep.txt", ""),
    ]);
    let found = discover_with(&dir.path().join("src/a.ts"), Programs::Node(&node))
        .expect("runs")
        .expect("found");
    assert!(!found.unread);
    let options = options_of(&found);
    assert_eq!(options.semicolons, Semicolons::AsNeeded);
    assert_eq!(options.quotes, Quotes::Single);
    assert_eq!(options.print_width, 80);
    let markdown = discover_with(&dir.path().join("README.md"), Programs::Node(&node))
        .expect("runs")
        .expect("found");
    assert_eq!(options_of(&markdown).print_width, 40);
}

#[test]
fn a_configuration_that_fails_stops_the_formatting_and_says_why() {
    let Some(node) = find_node() else { return };
    let dir = project(&[("prettier.config.js", "throw new Error('broken');")]);
    let err = discover_with(&dir.path().join("a.js"), Programs::Node(&node)).expect_err("fails");
    assert_eq!(err.to_string(), "prettier.config.js: broken");
}

#[test]
fn a_plain_configuration_nearer_than_a_program_wins() {
    let dir = project(&[
        ("prettier.config.js", "module.exports = { semi: false };"),
        ("packages/web/.prettierrc", r#"{ "singleQuote": true }"#),
    ]);
    let found = found(&dir, "packages/web/a.ts").expect("found");
    assert!(!found.unread);
    assert_eq!(options_of(&found).quotes, Quotes::Single);
}
