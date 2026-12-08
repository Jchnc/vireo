use std::sync::atomic::AtomicBool;

use ropey::Rope;

use super::{Documentation, MAX_SIGNATURE_BYTES};
use crate::{LanguageRegistry, Syntax};

fn parse(language: &str, text: &str) -> (Syntax, Rope) {
    let language = LanguageRegistry::new().by_name(language).expect("bundled");
    let rope = Rope::from_str(text);
    let syntax = Syntax::parse(language, &rope, None, &AtomicBool::new(false)).expect("parse");
    (syntax, rope)
}

/// The documentation at the `|` in `source`.
fn at(language: &str, source: &str) -> Option<Documentation> {
    let offset = source.find('|').expect("a marker");
    let text = source.replacen('|', "", 1);
    let (syntax, rope) = parse(language, &text);
    syntax.documentation_at(&rope, offset)
}

fn markdown(language: &str, source: &str) -> String {
    at(language, source).expect("documentation").markdown
}

fn signature(language: &str, source: &str) -> String {
    at(language, source).expect("documentation").signature
}

const TS_SOURCE: &str = "import { x } from './x';

/**
 * A request's address as logs show it: without the query string,
 * their tokens, nor the token a password reset link carries.
 *
 * @param url - the address as received
 * @returns the address that is safe to log
 */
export const logged|Url = (url: string) =>
  url.replace(/[?#].*$/s, '').replace(/\\/reset-password\\/.*/, '');

/** What a request's log lines say of it. */
const requestSerializer = (request: Request) => ({ method: request.method });

loggedUrl('/a');
";

#[test]
fn typescript_const_functions_show_their_jsdoc() {
    let found = at("TypeScript", TS_SOURCE).expect("documentation");
    assert_eq!(found.signature, "export const loggedUrl = (url: string) =>");
    assert!(
        found
            .markdown
            .starts_with("A request's address as logs show it")
    );
    assert!(
        found
            .markdown
            .contains("*@param* `url` \u{2014} the address as received")
    );
    assert!(
        found
            .markdown
            .ends_with("*@returns* the address that is safe to log")
    );
}

#[test]
fn a_use_finds_the_definition_in_the_same_file() {
    let source = TS_SOURCE
        .replace("logged|Url =", "loggedUrl =")
        .replace("loggedUrl('/a')", "logged|Url('/a')");
    let found = at("TypeScript", &source).expect("documentation");
    assert!(found.markdown.starts_with("A request's address"));
    assert!(found.signature.starts_with("export const loggedUrl"));
    let text = source.replacen('|', "", 1);
    assert_eq!(&text[found.name.clone()], "loggedUrl");
    assert!(found.name.start < text.find("loggedUrl('/a')").expect("use"));
}

#[test]
fn declarations_without_comments_still_show_their_signature() {
    let found = at("TypeScript", "const x|y = 1;\n").expect("a declaration");
    assert_eq!(found.signature, "const xy = 1;");
    assert_eq!(found.markdown, "");
    // Nothing documents what a blank line separates from it.
    let found = at("TypeScript", "/** Doc. */\n\nconst x|y = 1;\n").expect("a declaration");
    assert_eq!(found.markdown, "");
    // A plain comment is not documentation in JavaScript.
    let found = at("JavaScript", "// plain\nfunction f|oo() {}\n").expect("a declaration");
    assert_eq!(found.signature, "function foo()");
    assert_eq!(found.markdown, "");
}

#[test]
fn a_use_of_an_undocumented_declaration_finds_it() {
    let source = "export const tenures = enumValues<Tenure>()([\n  \"freehold\",\n]);\n\nconsole.log(ten|ures);\n";
    let found = at("TypeScript", source).expect("a declaration");
    assert_eq!(found.markdown, "");
    assert_eq!(
        found.signature,
        "export const tenures = enumValues<Tenure>()([ \u{2026} ])"
    );
}

#[test]
fn values_that_go_on_are_shown_as_their_first_line() {
    let source =
        "/** Doc. */\nexport const resident|ialTypes = [\n  \"a\",\n  \"b\",\n] as const;\n";
    assert_eq!(
        signature("TypeScript", source),
        "export const residentialTypes = [ \u{2026} ]"
    );
    // A value on one line is shown whole.
    let source = "/** Doc. */\nconst co|unt = [1, 2];\n";
    assert_eq!(signature("TypeScript", source), "const count = [1, 2];");
}

#[test]
fn javascript_classes_and_methods_are_documented() {
    let source = "/** A queue. */\nexport class Queue {\n  /** Adds `item`. */\n  pu|sh(item) { this.items.push(item); }\n}\n";
    assert_eq!(markdown("JavaScript", source), "Adds `item`.");
    assert_eq!(signature("JavaScript", source), "push(item)");
    let source = "/** A queue. */\nexport class Que|ue {}\n";
    assert_eq!(markdown("TypeScript", source), "A queue.");
    assert_eq!(signature("TypeScript", source), "export class Queue");
}

#[test]
fn typescript_interfaces_and_types_are_documented() {
    let source = "/** Where to listen. */\ninterface Op|tions {\n  port: number;\n}\n";
    assert_eq!(markdown("TypeScript", source), "Where to listen.");
    let source = "/** A port. */\nexport type Po|rt = number;\n";
    assert_eq!(
        signature("TypeScript", source),
        "export type Port = number;"
    );
}

#[test]
fn the_nearest_jsdoc_block_wins() {
    let source = "/** Old. */\n/** New. */\n// eslint-disable-next-line\nfunction f|oo() {}\n";
    assert_eq!(markdown("TypeScript", source), "New.");
}

#[test]
fn rust_items_show_their_doc_comments_past_attributes() {
    let source = "/// A token.\n///\n/// ```\n/// let a = 1;\n/// ```\n#[derive(Debug)]\npub struct To|ken {\n    word: String,\n}\n";
    assert_eq!(markdown("Rust", source), "A token.\n\n```\nlet a = 1;\n```");
    assert_eq!(signature("Rust", source), "pub struct Token");
}

#[test]
fn rust_functions_methods_and_fields_are_documented() {
    let source = "/// Adds.\npub fn ad|d(a: u32, b: u32) -> u32 {\n    a + b\n}\n";
    assert_eq!(markdown("Rust", source), "Adds.");
    assert_eq!(
        signature("Rust", source),
        "pub fn add(a: u32, b: u32) -> u32"
    );
    let source = "impl Queue {\n    /// Adds an item.\n    pub fn pu|sh(&mut self) {}\n}\n";
    assert_eq!(markdown("Rust", source), "Adds an item.");
    let source = "struct S {\n    /// The port.\n    po|rt: u16,\n}\n";
    assert_eq!(markdown("Rust", source), "The port.");
    let source = "/** Block docs. */\nfn f|oo() {}\n";
    assert_eq!(markdown("Rust", source), "Block docs.");
}

#[test]
fn rust_module_docs_come_from_inside() {
    let source = "mod ut|il {\n    //! Helpers.\n    //! More.\n\n    pub fn f() {}\n}\n";
    assert_eq!(markdown("Rust", source), "Helpers.\nMore.");
}

#[test]
fn rust_references_in_docs_link_to_symbols() {
    let source = "/// See [`Other`].\nfn f|oo() {}\nstruct Other;\n";
    let text = source.replacen('|', "", 1);
    let at = text.find("Other").expect("name");
    assert_eq!(
        markdown("Rust", source),
        format!("See [`Other`](symbol:{at}).")
    );
}

#[test]
fn python_docstrings_beat_comments() {
    let source = "# Not this.\ndef ad|d(a, b):\n    \"\"\"Adds two numbers.\n\n    Returns the sum.\n    \"\"\"\n    return a + b\n";
    assert_eq!(
        markdown("Python", source),
        "Adds two numbers.\n\nReturns the sum."
    );
    assert_eq!(signature("Python", source), "def add(a, b):");
}

#[test]
fn python_comments_above_definitions_and_decorators_count() {
    let source = "# Adds.\n# Quickly.\n@cache\ndef ad|d(a, b):\n    return a + b\n";
    assert_eq!(markdown("Python", source), "Adds.\nQuickly.");
    assert!(signature("Python", source).starts_with("@cache"));
    let source = "class Qu|eue:\n    \"\"\"A queue.\"\"\"\n    pass\n";
    assert_eq!(markdown("Python", source), "A queue.");
    let source = "# Where to listen.\nPO|RT = 80\n";
    assert_eq!(markdown("Python", source), "Where to listen.");
}

#[test]
fn go_comment_runs_document_declarations() {
    let source = "package p\n\n// Add returns the sum.\n// It never overflows.\nfunc Ad|d(a, b int) int {\n\treturn a + b\n}\n";
    assert_eq!(
        markdown("Go", source),
        "Add returns the sum.\nIt never overflows."
    );
    assert_eq!(signature("Go", source), "func Add(a, b int) int");
    let source = "package p\n\n// Config holds settings.\ntype Con|fig struct {\n\tPort int\n}\n";
    assert_eq!(markdown("Go", source), "Config holds settings.");
    let source =
        "package p\n\n// Run starts it.\nfunc (s *Server) Ru|n() error {\n\treturn nil\n}\n";
    assert_eq!(markdown("Go", source), "Run starts it.");
    let source = "package p\n\n//go:generate stringer\n// Mode is a mode.\ntype Mo|de int\n";
    assert_eq!(markdown("Go", source), "Mode is a mode.");
}

#[test]
fn javadoc_documents_methods_classes_and_constructors() {
    let source = "class Calc {
    /**
     * Adds two numbers.
     * @param a the first
     */
    @Override
    public int ad|d(int a, int b) {
        return a + b;
    }
}
";
    let found = at("Java", source).expect("documentation");
    assert!(found.markdown.starts_with("Adds two numbers."), "{found:?}");
    assert!(
        found.signature.contains("int add(int a, int b)"),
        "{found:?}"
    );
    let source = "/** A calculator. */
public class Ca|lc {}
";
    assert_eq!(markdown("Java", source), "A calculator.");
    let source = "class Calc {
    /** Makes one. */
    Ca|lc() {}
}
";
    assert_eq!(markdown("Java", source), "Makes one.");
}

#[test]
fn c_and_cpp_comments_document_functions_and_types() {
    let source = "/**\n * Adds two numbers.\n * @param a the first\n */\nint ad|d(int a, int b) {\n    return a + b;\n}\n";
    assert_eq!(
        markdown("C", source),
        "Adds two numbers.\n\n*@param* `a` \u{2014} the first"
    );
    assert_eq!(signature("C", source), "int add(int a, int b)");
    let source = "// A point.\nstruct Po|int {\n    int x;\n};\n";
    assert_eq!(markdown("C", source), "A point.");
    let source = "/// A queue.\nclass Qu|eue {\n};\n";
    assert_eq!(markdown("C++", source), "A queue.");
    let source = "// Adds.\nint* ad|d(int a);\n";
    assert_eq!(markdown("C", source), "Adds.");
}

#[test]
fn lua_dash_comments_document_functions() {
    let source =
        "--- Adds two numbers.\n-- Slowly.\nlocal function ad|d(a, b)\n  return a + b\nend\n";
    assert_eq!(markdown("Lua", source), "Adds two numbers.\nSlowly.");
    assert_eq!(signature("Lua", source), "local function add(a, b)");
    let source = "-- Subtracts.\nfunction M.su|b(a, b)\n  return a - b\nend\n";
    assert_eq!(markdown("Lua", source), "Subtracts.");
}

#[test]
fn luau_dash_comments_document_typed_functions() {
    let source = "--- Adds two numbers.
local function ad|d(a: number, b: number): number
  return a + b
end
";
    assert_eq!(markdown("Luau", source), "Adds two numbers.");
    assert_eq!(
        signature("Luau", source),
        "local function add(a: number, b: number): number"
    );
}

#[test]
fn bash_functions_take_the_comment_above() {
    let source = "#!/bin/sh\n# Prints a greeting.\ngre|et() {\n  echo hi\n}\n";
    assert_eq!(markdown("Bash", source), "Prints a greeting.");
}

#[test]
fn a_trailing_comment_is_not_the_next_declarations() {
    let source = "let a = 1; /** about a */\nfunction f|oo() {}\n";
    assert_eq!(markdown("TypeScript", source), "");
}

#[test]
fn uses_of_methods_on_other_objects_find_nothing() {
    let source =
        "class Queue {\n  /** Adds. */\n  push(item) {}\n}\nconst list = [];\nlist.pu|sh(1);\n";
    assert!(at("JavaScript", source).is_none());
    let source = "class Queue {\n  /** Adds. */\n  push(item) {}\n  run() { this.pu|sh(1); }\n}\n";
    assert_eq!(markdown("JavaScript", source), "Adds.");
}

#[test]
fn qualified_uses_need_the_matching_container() {
    let source = "struct Config;\nimpl Config {\n    /// Makes one.\n    fn new() -> Self { Self }\n}\nstruct Other;\nimpl Other {\n    /// Makes another.\n    fn new() -> Self { Self }\n}\nfn main() { Config::ne|w(); }\n";
    assert_eq!(markdown("Rust", source), "Makes one.");
    let source = "struct Config;\nimpl Config {\n    /// Makes one.\n    fn new() -> Self { Self }\n}\nfn main() { Vec::ne|w(); }\n";
    assert!(at("Rust", source).is_none());
}

#[test]
fn the_innermost_scope_decides_between_same_named_declarations() {
    let source = "/** Outer. */\nconst value = 1;\nfunction f() {\n  /** Inner. */\n  const value = 2;\n  return val|ue;\n}\n";
    assert_eq!(markdown("TypeScript", source), "Inner.");
    let source = "/** One. */\nfunction a() { const value = 1; }\n/** Two. */\nfunction b() { const value = 1; }\nconst y = val|ue;\n";
    assert!(at("TypeScript", source).is_none());
}

#[test]
fn definitions_are_found_by_name() {
    let text = "function a() {}\nconst b = () => a();\n";
    let (syntax, rope) = parse("TypeScript", text);
    assert_eq!(syntax.definition_of(&rope, "a", 30), Some(9));
    assert_eq!(syntax.definition_of(&rope, "missing", 30), None);
}

#[test]
fn long_signatures_are_clipped() {
    let params: Vec<String> = (0..80).map(|n| format!("arg{n}: number")).collect();
    let source = format!("/** Doc. */\nfunction f|oo({}) {{}}\n", params.join(", "));
    let signature = signature("TypeScript", &source);
    assert!(signature.ends_with('\u{2026}'));
    assert!(signature.len() <= MAX_SIGNATURE_BYTES + '\u{2026}'.len_utf8());
    let source = "/** Doc. */\nconst co|nfig = {\n  a: 1,\n  b: 2,\n};\n";
    assert_eq!(
        super::tests::signature("TypeScript", source),
        "const config = { \u{2026} }"
    );
}

#[test]
fn other_languages_have_no_documentation() {
    assert!(at("JSON", "{\"a|\": 1}").is_none());
    assert!(at("Markdown", "# Ti|tle\n").is_none());
}

#[test]
fn kdoc_documents_functions_classes_and_objects() {
    let source = "class Calc {
    /**
     * Adds two numbers.
     * @param a the first
     */
    @Synchronized
    fun ad|d(a: Int, b: Int): Int {
        return a + b
    }
}
";
    let found = at("Kotlin", source).expect("documentation");
    assert!(found.markdown.starts_with("Adds two numbers."), "{found:?}");
    assert!(
        found.signature.contains("fun add(a: Int, b: Int): Int"),
        "{found:?}"
    );
    let source = "/** A calculator. */
class Ca|lc
";
    assert_eq!(markdown("Kotlin", source), "A calculator.");
    let source = "/** The only one. */
object Sin|gle
";
    assert_eq!(markdown("Kotlin", source), "The only one.");
}
