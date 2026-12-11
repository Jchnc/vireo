//! The languages of the second table: colors, outline, indentation and what is injected, read from
//! the text of a file as the editor reads it.

use std::sync::{Arc, atomic::AtomicBool};

use ropey::Rope;
use vireo_language::{Highlight, Language, LanguageRegistry, OutlineKind, Syntax};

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

fn highlighted(name: &str, text: &str) -> Vec<(String, Highlight)> {
    let (rope, syntax) = parse(name, text);
    syntax
        .highlights(&rope, 0..text.len())
        .into_iter()
        .map(|span| (text[span.range].to_owned(), span.highlight))
        .collect()
}

#[track_caller]
fn assert_has(found: &[(String, Highlight)], text: &str, highlight: Highlight) {
    assert!(
        found.iter().any(|(t, h)| t == text && *h == highlight),
        "{text:?} is not {highlight:?} in {found:?}"
    );
}

fn outline(name: &str, text: &str) -> Vec<(String, OutlineKind, usize)> {
    let (rope, syntax) = parse(name, text);
    syntax
        .outline(&rope)
        .into_iter()
        .map(|item| (item.name, item.kind, item.depth))
        .collect()
}

#[test]
fn every_new_language_compiles_every_query() {
    for name in [
        "PHP",
        "C#",
        "Ruby",
        "SQL",
        "PowerShell",
        "Dart",
        "Swift",
        "Vue",
        "Svelte",
    ] {
        language(name)
            .warm_up()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

#[test]
fn php_colors_declarations_variables_and_strings() {
    let text = "<?php\nnamespace App;\n\n/** Doc. */\nfinal class User extends Base implements Named\n{\n    public const MAX = 10;\n    private ?string $name = null;\n\n    public function greet(string $who): string\n    {\n        // hello\n        return \"Hi {$who}\" . $this->name;\n    }\n}\n";
    let found = highlighted("php", text);
    assert_has(&found, "<?php", Highlight::Tag);
    assert_has(&found, "namespace", Highlight::Keyword);
    assert_has(&found, "User", Highlight::Type);
    assert_has(&found, "Base", Highlight::Type);
    assert_has(&found, "Named", Highlight::Type);
    assert_has(&found, "MAX", Highlight::Constant);
    assert_has(&found, "10", Highlight::Number);
    assert_has(&found, "greet", Highlight::Function);
    assert_has(&found, "$who", Highlight::Variable);
    assert_has(&found, "// hello", Highlight::Comment);
    assert_has(&found, "/** Doc. */", Highlight::Comment);
    assert_has(&found, "null", Highlight::Constant);
    assert_has(&found, "name", Highlight::Property);
}

#[test]
fn php_text_outside_the_tags_is_html_and_heredocs_name_their_language() {
    let text = "<?php $q = <<<SQL\nSELECT id FROM users\nSQL;\n?>\n<div class=\"box\"><?= $title ?></div>\n";
    let found = highlighted("php", text);
    assert_has(&found, "SELECT", Highlight::Keyword);
    assert_has(&found, "div", Highlight::Tag);
    assert_has(&found, "class", Highlight::Attribute);
    assert_has(&found, "$title", Highlight::Variable);
}

#[test]
fn php_outline_lists_the_declarations() {
    let text = "<?php\nnamespace App;\ninterface Named {}\nclass User {\n    const MAX = 1;\n    public function greet() {}\n}\nfunction helper() {}\nenum Suit { case Hearts; }\n";
    let items = outline("php", text);
    let names: Vec<(&str, OutlineKind, usize)> = items
        .iter()
        .map(|(name, kind, depth)| (name.as_str(), *kind, *depth))
        .collect();
    assert_eq!(
        names,
        [
            ("App", OutlineKind::Namespace, 0),
            ("Named", OutlineKind::Interface, 0),
            ("User", OutlineKind::Class, 0),
            ("MAX", OutlineKind::Constant, 1),
            ("greet", OutlineKind::Method, 1),
            ("helper", OutlineKind::Function, 0),
            ("Suit", OutlineKind::Enum, 0),
            ("Hearts", OutlineKind::EnumMember, 1),
        ]
    );
}

#[test]
fn csharp_colors_types_members_and_namespaces() {
    let text = "using System.Collections.Generic;\nnamespace Demo.App\n{\n    public sealed class Circle : IShape\n    {\n        public double Area => Math.PI * _r;\n        public async Task<int> RunAsync(string[] args)\n        {\n            // note\n            Console.WriteLine($\"item {args.Length}\");\n            return list.Count;\n        }\n    }\n}\n";
    let found = highlighted("c#", text);
    assert_has(&found, "using", Highlight::Keyword);
    assert_has(&found, "Circle", Highlight::Type);
    assert_has(&found, "IShape", Highlight::Type);
    assert_has(&found, "double", Highlight::Type);
    assert_has(&found, "Area", Highlight::Property);
    assert_has(&found, "Math", Highlight::Type);
    assert_has(&found, "PI", Highlight::Property);
    assert_has(&found, "RunAsync", Highlight::Function);
    assert_has(&found, "WriteLine", Highlight::Function);
    assert_has(&found, "Console", Highlight::Type);
    assert_has(&found, "// note", Highlight::Comment);
    assert_has(&found, "args", Highlight::Variable);
    // Every part of a namespace is told as the name of one.
    assert_has(&found, "System", Highlight::Type);
    assert_has(&found, "Generic", Highlight::Type);
}

#[test]
fn csharp_outline_lists_the_declarations() {
    let text = "namespace Demo.App\n{\n    public class Circle\n    {\n        public Circle(double r) {}\n        public double Area { get; }\n        public void Run() {}\n    }\n    public enum Color { Red, Green }\n}\n";
    let items = outline("c#", text);
    let names: Vec<(&str, OutlineKind, usize)> = items
        .iter()
        .map(|(name, kind, depth)| (name.as_str(), *kind, *depth))
        .collect();
    assert_eq!(
        names,
        [
            ("Demo.App", OutlineKind::Namespace, 0),
            ("Circle", OutlineKind::Class, 1),
            ("Circle", OutlineKind::Constructor, 2),
            ("Area", OutlineKind::Property, 2),
            ("Run", OutlineKind::Method, 2),
            ("Color", OutlineKind::Enum, 1),
            ("Red", OutlineKind::EnumMember, 2),
            ("Green", OutlineKind::EnumMember, 2),
        ]
    );
}

#[test]
fn ruby_names_are_variables_until_a_call_makes_them_methods() {
    let text = "# note\nmodule Shapes\n  PI = 3.14\n  class Circle < Base\n    def area(r = 1)\n      total = PI * r\n      puts total if total > 1\n      \"#{r}\"\n    end\n  end\nend\nh = { a: 1, \"b\" => :sym }\nx = /ab+c/i\n";
    let found = highlighted("ruby", text);
    assert_has(&found, "# note", Highlight::Comment);
    assert_has(&found, "module", Highlight::Keyword);
    assert_has(&found, "Shapes", Highlight::Type);
    assert_has(&found, "PI", Highlight::Constant);
    assert_has(&found, "Circle", Highlight::Type);
    assert_has(&found, "Base", Highlight::Type);
    assert_has(&found, "area", Highlight::Function);
    assert_has(&found, "puts", Highlight::Function);
    assert_has(&found, "total", Highlight::Variable);
    assert_has(&found, "a", Highlight::Property);
    assert_has(&found, ":sym", Highlight::Constant);
    assert_has(&found, "/ab+c/i", Highlight::Regex);
    assert!(
        !found
            .iter()
            .any(|(text, class)| text == "total" && *class == Highlight::Function),
        "a local variable is not a call: {found:?}"
    );
}

#[test]
fn ruby_outline_lists_modules_classes_and_methods() {
    let text = "module Shapes\n  class Circle\n    def area\n    end\n    def self.build\n    end\n  end\nend\n";
    let items = outline("ruby", text);
    let names: Vec<(&str, OutlineKind, usize)> = items
        .iter()
        .map(|(name, kind, depth)| (name.as_str(), *kind, *depth))
        .collect();
    assert_eq!(
        names,
        [
            ("Shapes", OutlineKind::Module, 0),
            ("Circle", OutlineKind::Class, 1),
            ("area", OutlineKind::Method, 2),
            ("build", OutlineKind::Method, 2),
        ]
    );
}

#[test]
fn ruby_lines_are_indented_by_the_constructs_they_are_in() {
    let text = "class A\n  def f\n    if x\n      y\n    end\n  end\nend\n";
    let (rope, syntax) = parse("ruby", text);
    let column = |marker: &str, after: bool| {
        let at = text.find(marker).expect(marker) + if after { marker.len() } else { 0 };
        syntax.indent_column(&rope, at, 2)
    };
    assert_eq!(column("class A", true), Some(2));
    assert_eq!(column("def f", true), Some(4));
    assert_eq!(column("if x", true), Some(6));
    assert_eq!(column("      y", true), Some(6));
    // Past the `end` of a construct the line is back at its level.
    assert_eq!(column("    end", true), Some(4));
}

#[test]
fn sql_keywords_names_and_literals_have_classes() {
    let text = "-- active users\nSELECT u.id, COUNT(o.id) AS n\nFROM users u\nWHERE u.active = TRUE AND u.name = 'a' AND u.deleted IS NULL\nORDER BY n DESC LIMIT 10;\n";
    let found = highlighted("sql", text);
    assert_has(&found, "-- active users", Highlight::Comment);
    assert_has(&found, "SELECT", Highlight::Keyword);
    assert_has(&found, "FROM", Highlight::Keyword);
    assert_has(&found, "DESC", Highlight::Keyword);
    assert_has(&found, "COUNT", Highlight::Function);
    assert_has(&found, "id", Highlight::Property);
    assert_has(&found, "TRUE", Highlight::Constant);
    assert_has(&found, "NULL", Highlight::Constant);
    assert_has(&found, "'a'", Highlight::String);
    assert_has(&found, "10", Highlight::Number);
}

#[test]
fn sql_outline_lists_what_is_created() {
    let text = "CREATE TABLE accounts (id INT);\nCREATE VIEW active AS SELECT 1;\nCREATE INDEX by_name ON accounts (id);\n";
    let items = outline("sql", text);
    let names: Vec<(&str, OutlineKind)> = items
        .iter()
        .map(|(name, kind, _)| (name.as_str(), *kind))
        .collect();
    assert_eq!(
        names,
        [
            ("accounts", OutlineKind::Struct),
            ("active", OutlineKind::Struct),
            ("by_name", OutlineKind::Key),
        ]
    );
}

#[test]
fn powershell_colors_commands_parameters_and_values() {
    let text = "# note\nfunction Get-Thing {\n    [CmdletBinding()]\n    param([string]$Path)\n    Get-ChildItem -Path $Path | Where-Object { $_.Length -gt 10 }\n    if ($null -eq $x) { return $true }\n    <# block #>\n}\n";
    let found = highlighted("powershell", text);
    assert_has(&found, "# note", Highlight::Comment);
    assert_has(&found, "function", Highlight::Keyword);
    assert_has(&found, "Get-Thing", Highlight::Function);
    assert_has(&found, "CmdletBinding", Highlight::Attribute);
    assert_has(&found, "-Path", Highlight::Attribute);
    assert_has(&found, "Get-ChildItem", Highlight::Function);
    assert_has(&found, "-gt", Highlight::Operator);
    assert_has(&found, "$null", Highlight::Constant);
    assert_has(&found, "$true", Highlight::Constant);
    assert_has(&found, "<# block #>", Highlight::Comment);
}

#[test]
fn powershell_outline_lists_functions_and_classes() {
    let text =
        "function Get-Thing { }\nclass Box {\n    [void] Open() { }\n}\nenum Color { Red }\n";
    let items = outline("powershell", text);
    let names: Vec<(&str, OutlineKind)> = items
        .iter()
        .map(|(name, kind, _)| (name.as_str(), *kind))
        .collect();
    assert_eq!(
        names,
        [
            ("Get-Thing", OutlineKind::Function),
            ("Box", OutlineKind::Class),
            ("Open", OutlineKind::Method),
            ("Color", OutlineKind::Enum),
        ]
    );
}

#[test]
fn dart_colors_types_calls_and_the_code_in_strings() {
    let text = "import 'dart:async';\n/// A counter.\nclass Counter extends Base {\n  final int start;\n  @override\n  Widget build(BuildContext context) {\n    var total = 0;\n    print('total: $total ${items.length}');\n    return Text(\"x\");\n  }\n}\n";
    let found = highlighted("dart", text);
    assert_has(&found, "import", Highlight::Keyword);
    assert_has(&found, "'dart:async'", Highlight::String);
    assert_has(&found, "/// A counter.", Highlight::CommentDoc);
    assert_has(&found, "Counter", Highlight::Type);
    assert_has(&found, "Base", Highlight::Type);
    assert_has(&found, "@override", Highlight::Attribute);
    assert_has(&found, "build", Highlight::Function);
    assert_has(&found, "print", Highlight::Function);
    assert_has(&found, "total", Highlight::Variable);
    assert_has(&found, "items", Highlight::Variable);
    assert_has(&found, "length", Highlight::Property);
}

#[test]
fn dart_outline_lists_classes_functions_and_methods() {
    let text =
        "class Counter {\n  Counter();\n  void inc() {}\n}\nenum Color { red }\nvoid main() {}\n";
    let items = outline("dart", text);
    let names: Vec<(&str, OutlineKind)> = items
        .iter()
        .map(|(name, kind, _)| (name.as_str(), *kind))
        .collect();
    assert_eq!(
        names,
        [
            ("Counter", OutlineKind::Class),
            ("Counter", OutlineKind::Constructor),
            ("inc", OutlineKind::Method),
            ("Color", OutlineKind::Enum),
            ("main", OutlineKind::Function),
        ]
    );
}

#[test]
fn swift_colors_declarations_types_and_attributes() {
    let text = "import Foundation\n/// A shape.\nprotocol Shape { var area: Double { get } }\n@discardableResult\nfunc add(_ item: Int) -> Bool {\n    // note\n    print(\"added \\(item)\")\n    return true\n}\n";
    let found = highlighted("swift", text);
    assert_has(&found, "import", Highlight::Keyword);
    assert_has(&found, "Foundation", Highlight::Type);
    assert_has(&found, "/// A shape.", Highlight::CommentDoc);
    assert_has(&found, "protocol", Highlight::Keyword);
    assert_has(&found, "Shape", Highlight::Type);
    assert_has(&found, "Double", Highlight::Type);
    assert_has(&found, "@discardableResult", Highlight::Attribute);
    assert_has(&found, "add", Highlight::Function);
    assert_has(&found, "print", Highlight::Function);
    assert_has(&found, "// note", Highlight::Comment);
    assert_has(&found, "true", Highlight::Constant);
}

#[test]
fn swift_outline_lists_types_and_functions() {
    let text = "protocol Shape { func area() -> Double }\nstruct Circle {\n    init(r: Double) {}\n    func area() -> Double { 1 }\n}\nfunc free() {}\n";
    let items = outline("swift", text);
    let names: Vec<(&str, OutlineKind)> = items
        .iter()
        .map(|(name, kind, _)| (name.as_str(), *kind))
        .collect();
    assert_eq!(
        names,
        [
            ("Shape", OutlineKind::Interface),
            ("area", OutlineKind::Method),
            ("Circle", OutlineKind::Class),
            ("init", OutlineKind::Constructor),
            ("area", OutlineKind::Function),
            ("free", OutlineKind::Function),
        ]
    );
}

#[test]
fn vue_colors_the_template_and_its_script_is_typescript() {
    let text = "<template>\n  <div :class=\"{ on: isOn }\" @click=\"toggle\" v-if=\"show\">{{ title }}</div>\n</template>\n\n<script setup lang=\"ts\">\nconst count: number = 0\n</script>\n";
    let found = highlighted("vue", text);
    assert_has(&found, "template", Highlight::Tag);
    assert_has(&found, "div", Highlight::Tag);
    assert_has(&found, "v-if", Highlight::Keyword);
    assert_has(&found, ":class", Highlight::Attribute);
    assert_has(&found, "@click", Highlight::Attribute);
    assert_has(&found, "title", Highlight::Variable);
    assert_has(&found, "isOn", Highlight::Variable);
    // The script is TypeScript, which the HTML grammar would have left uncolored.
    assert_has(&found, "const", Highlight::Keyword);
    assert_has(&found, "number", Highlight::Type);
}

#[test]
fn php_colors_operators_superglobals_and_the_code_in_strings() {
    let text = "<?php\n$total = $price * 2 . $_SERVER['argv'][0];\n$s = \"Hi {$this->name} and $list[0]\";\n$v = $a?->b ?? 1;\nif ($x !== null && !$y) { f(); }\n";
    let found = highlighted("php", text);
    for operator in ["=", "*", ".", "->", "?->", "??", "!==", "&&", "!"] {
        assert_has(&found, operator, Highlight::Operator);
    }
    // A superglobal is a variable, in its capitals as in its `$`.
    assert_has(&found, "$_SERVER", Highlight::Variable);
    assert_has(&found, "$this", Highlight::Keyword);
    assert_has(&found, "name", Highlight::Property);
    assert_has(&found, "$list", Highlight::Variable);
    assert_has(&found, ";", Highlight::Punctuation);
}

#[test]
fn powershell_colors_hash_keys_assignments_and_ranges() {
    let text = "param([Parameter(Mandatory = $true)] [string]$Name)\n$h = @{ Key = 'value'; Other = $null }\nforeach ($i in 1..$Count) { $total += $i }\n$items | Where-Object { $_ -gt 1 }\n$global:Counter++\n";
    let found = highlighted("powershell", text);
    assert_has(&found, "Mandatory", Highlight::Property);
    assert_has(&found, "Key", Highlight::Property);
    assert_has(&found, "Other", Highlight::Property);
    assert_has(&found, "=", Highlight::Operator);
    assert_has(&found, "+=", Highlight::Operator);
    assert_has(&found, "|", Highlight::Operator);
    assert_has(&found, "++", Highlight::Operator);
    assert_has(&found, "$total", Highlight::Variable);
    // The grammar reads `1..$Count` as the name of a command, which must not be colored as one.
    assert!(
        !found.iter().any(|(text, _)| text.contains("..")),
        "a range is colored in {found:?}"
    );
}

#[test]
fn swift_colors_enum_cases_and_leaves_the_wildcard_alone() {
    let text =
        "enum Result { case ok(Int), failure(String)\n  case plain }\nlet (data, _) = load()\n";
    let found = highlighted("swift", text);
    assert_has(&found, "ok", Highlight::Constant);
    assert_has(&found, "failure", Highlight::Constant);
    assert_has(&found, "plain", Highlight::Constant);
    assert_has(&found, "_", Highlight::Variable);
    assert!(
        !found
            .iter()
            .any(|(text, class)| text == "_" && *class == Highlight::String),
        "the wildcard is a string in {found:?}"
    );
}

#[test]
fn dart_names_with_a_capital_are_types_wherever_they_stand() {
    let text = "void main() {\n  final u = Uri.parse('x');\n  await Future.delayed(const Duration(seconds: 1));\n  final width = MAX_WIDTH;\n  throw Exception('bad');\n}\n@Deprecated('use b')\nvoid old() {}\n";
    let found = highlighted("dart", text);
    assert_has(&found, "Uri", Highlight::Type);
    assert_has(&found, "Future", Highlight::Type);
    assert_has(&found, "Duration", Highlight::Type);
    assert_has(&found, "Exception", Highlight::Type);
    assert_has(&found, "@Deprecated", Highlight::Attribute);
    // A name in capitals only is a constant, not a class.
    assert!(
        !found
            .iter()
            .any(|(text, class)| text == "MAX_WIDTH" && *class == Highlight::Type),
        "a constant is a type in {found:?}"
    );
}

#[test]
fn csharp_colors_type_parameters_enum_members_and_pattern_words() {
    let text = "interface IRepo<T> { }\nclass Box<T> where T : class { void M(object o) { var f = x => x; if (o is not null && o is A or B) { } } }\nenum Level { Low = 1, High }\n";
    let found = highlighted("c#", text);
    assert_has(&found, "T", Highlight::Type);
    assert!(
        !found
            .iter()
            .any(|(text, class)| text == "T" && *class == Highlight::Property),
        "a type parameter is a property in {found:?}"
    );
    assert_has(&found, "Low", Highlight::Constant);
    assert_has(&found, "High", Highlight::Constant);
    assert_has(&found, "not", Highlight::Keyword);
    assert_has(&found, "or", Highlight::Keyword);
    assert_has(&found, "x", Highlight::Variable);
}

#[test]
fn sql_constraints_are_keywords_and_indexes_have_their_names_and_columns() {
    let text = "CREATE TABLE t (\n  email TEXT UNIQUE,\n  age INT CHECK (age > 0),\n  team_id INTEGER REFERENCES teams(id) ON DELETE CASCADE\n);\nCREATE INDEX idx_t_email ON t (email);\nCREATE FUNCTION f() RETURNS INT AS $$ BEGIN RETURN 1; END; $$ LANGUAGE plpgsql;\n";
    let found = highlighted("sql", text);
    for keyword in ["UNIQUE", "CHECK", "CASCADE"] {
        assert_has(&found, keyword, Highlight::Keyword);
    }
    assert_has(&found, "idx_t_email", Highlight::Type);
    assert_has(&found, "email", Highlight::Property);
    assert_has(&found, "id", Highlight::Property);
    assert_has(&found, "plpgsql", Highlight::Constant);
}

#[test]
fn vue_expressions_of_the_template_are_read_as_script() {
    let text = "<template>
  <li v-for=\"(item, index) in items\" :key=\"item.id\" @click.prevent=\"select(item)\" v-if=\"index > 0 && ready\">
    {{ index + 1 }}: {{ item.name.toUpperCase() }}
  </li>
</template>
";
    let found = highlighted("vue", text);
    assert_has(&found, "{{", Highlight::Punctuation);
    assert_has(&found, "}}", Highlight::Punctuation);
    assert_has(&found, "index", Highlight::Variable);
    assert_has(&found, "+", Highlight::Operator);
    assert_has(&found, "1", Highlight::Number);
    assert_has(&found, "toUpperCase", Highlight::Function);
    assert_has(&found, "name", Highlight::Property);
    // `in` of a `v-for` and the operators of a condition.
    assert_has(&found, "in", Highlight::Keyword);
    assert_has(&found, "items", Highlight::Variable);
    assert_has(&found, "select", Highlight::Function);
    assert_has(&found, "&&", Highlight::Operator);
    assert_has(&found, "0", Highlight::Number);
}

#[test]
fn vue_dynamic_arguments_and_slots_are_colored() {
    let text = "<template>
  <Comp :[key]=\"value\" v-slot:header=\"{ item }\" #footer=\"{ total }\" />
</template>
";
    let found = highlighted("vue", text);
    assert_has(&found, "[", Highlight::Punctuation);
    assert_has(&found, "key", Highlight::Variable);
    assert_has(&found, "value", Highlight::Variable);
    assert_has(&found, "item", Highlight::Variable);
    assert_has(&found, "total", Highlight::Variable);
    assert_has(&found, "#footer", Highlight::Attribute);
    assert_has(&found, "\"", Highlight::Punctuation);
}

#[test]
fn vue_style_without_a_language_is_css() {
    let text = "<template><p>x</p></template>\n<style scoped>\n.box { color: red; }\n</style>\n";
    let found = highlighted("vue", text);
    assert_has(&found, "color", Highlight::Property);
}

#[test]
fn vue_outline_lists_the_sections() {
    let text = "<template>\n  <div><template v-if=\"a\"><p /></template></div>\n</template>\n<script>\nexport default {}\n</script>\n<style>\n</style>\n";
    let items = outline("vue", text);
    let names: Vec<&str> = items.iter().map(|(name, _, _)| name.as_str()).collect();
    assert_eq!(names, ["template", "script", "style"]);
}

#[test]
fn svelte_colors_blocks_and_its_script_and_style_are_injected() {
    let text = "<script lang=\"ts\">\n  let count: number = 0;\n</script>\n\n{#if count > 1}\n  <p>{count}</p>\n{/if}\n\n<style>\n  p { color: red; }\n</style>\n";
    let found = highlighted("svelte", text);
    assert_has(&found, "script", Highlight::Tag);
    assert_has(&found, "if", Highlight::Keyword);
    assert_has(&found, "let", Highlight::Keyword);
    assert_has(&found, "number", Highlight::Type);
    assert_has(&found, "color", Highlight::Property);
}

#[test]
fn svelte_blocks_and_tags_are_keywords_and_their_expressions_are_script() {
    let text = "{#if total > 1}
  {label}
{:else if total === 1}
  one
{:else}
  none
{/if}
{#each items as item}
  {@html item.html}
  {@const doubled = item.n * 2}
{/each}
{#await promise}
  wait
{:catch error}
  {error.message}
{/await}
";
    let found = highlighted("svelte", text);
    for keyword in [
        "if", "else if", "else", "each", "as", "html", "const", "await", "catch",
    ] {
        assert_has(&found, keyword, Highlight::Keyword);
    }
    assert_has(&found, "#", Highlight::Tag);
    assert_has(&found, ":", Highlight::Tag);
    assert_has(&found, "@", Highlight::Tag);
    assert_has(&found, "total", Highlight::Variable);
    assert_has(&found, "1", Highlight::Number);
    assert_has(&found, "===", Highlight::Operator);
    assert_has(&found, "label", Highlight::Variable);
    assert_has(&found, "html", Highlight::Property);
    assert_has(&found, "doubled", Highlight::Variable);
    assert_has(&found, "message", Highlight::Property);
}

#[test]
fn svelte_await_blocks_color_their_words_and_what_they_bind() {
    let found = highlighted(
        "svelte",
        "{#await promise then value}
  {value}
{/await}
{#await load(id) catch error}
  {error}
{/await}
",
    );
    for (word, highlight) in [
        ("then", Highlight::Keyword),
        ("catch", Highlight::Keyword),
        ("promise", Highlight::Variable),
        ("value", Highlight::Variable),
        ("load", Highlight::Function),
        ("error", Highlight::Variable),
    ] {
        assert_has(&found, word, highlight);
    }
    assert!(
        !found
            .iter()
            .any(|(text, class)| text == "then" && *class == Highlight::Variable),
        "{found:?}"
    );

    let blocks = highlighted(
        "svelte",
        "{#await promise}
  wait
{:then value}
  {value}
{:catch error}
  {error}
{/await}
",
    );
    assert_has(&blocks, "then", Highlight::Keyword);
    assert_has(&blocks, "catch", Highlight::Keyword);
    assert_has(&blocks, "promise", Highlight::Variable);
    assert_has(&blocks, "value", Highlight::Variable);
    assert_has(&blocks, "error", Highlight::Variable);
}

#[test]
fn svelte_each_blocks_color_the_item_the_index_and_the_key() {
    let has = |found: &[(String, Highlight)], text: &str, highlight| {
        found.iter().any(|(t, h)| t == text && *h == highlight)
    };
    let indexed = highlighted(
        "svelte",
        "{#each items as item, i (item.id)}
  {i}
{/each}
",
    );
    assert_has(&indexed, "as", Highlight::Keyword);
    assert_has(&indexed, "item", Highlight::Variable);
    assert_has(&indexed, "i", Highlight::Variable);
    assert_has(&indexed, "id", Highlight::Property);
    assert!(!has(&indexed, "i", Highlight::Function), "{indexed:?}");

    let keyed = highlighted(
        "svelte",
        "{#each items as item (item.id)}
  x
{/each}
",
    );
    assert_has(&keyed, "item", Highlight::Variable);
    assert_has(&keyed, "id", Highlight::Property);
    assert!(!has(&keyed, "item", Highlight::Function), "{keyed:?}");

    let plain = highlighted(
        "svelte",
        "{#each items as item, i}
  x
{/each}
",
    );
    assert_has(&plain, "item", Highlight::Variable);
    assert_has(&plain, "i", Highlight::Variable);

    let destructured = highlighted(
        "svelte",
        "{#each items as { name, size }, position (name)}
  x
{/each}
",
    );
    assert_has(&destructured, "name", Highlight::Variable);
    assert_has(&destructured, "position", Highlight::Variable);
    assert!(
        !has(&destructured, "position", Highlight::Function),
        "{destructured:?}"
    );
}

#[test]
fn svelte_attributes_and_directives_hold_script() {
    let text =
        "<Item on:click={() => select(item)} bind:value={item.name} class:active={on} {label} />
{#snippet row(entry)}
  <b>{entry}</b>
{/snippet}
{@render row(item)}
";
    let found = highlighted("svelte", text);
    assert_has(&found, "on:click", Highlight::Attribute);
    assert_has(&found, "bind:value", Highlight::Attribute);
    assert_has(&found, "class:active", Highlight::Attribute);
    assert_has(&found, "=>", Highlight::Operator);
    assert_has(&found, "select", Highlight::Function);
    assert_has(&found, "name", Highlight::Property);
    assert_has(&found, "on", Highlight::Variable);
    assert_has(&found, "label", Highlight::Variable);
    assert_has(&found, "row", Highlight::Function);
    assert_has(&found, "snippet", Highlight::Keyword);
    assert_has(&found, "render", Highlight::Keyword);
}

#[test]
fn svelte_outline_lists_the_script_and_the_style() {
    let text =
        "<script>\n  let a = 1;\n</script>\n<p>{a}</p>\n<style>\n  p { color: red; }\n</style>\n";
    let items = outline("svelte", text);
    let names: Vec<&str> = items.iter().map(|(name, _, _)| name.as_str()).collect();
    assert_eq!(names, ["script", "style"]);
}

#[test]
fn blocks_of_the_new_languages_fold() {
    for (name, first, text) in [
        (
            "php",
            1,
            "<?php\nclass A {\n    function f() {\n        return 1;\n    }\n}\n",
        ),
        ("c#", 0, "class A\n{\n    void F()\n    {\n    }\n}\n"),
        ("ruby", 0, "class A\n  def f\n    1\n  end\nend\n"),
        ("dart", 0, "class A {\n  void f() {\n    1;\n  }\n}\n"),
        (
            "swift",
            0,
            "class A {\n    func f() {\n        1\n    }\n}\n",
        ),
        ("powershell", 0, "function F {\n    1\n}\n"),
        (
            "vue",
            0,
            "<template>\n  <div>\n    x\n  </div>\n</template>\n",
        ),
        ("svelte", 0, "<main>\n  <p>\n    x\n  </p>\n</main>\n"),
    ] {
        let (rope, syntax) = parse(name, text);
        assert!(
            syntax
                .fold_ranges(&rope)
                .iter()
                .any(|fold| fold.start == first),
            "{name}: {:?}",
            syntax.fold_ranges(&rope)
        );
    }
}

/// A line or block of a comment in each language, which must be coloured as a comment.
const COMMENTS: &[(&str, &str)] = &[
    ("Rust", "// note\nfn a() {}\n/* block */\n"),
    ("TOML", "# note\na = 1\n"),
    ("JavaScript", "// note\nlet a = 1; /* block */\n"),
    ("TypeScript", "// note\nlet a: number = 1; /* block */\n"),
    ("TSX", "// note\nconst a = <b/>; /* block */\n"),
    ("Python", "# note\na = 1\n"),
    ("Go", "// note\npackage main\n/* block */\n"),
    ("Java", "// note\nclass A {}\n/* block */\n"),
    ("Kotlin", "// note\nclass A\n/* block */\n"),
    ("C", "// note\nint a;\n/* block */\n"),
    ("C++", "// note\nint a;\n/* block */\n"),
    ("HTML", "<!-- note -->\n<p>a</p>\n"),
    ("CSS", "/* note */\na { color: red }\n"),
    ("Bash", "# note\necho a\n"),
    ("YAML", "# note\na: 1\n"),
    ("Lua", "-- note\nlocal a = 1\n--[[ block ]]\n"),
    ("Luau", "-- note\nlocal a = 1\n--[[ block ]]\n"),
    ("JSONC", "// note\n{ \"a\": 1 /* block */ }\n"),
    ("Dotenv", "# note\nA=1\n"),
    ("Properties", "# note\na=1\n"),
    ("INI", "; note\n[a]\nb=1\n"),
    ("Ignore", "# note\n*.o\n"),
    ("Git Attributes", "# note\n*.rs text\n"),
    ("CODEOWNERS", "# note\n* @a\n"),
    ("Dockerfile", "# note\nFROM a\n"),
    ("Makefile", "# note\na:\n\techo\n"),
    ("XML", "<!-- note -->\n<a/>\n"),
    ("HTTP", "# note\nGET http://a.b\n"),
    ("PHP", "<?php\n// note\n$a = 1; /* block */\n# hash\n"),
    ("C#", "// note\nclass A {}\n/* block */\n"),
    ("Ruby", "# note\na = 1\n=begin\nblock\n=end\n"),
    ("SQL", "-- note\nselect 1; /* block */\n"),
    ("PowerShell", "# note\n$a = 1 <# block #>\n"),
    ("Dart", "// note\nclass A {}\n/* block */\n"),
    ("Swift", "// note\nclass A {}\n/* block */\n"),
    (
        "Vue",
        "<!-- note -->\n<template><p/></template>\n<script>\n// note\n</script>\n",
    ),
    (
        "Svelte",
        "<!-- note -->\n<p>a</p>\n<script>\n// note\n</script>\n",
    ),
    ("Markdown", "<!-- note -->\n\ntext\n"),
];

#[test]
fn every_language_colors_its_comments_as_comments() {
    let mut missing = Vec::new();
    for (name, text) in COMMENTS {
        let found = highlighted(name, text);
        let comments: Vec<&str> = found
            .iter()
            .filter(|(_, highlight)| *highlight == Highlight::Comment)
            .map(|(text, _)| text.as_str())
            .collect();
        if !comments.iter().any(|comment| comment.contains("note")) {
            missing.push(format!("{name}: {found:?}"));
        }
    }
    assert!(missing.is_empty(), "no comment in:\n{}", missing.join("\n"));
}

#[test]
fn every_language_compiles_every_query() {
    let registry = LanguageRegistry::new();
    for name in registry.names() {
        registry
            .by_name(&name)
            .expect("listed")
            .warm_up()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

/// The names an outline lists, with what each is and how deep, one line each.
fn listed(name: &str, text: &str) -> Vec<String> {
    outline(name, text)
        .into_iter()
        .map(|(name, kind, depth)| format!("{}{name}:{kind:?}", " ".repeat(depth)))
        .collect()
}

#[test]
fn rust_outline_lists_items_and_their_members() {
    let text = "mod m { pub fn inner() {} }\nstruct S { a: u8 }\nenum E { A, B }\ntrait T { fn f(&self); }\nimpl T for S { fn f(&self) {} }\nimpl S { fn new() -> S { S { a: 1 } } }\nfn main() {}\nconst C: u8 = 1;\n";
    assert_eq!(
        listed("Rust", text),
        [
            "m:Module",
            " inner:Function",
            "S:Struct",
            " a:Field",
            "E:Enum",
            " A:EnumMember",
            " B:EnumMember",
            "T:Interface",
            " f:Method",
            "T for S:Class",
            " f:Method",
            "S:Class",
            " new:Method",
            "main:Function",
            "C:Constant",
        ]
    );
}

#[test]
fn python_outline_lists_classes_methods_and_functions() {
    let text = "class A:\n    def m(self): pass\n    @staticmethod\n    def s(): pass\n\ndef f():\n    def g(): pass\n\nX = 1\n";
    assert_eq!(
        listed("Python", text),
        [
            "A:Class",
            " m:Method",
            " s:Method",
            "f:Function",
            " g:Function",
            "X:Variable"
        ]
    );
}

#[test]
fn go_outline_lists_types_functions_and_methods() {
    let text = "package main\ntype S struct { A int }\ntype I interface{ M() }\ntype N int\nfunc (s S) M() {}\nfunc main() {}\nconst K = 1\nvar V = 2\n";
    assert_eq!(
        listed("Go", text),
        [
            "S:Struct",
            " A:Field",
            "I:Interface",
            "N:Class",
            "M:Method",
            "main:Function",
            "K:Constant",
            "V:Variable"
        ]
    );
}

#[test]
fn javascript_outline_lists_classes_functions_and_constants() {
    let text = "class A { m() {} f = 1 }\nfunction g() {}\nconst h = () => 1;\nexport const K = 2;\nvar v = 3;\n";
    assert_eq!(
        listed("JavaScript", text),
        [
            "A:Class",
            " m:Method",
            " f:Field",
            "g:Function",
            "h:Function",
            "K:Constant",
            "v:Variable"
        ]
    );
}

#[test]
fn typescript_outline_lists_types_as_well() {
    let text = "interface I { a: number; m(): void }\nenum E { A }\ntype T = string;\nclass C { x = 1; m() {} }\nnamespace N { export function f() {} }\nfunction g() {}\n";
    let items = listed("TypeScript", text);
    for expected in [
        "I:Interface",
        " a:Property",
        " m:Method",
        "E:Enum",
        "T:Struct",
        "C:Class",
        " x:Field",
        " m:Method",
        "N:Namespace",
        "g:Function",
    ] {
        assert!(
            items.iter().any(|item| item == expected),
            "{expected} in {items:?}"
        );
    }
    assert_eq!(
        listed("TSX", "function A() { return <b/>; }\n"),
        ["A:Function"]
    );
}

#[test]
fn java_outline_lists_types_and_members() {
    let text = "class A { int x; A() {} void m() {} enum E { P } interface I {} }\n";
    assert_eq!(
        listed("Java", text),
        [
            "A:Class",
            " x:Field",
            " A:Constructor",
            " m:Method",
            " E:Enum",
            "  P:EnumMember",
            " I:Interface"
        ]
    );
}

#[test]
fn kotlin_outline_lists_types_and_members() {
    let text = "class A { val x = 1\n fun m() {} }\nobject O\nfun f() {}\nval top = 1\n";
    assert_eq!(
        listed("Kotlin", text),
        [
            "A:Class",
            " x:Property",
            " m:Method",
            "O:Class",
            "f:Function",
            "top:Variable"
        ]
    );
}

#[test]
fn c_and_cpp_outlines_list_functions_and_types() {
    let c = "#define N 1\nstruct S { int a; };\nenum E { A };\ntypedef int T;\nint main(void) { return 0; }\nchar *p(void) { return 0; }\n";
    assert_eq!(
        listed("C", c),
        [
            "N:Constant",
            "S:Struct",
            " a:Field",
            "E:Enum",
            " A:EnumMember",
            "T:Struct",
            "main:Function",
            "p:Function"
        ]
    );
    let cpp =
        "namespace n { class A { public: void m() {} int x; }; }\nvoid A::q() {}\nint main() {}\n";
    let items = listed("C++", cpp);
    for expected in [
        "n:Namespace",
        " A:Class",
        "  m:Method",
        "  x:Field",
        "A::q:Method",
        "main:Function",
    ] {
        assert!(
            items.iter().any(|item| item == expected),
            "{expected} in {items:?}"
        );
    }
}

#[test]
fn lua_bash_and_make_outlines_list_functions_and_targets() {
    assert_eq!(
        listed(
            "Lua",
            "function a() end\nlocal function b() end\nfunction M.c() end\n"
        ),
        ["a:Function", "b:Function", "M.c:Function"]
    );
    assert_eq!(listed("Luau", "local function b() end\n"), ["b:Function"]);
    assert_eq!(
        listed("Bash", "f() { :; }\nfunction g { :; }\n"),
        ["f:Function", "g:Function"]
    );
    assert_eq!(
        listed("Makefile", "CC = gcc\nall: build\n\techo\nbuild:\n\techo\n"),
        ["CC:Variable", "all:Function", "build:Function"]
    );
}

#[test]
fn toml_ini_and_markdown_outlines_list_the_sections() {
    assert_eq!(
        listed("TOML", "a = 1\n[b]\nc = 1\n[b.d]\n[[e]]\n"),
        ["b:Module", "b.d:Module", "e:Module"]
    );
    assert_eq!(
        listed("INI", "[one]\na=1\n[two]\nb=2\n"),
        ["one:Namespace", "two:Namespace"]
    );
    assert_eq!(
        listed(
            "Markdown",
            "# Title\n\ntext\n\n## Part\n\n### Detail\n\n## Next\n\nSetext\n======\n"
        ),
        [
            "Title:Module",
            " Part:Module",
            "  Detail:Module",
            " Next:Module",
            "  Setext:Module"
        ]
    );
}

#[test]
fn the_tests_of_languages_read_by_their_lines_are_found_with_a_grammar_too() {
    let runnables = |name: &str, text: &str| {
        let (rope, syntax) = parse(name, text);
        syntax
            .runnables(&rope)
            .into_iter()
            .map(|item| item.path.join("::"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        runnables(
            "C#",
            "public class MathTests\n{\n    [Fact]\n    public void Adds() {}\n}\n"
        ),
        ["MathTests::Adds"]
    );
    assert_eq!(
        runnables(
            "Ruby",
            "class MathTest < Minitest::Test\n  def test_adds\n  end\nend\n"
        ),
        ["MathTest::test_adds"]
    );
    assert_eq!(
        runnables(
            "Dart",
            "void main() {\n  group('math', () {\n    test('adds', () {});\n  });\n}\n"
        ),
        ["math::adds"]
    );
}

#[test]
fn a_file_of_very_many_sections_has_its_outline_in_one_pass() {
    // Every item looked through those before it for one of the same scope.
    let sections = 60_000;
    let found = outline("TOML", &"[a]\n".repeat(sections));
    assert_eq!(found.len(), sections);
}

#[test]
fn a_deeply_nested_file_has_its_folds_found_in_one_pass() {
    // The parent of each node was looked for from the root of the tree.
    let depth = 30_000;
    let text = format!("{}1{}", "[\n".repeat(depth), "\n]".repeat(depth));
    let (rope, syntax) = parse("JSON", &text);
    assert_ne!(syntax.fold_ranges(&rope).len(), 0);
}
