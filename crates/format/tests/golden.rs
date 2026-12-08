//! Golden files: every `tests/golden/<kind>/<name>.in.<ext>` is formatted and must equal
//! `<name>.out.<ext>`, and formatting that again must change nothing. A `<name>.opts` file next to
//! it holds `key=value` lines that change the options (`width`, `indent`, `quotes`, `semicolons`,
//! `commas`, `parens`, `spacing`). Run with `UPDATE_GOLDEN=1` to write the outputs, and read
//! them before committing.

use std::fs;
use std::path::{Path, PathBuf};

use vireo_format::{ArrowParens, Indent, Language, Options, Quotes, Semicolons, TrailingCommas};

fn options(path: &Path) -> Options {
    let mut options = Options::default();
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .expect("name");
    let stem = name.split(".in.").next().expect("a stem");
    let Ok(text) = fs::read_to_string(path.with_file_name(format!("{stem}.opts"))) else {
        return options;
    };
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let (key, value) = line.split_once('=').expect("key=value");
        match (key.trim(), value.trim()) {
            ("width", value) => options.print_width = value.parse().expect("a number"),
            ("indent", "tabs") => options.indent = Indent::Tabs,
            ("indent", value) => options.indent = Indent::Spaces(value.parse().expect("a number")),
            ("quotes", "single") => options.quotes = Quotes::Single,
            ("semicolons", "as_needed") => options.semicolons = Semicolons::AsNeeded,
            ("commas", "all") => options.trailing_commas = TrailingCommas::All,
            ("commas", "es5") => options.trailing_commas = TrailingCommas::Es5,
            ("commas", "none") => options.trailing_commas = TrailingCommas::None,
            ("parens", "as_needed") => options.arrow_parens = ArrowParens::AsNeeded,
            ("spacing", "off") => options.bracket_spacing = false,
            other => panic!("unknown option {other:?}"),
        }
    }
    options
}

fn inputs(kind: &str) -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(kind);
    let mut found: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|err| panic!("{}: {err}", dir.display()))
        .map(|entry| entry.expect("entry").path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.contains(".in."))
        })
        .collect();
    found.sort();
    assert!(!found.is_empty(), "no cases in {}", dir.display());
    found
}

fn output_path(input: &Path) -> PathBuf {
    let name = input
        .file_name()
        .and_then(|name| name.to_str())
        .expect("name");
    input.with_file_name(name.replacen(".in.", ".out.", 1))
}

fn run(kind: &str, language: impl Fn(&Path) -> Language) {
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    for input in inputs(kind) {
        let name = input.display().to_string();
        let language = language(&input);
        let options = options(&input);
        let source = fs::read_to_string(&input)
            .expect("input")
            .replace("\r\n", "\n");
        let formatted = vireo_format::format(language, &source, &options)
            .unwrap_or_else(|err| panic!("{name}: {err}"));
        let expected = output_path(&input);
        if update {
            fs::write(&expected, &formatted).expect("write");
        }
        let wanted = fs::read_to_string(&expected)
            .unwrap_or_else(|err| panic!("{}: {err}", expected.display()))
            .replace("\r\n", "\n");
        assert_eq!(formatted, wanted, "{name} is not formatted as expected");
        let again = vireo_format::format(language, &formatted, &options)
            .unwrap_or_else(|err| panic!("{name} (second pass): {err}"));
        assert_eq!(
            again, formatted,
            "{name} changes when it is formatted twice"
        );
    }
}

fn by_extension(path: &Path) -> Language {
    Language::detect(
        Some(
            &path.with_file_name(
                path.file_name()
                    .and_then(|name| name.to_str())
                    .expect("name")
                    .replacen(".in.", ".", 1),
            ),
        ),
        None,
    )
    .expect("a known extension")
}

#[test]
fn xml() {
    run("xml", by_extension);
}

#[test]
fn json() {
    run("json", by_extension);
}

#[test]
fn javascript() {
    run("js", by_extension);
}

#[test]
fn typescript() {
    run("ts", by_extension);
}

#[test]
fn css() {
    run("css", by_extension);
}

#[test]
fn html() {
    run("html", by_extension);
}

#[test]
fn yaml() {
    run("yaml", by_extension);
}

#[test]
fn toml() {
    run("toml", by_extension);
}

#[test]
fn markdown() {
    run("md", by_extension);
}

#[test]
fn scss() {
    run("scss", by_extension);
}

#[test]
fn sass() {
    run("sass", by_extension);
}

#[test]
fn less() {
    run("less", by_extension);
}

#[test]
fn vue() {
    run("vue", by_extension);
}

#[test]
fn svelte() {
    run("svelte", by_extension);
}
