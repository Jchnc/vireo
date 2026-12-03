use std::{
    fmt::Write as _,
    ops::Range,
    path::Path,
    sync::{Arc, atomic::AtomicBool},
};

use ropey::Rope;
use vireo_language::{Highlight, HighlightSpan, Language, LanguageRegistry, Syntax};

fn language(name: &str) -> Arc<Language> {
    LanguageRegistry::new()
        .by_name(name)
        .unwrap_or_else(|| panic!("no language {name}"))
}

fn parse(name: &str, text: &str) -> (Rope, Syntax) {
    let rope = Rope::from_str(text);
    let syntax = Syntax::parse(language(name), &rope, None, &AtomicBool::new(false))
        .expect("parsing is not cancelled");
    (rope, syntax)
}

/// Highlighted pieces of `text` as `(source text, class)`.
fn pieces<'t>(text: &'t str, spans: &[HighlightSpan]) -> Vec<(&'t str, Highlight)> {
    spans
        .iter()
        .map(|s| (&text[s.range.clone()], s.highlight))
        .collect()
}

fn highlighted(name: &str, text: &str) -> Vec<(String, Highlight)> {
    let (rope, syntax) = parse(name, text);
    pieces(text, &syntax.highlights(&rope, 0..text.len()))
        .into_iter()
        .map(|(t, h)| (t.to_owned(), h))
        .collect()
}

fn has(found: &[(String, Highlight)], text: &str, highlight: Highlight) -> bool {
    found.iter().any(|(t, h)| t == text && *h == highlight)
}

#[track_caller]
fn assert_has(found: &[(String, Highlight)], text: &str, highlight: Highlight) {
    assert!(
        has(found, text, highlight),
        "{text:?} is not {highlight:?} in {found:?}"
    );
}

#[test]
fn every_query_compiles() {
    let registry = LanguageRegistry::new();
    let mut names = registry.names();
    names.push("markdown_inline".to_owned());
    assert!(names.len() >= 16);
    for name in &names {
        language(name)
            .warm_up()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

#[test]
fn rust_snippet_gets_the_expected_classes() {
    let text = "fn main() {\n    let n = 42; // note\n    let s = \"hi\";\n}\n";
    let found = highlighted("rust", text);
    assert_has(&found, "fn", Highlight::Keyword);
    assert_has(&found, "let", Highlight::Keyword);
    assert_has(&found, "main", Highlight::Function);
    assert_has(&found, "42", Highlight::Number);
    assert_has(&found, "// note", Highlight::Comment);
    assert_has(&found, "\"hi\"", Highlight::String);
}

#[test]
fn rust_nesting_prefers_the_innermost_capture() {
    let text = "#[derive(Debug)]\nstruct A { s: &'static str }\n";
    let found = highlighted("rust", text);
    assert_has(&found, "derive", Highlight::Attribute);
    assert_has(&found, "Debug", Highlight::Type);
    assert_has(&found, "A", Highlight::Type);
    assert_has(&found, "s", Highlight::Property);
}

#[test]
fn rust_doc_comments_and_macros_keep_their_own_class() {
    let text = "/// docs\nfn f() { println!(\"x\"); }\n";
    let found = highlighted("rust", text);
    assert_has(&found, "/// docs\n", Highlight::CommentDoc);
    assert_has(&found, "println!", Highlight::Function);
}

#[test]
fn rust_escapes_have_a_class_of_their_own() {
    let found = highlighted("rust", "fn f() { let s = \"a\\nb\"; }\n");
    assert_has(&found, "\\n", Highlight::StringEscape);
    assert_has(&found, "\"a", Highlight::String);
}

#[test]
fn javascript_regular_expressions_are_not_strings() {
    let found = highlighted("javascript", "const re = /ab+c/gi;\nconst s = \"x\";\n");
    assert_has(&found, "ab+c", Highlight::Regex);
    assert_has(&found, "gi", Highlight::Regex);
    assert_has(&found, "\"x\"", Highlight::String);
}

#[test]
fn text_predicates_see_across_rope_chunks() {
    // Every line holds an all-caps name that only the `#match?` rule turns
    // into a constant; chunk boundaries fall inside some of the names.
    let line = "const ABCDEFGHIJKLMNOPQRSTUVWXYZ: u32 = 1;\n";
    let lines = 3_000;
    let text = line.repeat(lines);
    let (rope, syntax) = parse("rust", &text);
    assert!(
        rope.chunks().count() > 10,
        "the test needs a multi-chunk rope"
    );

    let spans = syntax.highlights(&rope, 0..text.len());
    let constants = spans
        .iter()
        .filter(|s| s.highlight == Highlight::Constant)
        .count();
    assert_eq!(constants, lines);
}

#[test]
fn json_keys_are_properties_and_values_are_not() {
    let found = highlighted("json", "{\"key\": \"value\", \"n\": [1, true, null]}\n");
    assert_has(&found, "\"key\"", Highlight::Property);
    assert_has(&found, "\"value\"", Highlight::String);
    assert_has(&found, "1", Highlight::Number);
    assert_has(&found, "true", Highlight::Constant);
    assert_has(&found, "null", Highlight::Constant);
}

#[test]
fn toml_tables_and_keys() {
    let found = highlighted("toml", "# c\n[package]\nname = \"x\"\nn = 3\n");
    assert_has(&found, "package", Highlight::Type);
    assert_has(&found, "name", Highlight::Property);
    assert_has(&found, "\"x\"", Highlight::String);
    assert_has(&found, "3", Highlight::Number);
    assert_has(&found, "# c", Highlight::Comment);
}

#[test]
fn markdown_inline_spans_come_from_the_injected_grammar() {
    let found = highlighted(
        "markdown",
        "# Title\n\nSome *emphasis*, **strong** and `code`.\n",
    );
    assert_has(&found, "Title", Highlight::Heading);
    assert_has(&found, "emphasis", Highlight::Emphasis);
    assert_has(&found, "strong", Highlight::Strong);
    assert_has(&found, "code", Highlight::Code);
}

#[test]
fn markdown_links_and_quotes_have_classes_of_their_own() {
    let found = highlighted(
        "markdown",
        "See [the docs](https://example.com/docs) now.\n\n> quoted *twice*\n",
    );
    assert_has(&found, "the docs", Highlight::Link);
    assert_has(&found, "https://example.com/docs", Highlight::LinkUrl);
    assert_has(&found, "twice", Highlight::Emphasis);
    assert_has(&found, "quoted ", Highlight::Quote);
    assert_has(&found, "> ", Highlight::Punctuation);
}

#[test]
fn markdown_fenced_code_uses_the_named_language() {
    let text = "text\n\n```rust\nfn f() {}\n```\n\n```py\ndef g(): pass\n```\n";
    let found = highlighted("markdown", text);
    assert_has(&found, "fn", Highlight::Keyword);
    assert_has(&found, "f", Highlight::Function);
    assert_has(&found, "def", Highlight::Keyword);
    assert_has(&found, "g", Highlight::Function);
}

#[test]
fn markdown_unknown_fence_language_is_left_plain() {
    let text = "```cobol\nMOVE 1 TO X.\n```\n";
    let found = highlighted("markdown", text);
    assert!(!found.iter().any(|(t, _)| t.contains("MOVE")), "{found:?}");
}

#[test]
fn markdown_quote_continuations_do_not_leak_into_inline_text() {
    let found = highlighted("markdown", "> some *quoted* text\n> more\n");
    assert_has(&found, "quoted", Highlight::Emphasis);
    assert_has(&found, "more\n", Highlight::Quote);
}

#[test]
fn html_script_and_style_are_highlighted_by_their_grammars() {
    let text = "<div class=\"a\">x</div>\n<script>const a = 1;</script>\n<style>p { color: red; }</style>\n";
    let found = highlighted("html", text);
    assert_has(&found, "div", Highlight::Tag);
    assert_has(&found, "class", Highlight::Attribute);
    assert_has(&found, "const", Highlight::Keyword);
    assert_has(&found, "1", Highlight::Number);
    assert_has(&found, "color", Highlight::Property);
}

#[test]
fn html_blocks_and_inline_tags_in_markdown_are_highlighted() {
    let block = highlighted("markdown", "<div>\n<script>let a = 1;</script>\n</div>\n");
    assert_has(&block, "div", Highlight::Tag);
    assert_has(&block, "let", Highlight::Keyword);

    let inline = highlighted("markdown", "text with <b>bold</b> tags\n");
    assert_has(&inline, "b", Highlight::Tag);
}

const SAMPLES: &[(&str, &str)] = &[
    (
        "rust",
        "use std::io;\n#[derive(Debug)]\nstruct Foo<'a> { x: &'a str, n: u32 }\n/// dóc 😀\nfn main() { let s = \"é😀\"; let n = 42 + 1.5; // hi ✓\n Some(x).map(|v| v + 1); println!(\"{}\", self::FOO); }\n",
    ),
    (
        "toml",
        "# c é\n[package]\nname = \"x😀\"\nd = { a = true, b.c = [1, 2] }\n[[bin]]\n\"q\" = 1979-05-27\n",
    ),
    (
        "json",
        "{\"a\": [1, 2.5, true, null], \"b\\n\": \"s😀\"} // c\n",
    ),
    (
        "javascript",
        "const f = (a) => { return `x${a}é` + 1; };\nclass A extends B { m() { this.x = 'y'; } }\nconst e = <div className=\"a\">hi</div>;\n",
    ),
    (
        "typescript",
        "interface A { x: number }\nfunction f<T>(a: T): string { return a as any; } // é\n",
    ),
    (
        "tsx",
        "const e = <div className=\"a\">{x as number}</div>;\n",
    ),
    (
        "python",
        "@dec\nclass A(B):\n    def f(self, x: int = 1):\n        return f\"v{x}é\" + 'a'  # c 😀\n",
    ),
    (
        "go",
        "package main\nimport \"fmt\"\nfunc main() { x := 1; fmt.Println(\"a😀\", x) } // é\n",
    ),
    (
        "java",
        "package demo;
/** dóc */
@Test
class A<T> { int n = 1; void f(String s) { n += 2; var t = \"é😀\"; } } // c
",
    ),
    (
        "kotlin",
        "package demo
/** dóc */
@Test
class A<T>(val n: Int) { fun f(s: String) { val t = \"é😀\"; n + 2 } } // c
",
    ),
    (
        "c",
        "#include <stdio.h>\nint main(void) { char *s = \"é\"; return 0; } // c\n",
    ),
    (
        "cpp",
        "#include <vector>\nclass A { public: int f() const; };\nstd::vector<int> v; auto x = nullptr; // é\n",
    ),
    (
        "html",
        "<!doctype html>\n<div class=\"a\">é</div>\n<script>const a = '😀';</script>\n<style>a { color: red; }</style>\n",
    ),
    (
        "css",
        "@media (min-width: 1px) { .a > b { color: #fff; margin: 1px; } }\n:root { --x: 1; } /* é */\n",
    ),
    (
        "bash",
        "#!/bin/bash\nfor i in 1 2; do echo \"$i é\" | grep x; done\nFOO=bar\nif [ -f x ]; then ls; fi\n",
    ),
    ("yaml", "a: 1\nb:\n  - x\n  - \"y😀\"\nc: true # é\n"),
    (
        "markdown",
        "# Tïtle\n\nSome *em* and **strong** and `code` [l](http://x).\n\n```rust\nfn f() {}\n```\n\n- item\n> quote *x* 😀\n",
    ),
    (
        "lua",
        "local function f(a) return a + 1 end\nprint(\"x😀\", f(2)) -- é\nlocal t = { a = 1 }\n",
    ),
    (
        "luau",
        "--!strict\nlocal function f(a: number): string? return `é{a}😀` end\nlocal t: { n: number } = { n = 1 } -- é\n",
    ),
];

#[track_caller]
fn assert_well_formed(text: &str, spans: &[HighlightSpan], range: &Range<usize>) {
    let mut previous_end = 0;
    for span in spans {
        let Range { start, end } = span.range;
        assert!(start < end, "empty span {span:?}");
        assert!(start >= previous_end, "unsorted or overlapping at {span:?}");
        assert!(
            start >= range.start && end <= range.end,
            "{span:?} leaves {range:?}"
        );
        assert!(
            text.is_char_boundary(start) && text.is_char_boundary(end),
            "{span:?} splits a character"
        );
        previous_end = end;
    }
}

#[test]
fn spans_are_sorted_disjoint_clipped_and_on_char_boundaries() {
    for (name, text) in SAMPLES {
        let (rope, syntax) = parse(name, text);
        let len = text.len();
        let ranges = [0..len, 0..len / 2, len / 3..len, 7..9, len..len, 3..3];
        for range in ranges {
            let spans = syntax.highlights(&rope, range.clone());
            // Only spans clipped to a range that cuts through a character
            // could split one, and the editor asks for line-aligned ranges.
            let aligned = text.is_char_boundary(range.start) && text.is_char_boundary(range.end);
            if aligned {
                assert_well_formed(text, &spans, &range);
            }
            assert!(spans.windows(2).all(|w| w[0].range.end <= w[1].range.start));
        }
        let all = syntax.highlights(&rope, 0..len);
        assert!(!all.is_empty(), "{name} produced no spans");
    }
}

#[test]
fn ranges_past_the_end_are_clamped() {
    let text = "fn f() {}\n";
    let (rope, syntax) = parse("rust", text);
    let spans = syntax.highlights(&rope, 0..10_000);
    assert_well_formed(text, &spans, &(0..text.len()));
    assert_eq!(syntax.highlights(&rope, 5_000..6_000).len(), 0);
    #[allow(clippy::reversed_empty_ranges)]
    let reversed = 4..2;
    assert_eq!(syntax.highlights(&rope, reversed).len(), 0);
}

#[test]
fn a_range_gives_the_same_spans_as_the_whole_document_clipped() {
    let mut text = String::new();
    for i in 0..200 {
        write!(
            text,
            "fn f{i}(a: u32) -> &'static str {{\n    let x = {i}; // item\n    \"s\"\n}}\n"
        )
        .unwrap();
    }
    let (rope, syntax) = parse("rust", &text);
    let all = syntax.highlights(&rope, 0..text.len());

    let line_start = |row: usize| rope.line_to_byte(row);
    let range = line_start(300)..line_start(400);
    let expected: Vec<HighlightSpan> = all
        .iter()
        .filter(|s| s.range.end > range.start && s.range.start < range.end)
        .map(|s| HighlightSpan {
            range: s.range.start.max(range.start)..s.range.end.min(range.end),
            highlight: s.highlight,
        })
        .collect();
    assert_ne!(expected.len(), 0);
    assert_eq!(syntax.highlights(&rope, range), expected);
}

#[test]
fn registry_hands_out_working_languages_for_paths() {
    let registry = LanguageRegistry::new();
    let rust = registry
        .for_path(Path::new("src/lib.rs"), None)
        .expect("rust");
    let rope = Rope::from_str("fn f() {}\n");
    let syntax = Syntax::parse(rust.clone(), &rope, None, &AtomicBool::new(false)).expect("parse");
    assert_eq!(syntax.language().name(), "Rust");
    assert!(Arc::ptr_eq(syntax.language(), &rust));
}

#[test]
fn registry_languages_and_syntax_can_be_shared_between_threads() {
    fn check<T: Send + Sync>() {}
    check::<LanguageRegistry>();
    check::<Language>();
    check::<Syntax>();

    let text = "fn main() { let n = 1; }\n";
    let (rope, syntax) = parse("rust", text);
    let expected = syntax.highlights(&rope, 0..text.len());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let fresh = Syntax::parse(
                    language("rust"),
                    &rope,
                    Some((&syntax, &[])),
                    &AtomicBool::new(false),
                )
                .expect("parse");
                assert_eq!(fresh.highlights(&rope, 0..text.len()), expected);
                assert_eq!(syntax.highlights(&rope, 0..text.len()), expected);
            });
        }
    });
}

#[test]
fn dotenv_keys_values_and_comments() {
    let found = highlighted(
        "dotenv",
        "# secrets\nDB_URL=postgres://u:p@h/db?x=1&y=2\nexport TOKEN=\"a b\"\nEMPTY=\n",
    );
    assert_has(&found, "# secrets", Highlight::Comment);
    assert_has(&found, "DB_URL", Highlight::Constant);
    assert_has(&found, "postgres://u:p@h/db?x=1&y=2", Highlight::String);
    assert_has(&found, "export", Highlight::Keyword);
    assert_has(&found, "EMPTY", Highlight::Constant);
}

#[test]
fn ignore_files_comment_with_a_hash_and_negate_with_a_bang() {
    let found = highlighted("ignore", "# build\n*.log\n!keep.log\n/dist/\n");
    assert_has(&found, "# build", Highlight::Comment);
    assert_has(&found, "*.log", Highlight::String);
    assert_has(&found, "/dist/", Highlight::String);
    // Properties files comment with `!`; an ignore file negates with it.
    assert_has(&found, "!keep.log", Highlight::Keyword);
    assert!(!has(&found, "!keep.log", Highlight::Comment));
}

#[test]
fn gitattributes_and_codeowners_split_pattern_and_value() {
    let found = highlighted("gitattributes", "# c\n*.png binary\n* text=auto eol=lf\n");
    assert_has(&found, "*.png", Highlight::String);
    assert_has(&found, "binary", Highlight::Attribute);
    assert_has(&found, "text=auto eol=lf", Highlight::Attribute);

    let found = highlighted("codeowners", "/docs/ @org/docs @me\n");
    assert_has(&found, "/docs/", Highlight::String);
    assert_has(&found, "@org/docs @me", Highlight::Function);
}

#[test]
fn ini_sections_settings_and_values() {
    let found = highlighted(
        "ini",
        "; c\n[core]\nautocrlf = true\nindent = 4\nname = x\n",
    );
    assert_has(&found, "core", Highlight::Type);
    assert_has(&found, "autocrlf", Highlight::Property);
    assert_has(&found, " true", Highlight::Constant);
    assert_has(&found, " 4", Highlight::Number);
    assert_has(&found, " x", Highlight::String);
}

#[test]
fn dockerfile_instructions_and_makefile_rules() {
    let found = highlighted(
        "dockerfile",
        "FROM rust:1.80 AS build
ENV A=b
# c
",
    );
    assert_has(&found, "FROM", Highlight::Keyword);
    assert_has(&found, "ENV", Highlight::Keyword);
    assert_has(&found, "A", Highlight::Property);
    assert_has(
        &found,
        "# c
",
        Highlight::Comment,
    );

    let found = highlighted(
        "makefile",
        "CC := gcc
.PHONY: all
all: main.o
	$(CC) -o $@
# c
",
    );
    assert_has(&found, "CC", Highlight::Constant);
    assert_has(&found, ":=", Highlight::Operator);
    assert_has(&found, "all", Highlight::Function);
    assert_has(&found, ".PHONY", Highlight::Constant);
    assert_has(&found, "# c", Highlight::Comment);
}

#[test]
fn jsonc_reads_comments() {
    let found = highlighted("jsonc", "{\n  // c\n  \"a\": 1 /* n */\n}\n");
    assert_has(&found, "// c", Highlight::Comment);
    assert_has(&found, "/* n */", Highlight::Comment);
    assert_has(&found, "\"a\"", Highlight::Property);
}

#[test]
fn java_declarations_annotations_and_literals() {
    let text = "@Test
class MathTest {
    private int count = 42;
    void adds(String label) { call(label, \"x\", null); } // note
}
";
    let found = highlighted("java", text);
    assert_has(&found, "class", Highlight::Keyword);
    assert_has(&found, "Test", Highlight::Attribute);
    assert_has(&found, "MathTest", Highlight::Type);
    assert_has(&found, "count", Highlight::Property);
    assert_has(&found, "42", Highlight::Number);
    assert_has(&found, "adds", Highlight::Function);
    assert_has(&found, "label", Highlight::Variable);
    assert_has(&found, "\"x\"", Highlight::String);
    assert_has(&found, "null", Highlight::Constant);
    assert_has(&found, "// note", Highlight::Comment);
    assert_has(&found, "{", Highlight::Punctuation);
}

#[test]
fn kotlin_declarations_annotations_and_literals() {
    let text = "@Test
class MathTest(private val seed: Int) {
    fun adds(label: String): Int { return call(label, \"x$seed\", null, 4.5) } // note
}
";
    let found = highlighted("kotlin", text);
    assert_has(&found, "class", Highlight::Keyword);
    assert_has(&found, "fun", Highlight::Keyword);
    assert_has(&found, "@Test", Highlight::Attribute);
    assert_has(&found, "MathTest", Highlight::Type);
    assert_has(&found, "String", Highlight::Type);
    assert_has(&found, "adds", Highlight::Function);
    assert_has(&found, "label", Highlight::Variable);
    assert_has(&found, "call", Highlight::Function);
    assert_has(&found, "null", Highlight::Constant);
    assert_has(&found, "4.5", Highlight::Number);
    assert_has(&found, "// note", Highlight::Comment);
    assert_has(&found, "{", Highlight::Punctuation);
}

#[test]
fn luau_types_members_calls_and_interpolation() {
    let text = "--!strict
export type Point<T> = { x: T, y: T? }
local MAX = 10
local function move(p: Point<number>, by: number): Point<number>
    local greeting = `moved {p.x} by {by}!`
    vireo.window.show_message(greeting)
    return { x = p.x + by, y = nil }
end -- note
";
    let found = highlighted("luau", text);
    assert_has(&found, "--!strict", Highlight::Attribute);
    assert_has(&found, "export", Highlight::Keyword);
    assert_has(&found, "type", Highlight::Keyword);
    assert_has(&found, "Point", Highlight::Type);
    assert_has(&found, "number", Highlight::Type);
    assert_has(&found, "x", Highlight::Property);
    assert_has(&found, "MAX", Highlight::Constant);
    assert_has(&found, "move", Highlight::Function);
    assert_has(&found, "p", Highlight::Variable);
    assert_has(&found, "vireo", Highlight::Type);
    assert_has(&found, "show_message", Highlight::Function);
    assert_has(&found, "10", Highlight::Number);
    assert_has(&found, "nil", Highlight::Constant);
    assert_has(&found, "-- note", Highlight::Comment);
    // The text of a template string is a string, and what is in braces is not.
    assert_has(&found, "`moved ", Highlight::String);
    assert_has(&found, " by ", Highlight::String);
    assert_has(&found, "!`", Highlight::String);
    assert_has(&found, "{", Highlight::Punctuation);
}

#[test]
fn luau_attributes_const_typeof_access_and_defaults() {
    let text = "type Pair<A, B = string> = { read first: A, write second: B, read: boolean }
local copy: typeof(value) = value
@native
local function fast(x: number): number
    return x
end
@[checked] function slow() end
const LIMIT = 10
const function twice(x: number) return x * 2 end
local const = 1
const = const + 1
";
    let found = highlighted("luau", text);
    assert_has(&found, "@native", Highlight::Attribute);
    assert_has(&found, "@[checked", Highlight::Attribute);
    assert_has(&found, "typeof", Highlight::Keyword);
    // A field name that is `read` is a name, and one before a name is a modifier.
    assert_has(&found, "read", Highlight::Keyword);
    assert_has(&found, "read", Highlight::Property);
    assert_has(&found, "write", Highlight::Keyword);
    assert_has(&found, "second", Highlight::Property);
    assert_has(&found, "Pair", Highlight::Type);
    assert_has(&found, "B", Highlight::Type);
    assert_has(&found, "fast", Highlight::Function);
    assert_has(&found, "twice", Highlight::Function);
    assert_has(&found, "LIMIT", Highlight::Constant);
    // `const` is a keyword before a name and a name everywhere else.
    assert_has(&found, "const", Highlight::Keyword);
    assert_has(&found, "const", Highlight::Variable);
    let keywords = found
        .iter()
        .filter(|(text, highlight)| text == "const" && *highlight == Highlight::Keyword)
        .count();
    assert_eq!(keywords, 2, "only the declarations: {found:?}");
}

#[test]
fn luau_files_are_found_by_extension_and_configuration_is_jsonc() {
    let registry = LanguageRegistry::new();
    let name = |file| registry.for_path(Path::new(file), None);
    assert_eq!(
        name("init.luau").as_deref().map(Language::name),
        Some("Luau")
    );
    assert_eq!(name("a.lua").as_deref().map(Language::name), Some("Lua"));
    assert_eq!(
        name(".luaurc").as_deref().map(Language::name),
        Some("JSONC")
    );
}

#[test]
fn xml_tags_attributes_and_comments() {
    let found = highlighted(
        "xml",
        "<?xml version=\"1.0\"?>\n<!-- c -->\n<Project Sdk=\"Microsoft.NET.Sdk\">\n  <Item a=\"1\"/>\n</Project>\n",
    );
    assert_has(&found, "Project", Highlight::Tag);
    assert_has(&found, "Item", Highlight::Tag);
    assert_has(&found, "Sdk", Highlight::Attribute);
    assert_has(&found, "\"Microsoft.NET.Sdk\"", Highlight::String);
    assert_has(&found, "<!-- c -->", Highlight::Comment);
}

#[test]
fn xml_files_are_found_by_extension_and_by_alias() {
    let registry = LanguageRegistry::new();
    for file in [
        "a.xml",
        "App.csproj",
        "Directory.Build.props",
        "a.targets",
        "a.xaml",
        "logo.svg",
        "Info.plist",
        "Strings.resx",
        "AndroidManifest.xml",
    ] {
        let found = registry.for_path(Path::new(file), None);
        assert_eq!(found.as_deref().map(Language::name), Some("XML"), "{file}");
    }
    assert!(registry.by_name("svg").is_some());
}

#[test]
fn http_requests_headers_variables_and_json_bodies() {
    let text = "@host = https://x.test\n### Create\n# @name make\nPOST {{host}}/users HTTP/1.1\nContent-Type: application/json\n\n{\"id\": 7}\n";
    let found = highlighted("http", text);
    assert_has(&found, "POST", Highlight::Keyword);
    assert_has(&found, "host", Highlight::Variable);
    assert_has(&found, "Content-Type", Highlight::Property);
    assert_has(&found, "HTTP/1.1", Highlight::Constant);
    assert_has(&found, "Create", Highlight::Type);
    // The body is JSON, on one line or over several.
    assert_has(&found, "7", Highlight::Number);
    let found = highlighted(
        "http",
        "POST /a

{
 \"id\": 8
}
",
    );
    assert_has(&found, "8", Highlight::Number);
}

#[test]
fn http_files_are_found_by_extension() {
    let registry = LanguageRegistry::new();
    for name in ["a.http", "api/b.REST"] {
        let found = registry.for_path(Path::new(name), None);
        assert_eq!(found.map(|l| l.name().to_owned()).as_deref(), Some("HTTP"));
    }
}
