//! The stylesheet languages and HTML: how they are colored, commented, folded, outlined and
//! indented without a language server.

use std::sync::{Arc, atomic::AtomicBool};

use ropey::Rope;
use vireo_language::{
    CommentSyntax, FoldKind, Highlight, Language, LanguageRegistry, OutlineKind, Syntax, tag_at,
};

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

/// Every highlighted piece of `text` with its class.
fn colored(name: &str, text: &str) -> Vec<(String, Highlight)> {
    let (rope, syntax) = parse(name, text);
    syntax
        .highlights(&rope, 0..text.len())
        .into_iter()
        .map(|span| (text[span.range].to_owned(), span.highlight))
        .collect()
}

#[track_caller]
fn assert_colored(found: &[(String, Highlight)], piece: &str, highlight: Highlight) {
    assert!(
        found
            .iter()
            .any(|(text, class)| text == piece && *class == highlight),
        "{piece:?} is not {highlight:?} in {found:?}"
    );
}

#[track_caller]
fn assert_not_colored(found: &[(String, Highlight)], piece: &str, highlight: Highlight) {
    assert!(
        !found
            .iter()
            .any(|(text, class)| text == piece && *class == highlight),
        "{piece:?} is {highlight:?} in {found:?}"
    );
}

/// Whether the grammar of `name` reads all of `text`, with no error in the tree.
#[track_caller]
fn assert_reads(name: &str, text: &str) {
    let grammar: tree_sitter::Language = match name {
        "SCSS" => tree_sitter_scss::LANGUAGE.into(),
        "Less" => tree_sitter_less::LANGUAGE.into(),
        "Sass" => tree_sitter_sass::LANGUAGE.into(),
        other => panic!("no grammar for {other}"),
    };
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&grammar).expect("grammar");
    let tree = parser.parse(text, None).expect("a tree");
    assert!(
        !tree.root_node().has_error(),
        "{name} does not read {text:?}: {}",
        tree.root_node().to_sexp()
    );
}

// ---- the files and their languages ----

#[test]
fn each_stylesheet_extension_has_its_own_language() {
    let registry = LanguageRegistry::new();
    for (file, name) in [
        ("site.css", "CSS"),
        ("site.scss", "SCSS"),
        ("site.sass", "Sass"),
        ("site.less", "Less"),
        ("index.html", "HTML"),
        ("index.htm", "HTML"),
        ("SITE.SCSS", "SCSS"),
    ] {
        let found = registry.for_path(std::path::Path::new(file), None);
        assert_eq!(found.map(|l| l.name().to_owned()).as_deref(), Some(name));
    }
}

// ---- comments ----

#[test]
fn comment_tokens_follow_what_each_language_allows() {
    let comments = |name: &str| {
        let language = language(name);
        (
            language.line_comment().map(str::to_owned),
            language
                .block_comment()
                .map(|(open, close)| (open.to_owned(), close.to_owned())),
        )
    };
    let block = Some(("/*".to_owned(), "*/".to_owned()));
    // `//` starts no comment in CSS.
    assert_eq!(comments("CSS"), (None, block.clone()));
    for name in ["SCSS", "Sass", "Less"] {
        assert_eq!(
            comments(name),
            (Some("// ".to_owned()), block.clone()),
            "{name}"
        );
    }
    assert_eq!(
        comments("HTML"),
        (None, Some(("<!-- ".to_owned(), " -->".to_owned())))
    );
}

#[test]
fn comment_tags_are_found_in_every_style_language() {
    let tags = ["TODO", "FIXME"];
    for name in ["SCSS", "Less", "Sass"] {
        let language = language(name);
        let syntax = CommentSyntax::of(&language);
        let found = tag_at("// TODO: tidy up", &syntax, &tags);
        assert_eq!(found.map(|tagged| tagged.tag), Some(0), "{name}");
    }
    let css = language("CSS");
    let syntax = CommentSyntax::of(&css);
    assert!(tag_at("/* FIXME: later */", &syntax, &tags).is_some());
}

#[test]
fn comments_get_the_comment_color() {
    let scss = colored("SCSS", "// line\n/* block */\na { b: c } // end\n");
    assert_colored(&scss, "// line", Highlight::Comment);
    assert_colored(&scss, "/* block */", Highlight::Comment);
    assert_colored(&scss, "// end", Highlight::Comment);
    let less = colored("Less", "// line\n/* block */\n");
    assert_colored(&less, "// line", Highlight::Comment);
    assert_colored(&less, "/* block */", Highlight::Comment);
    let indented = colored("Sass", "// line\n.a\n  /* block */\n  b: c\n");
    assert_colored(&indented, "// line", Highlight::Comment);
    assert_colored(&indented, "/* block */", Highlight::Comment);
    let css = colored("CSS", "/* block */\na { b: c }\n");
    assert_colored(&css, "/* block */", Highlight::Comment);
    let html = colored("HTML", "<!-- note --><p>hi</p>\n");
    assert_colored(&html, "<!-- note -->", Highlight::Comment);
}

// ---- CSS ----

#[test]
fn css_numbers_take_the_color_of_their_unit() {
    let found = colored(
        "CSS",
        ".card {\n  margin: 0 auto 2.5rem;\n  width: calc(100% - 15px);\n}\n",
    );
    assert_colored(&found, "2.5rem", Highlight::Number);
    assert_colored(&found, "15px", Highlight::Number);
    assert_colored(&found, "100%", Highlight::Number);
    assert_colored(&found, "0", Highlight::Number);
    assert_not_colored(&found, "rem", Highlight::Type);
}

#[test]
fn css_selectors_properties_and_values_are_told_apart() {
    let found = colored(
        "CSS",
        "a.btn#main:hover::after { color: #3498db; background: url(a.png) no-repeat; \
         font-family: \"Inter\", sans-serif !important; }\n",
    );
    assert_colored(&found, "a", Highlight::Tag);
    assert_colored(&found, ".btn", Highlight::Type);
    assert_colored(&found, "#main", Highlight::Constant);
    assert_colored(&found, "hover", Highlight::Attribute);
    assert_colored(&found, "after", Highlight::Attribute);
    assert_colored(&found, "color", Highlight::Property);
    assert_colored(&found, "#3498db", Highlight::Constant);
    assert_colored(&found, "url", Highlight::Function);
    assert_colored(&found, "a.png", Highlight::String);
    assert_colored(&found, "\"Inter\"", Highlight::String);
    assert_colored(&found, "!important", Highlight::Keyword);
}

#[test]
fn css_at_rules_are_keywords_and_custom_properties_variables() {
    let found = colored(
        "CSS",
        ":root { --gap: 4px; }\n@media (min-width: 40em) and (hover: hover) { a { margin: var(--gap); } }\n\
         @font-face { font-family: X; }\n@layer base;\n",
    );
    assert_colored(&found, "@media", Highlight::Keyword);
    assert_colored(&found, "@font-face", Highlight::Keyword);
    assert_colored(&found, "@layer", Highlight::Keyword);
    assert_colored(&found, "and", Highlight::Keyword);
    assert_colored(&found, "--gap", Highlight::Variable);
    assert_colored(&found, "min-width", Highlight::Property);
    assert_colored(&found, "40em", Highlight::Number);
    assert_colored(&found, "var", Highlight::Function);
}

// ---- SCSS ----

const SCSS: &str = "\
@use \"sass:math\";
$primary: #3498db !default;
$gap: 2.5rem;
$sizes: (small: 12px, large: 20px);
%box { padding: 0; }
@mixin respond($bp, $min: null) {
  @media (min-width: map-get($sizes, $bp)) { @content; }
}
@function double($n) { @return $n * 2; }
.card {
  --accent: #{$primary};
  color: darken($primary, 10%);
  padding: math.div($gap, 2) calc(100% - #{$gap});
  &:hover, &.is-active { color: red !important; }
  &__title { font-size: 1.25em; }
  @include respond(medium) { margin: -$gap auto; }
  @extend %box;
  @if $a == 1 { a: b } @else if $a != 2 { c: d } @else { e: f }
  @each $name, $glyph in $icons { .icon-#{$name}:before { content: $glyph; } }
  // a line comment
}
";

#[test]
fn scss_is_read_in_full() {
    assert_reads("SCSS", SCSS);
    // What the CSS grammar read wrong before.
    for text in [
        "@use 'theme' as t;\n",
        "@use \"x\" with ($a: 1);\n",
        "@forward \"src/list\" hide list-reset;\n",
        "$a: 1 !default;\n",
        "$map: (a: 1, b: 2);\n",
        "a { @at-root .b { c: d } }\n",
        "a { margin: -$g auto; }\n",
        "@container (min-width: 400px) { a { b: c } }\n",
    ] {
        assert_reads("SCSS", text);
    }
}

#[test]
fn scss_variables_mixins_and_control_flow_have_their_colors() {
    let found = colored("SCSS", SCSS);
    assert_colored(&found, "$primary", Highlight::Variable);
    assert_colored(&found, "$gap", Highlight::Variable);
    assert_colored(&found, "!default", Highlight::Keyword);
    assert_colored(&found, "@use", Highlight::Keyword);
    assert_colored(&found, "@mixin", Highlight::Keyword);
    assert_colored(&found, "@include", Highlight::Keyword);
    assert_colored(&found, "@function", Highlight::Keyword);
    assert_colored(&found, "@return", Highlight::Keyword);
    assert_colored(&found, "@extend", Highlight::Keyword);
    assert_colored(&found, "@if", Highlight::Keyword);
    assert_colored(&found, "@else", Highlight::Keyword);
    assert_colored(&found, "@each", Highlight::Keyword);
    assert_colored(&found, "in", Highlight::Keyword);
    assert_colored(&found, "respond", Highlight::Function);
    assert_colored(&found, "double", Highlight::Function);
    assert_colored(&found, "darken", Highlight::Function);
    assert_colored(&found, "math.div", Highlight::Function);
    assert_colored(&found, "%box", Highlight::Type);
    assert_colored(&found, "&", Highlight::Operator);
    assert_colored(&found, "// a line comment", Highlight::Comment);
}

#[test]
fn scss_units_interpolation_and_flags_are_colored() {
    let found = colored("SCSS", SCSS);
    assert_colored(&found, "2.5rem", Highlight::Number);
    assert_colored(&found, "1.25em", Highlight::Number);
    assert_colored(&found, "10%", Highlight::Number);
    assert_colored(&found, "12px", Highlight::Number);
    assert_colored(&found, "#3498db", Highlight::Constant);
    assert_colored(&found, "!important", Highlight::Keyword);
    assert_colored(&found, "--accent", Highlight::Variable);
    assert_colored(&found, "small", Highlight::Property);
    assert_colored(&found, "color", Highlight::Property);
}

// ---- Less ----

const LESS: &str = "\
@import (reference) \"foo\";
@textColor: #333;
@gap: 2.5rem;
@min768: ~\"(min-width: 768px)\";
// a line comment
.bordered(@width: 2px; @style: solid) { border: @width @style black; }
.mixin(@a) when (lightness(@a) >= 50%) { background-color: black; }
#ns { .m() { c: d } }
.box {
  color: @textColor;
  width: ~\"calc(100% - @{gap})\";
  margin: -@gap 15px 0 0;
  .bordered(4px; dashed);
  #ns > .m();
  &:extend(.foo all);
  &:hover { color: darken(@textColor, 10%); }
  @media @min768 { float: left; }
  .inner when (@mode = dark) { a: b }
  @{selector}-class { x: y !important; }
  @detached: { background: red; };
}
";

#[test]
fn less_is_read_in_full() {
    assert_reads("Less", LESS);
    for text in [
        ".b(@w: 2px; @s: solid) { c: d }\n",
        ".m(@a) when (default()) { c: @a }\n",
        ".a { .m() { c: d } }\n",
        ".a { margin: -@g 15px 0 0; }\n",
        "@selector: ~\".my\";\n",
        "@media @phone { a { b: c } }\n",
        ".a { .box-shadow(0 1px 2px rgba(0,0,0,.05), inset 0 0 1px #fff); }\n",
        ".guard when (iscolor(@c)) { a: b }\n",
    ] {
        assert_reads("Less", text);
    }
}

#[test]
fn less_variables_mixins_and_guards_have_their_colors() {
    let found = colored("Less", LESS);
    assert_colored(&found, "@textColor", Highlight::Variable);
    assert_colored(&found, "@gap", Highlight::Variable);
    assert_colored(&found, "@width", Highlight::Variable);
    assert_colored(&found, "@min768", Highlight::Variable);
    assert_colored(&found, "2.5rem", Highlight::Number);
    assert_colored(&found, "15px", Highlight::Number);
    assert_colored(&found, "50%", Highlight::Number);
    assert_colored(&found, "#333", Highlight::Constant);
    assert_colored(&found, "// a line comment", Highlight::Comment);
    assert_colored(&found, "\"(min-width: 768px)\"", Highlight::String);
    assert_colored(&found, "~", Highlight::Operator);
    assert_colored(&found, "when", Highlight::Keyword);
    assert_colored(&found, ".bordered", Highlight::Function);
    assert_colored(&found, ".mixin", Highlight::Function);
    assert_colored(&found, ".m", Highlight::Function);
    assert_colored(&found, ":extend", Highlight::Keyword);
    assert_colored(&found, "!important", Highlight::Keyword);
    assert_colored(&found, "darken", Highlight::Function);
    assert_colored(&found, "color", Highlight::Property);
    assert_colored(&found, "@media", Highlight::Keyword);
}

// ---- Sass ----

const SASS: &str = "\
@use \"sass:math\"
$primary: #3498db !default
$gap: 2.5rem

=respond($bp)
  @media (min-width: 768px)
    @content

@function double($n)
  @return $n * 2

// a line comment
.card
  color: darken($primary, 10%)
  font: 12px/1.5 \"Helvetica Neue\", sans-serif
  &:hover, &.is-active
    color: red !important
  +respond(medium)
    padding: 0
  @extend %box
  @if $a == 1
    a: b
  @else
    c: d
";

#[test]
fn sass_is_read_in_full() {
    assert_reads("Sass", SASS);
}

#[test]
fn sass_variables_mixins_and_units_have_their_colors() {
    let found = colored("Sass", SASS);
    assert_colored(&found, "$primary", Highlight::Variable);
    assert_colored(&found, "!default", Highlight::Keyword);
    assert_colored(&found, "2.5rem", Highlight::Number);
    assert_colored(&found, "10%", Highlight::Number);
    assert_colored(&found, "#3498db", Highlight::Constant);
    assert_colored(&found, "=", Highlight::Keyword);
    assert_colored(&found, "+", Highlight::Keyword);
    assert_colored(&found, "respond", Highlight::Function);
    assert_colored(&found, "double", Highlight::Function);
    assert_colored(&found, "@extend", Highlight::Keyword);
    assert_colored(&found, "@if", Highlight::Keyword);
    assert_colored(&found, "@else", Highlight::Keyword);
    assert_colored(&found, ".card", Highlight::Type);
    assert_colored(&found, "color", Highlight::Property);
    assert_colored(&found, "%box", Highlight::Type);
    assert_colored(&found, "// a line comment", Highlight::Comment);
    assert_colored(&found, "!important", Highlight::Keyword);
}

// ---- HTML ----

#[test]
fn html_tags_attributes_and_text_are_colored() {
    let found = colored(
        "HTML",
        "<!DOCTYPE html>\n<a href=\"/x\" class=\"btn\" hidden>Go &amp; see</a>\n",
    );
    assert_colored(&found, "a", Highlight::Tag);
    assert_colored(&found, "href", Highlight::Attribute);
    assert_colored(&found, "hidden", Highlight::Attribute);
    assert_colored(&found, "\"/x\"", Highlight::String);
    assert_colored(&found, "&amp;", Highlight::StringEscape);
}

#[test]
fn a_style_element_is_colored_as_css() {
    let found = colored(
        "HTML",
        "<style>\n  .a { margin: 2.5rem; color: #fff; }\n</style>\n",
    );
    assert_colored(&found, ".a", Highlight::Type);
    assert_colored(&found, "margin", Highlight::Property);
    assert_colored(&found, "2.5rem", Highlight::Number);
}

#[test]
fn the_styles_of_vue_and_svelte_components_are_read_as_the_language_they_name() {
    for (name, open) in [
        (
            "Vue",
            "<template><p>x</p></template>
",
        ),
        (
            "Svelte",
            "<p>x</p>
",
        ),
    ] {
        let braced = colored(
            name,
            &format!(
                "{open}<style lang=\"scss\">
  $gap: 2rem;
  .a {{ margin: $gap; }}
</style>
"
            ),
        );
        assert_colored(&braced, "$gap", Highlight::Variable);
        assert_colored(&braced, "2rem", Highlight::Number);

        let less = colored(
            name,
            &format!(
                "{open}<style lang=\"less\">
  @gap: 2rem;
  .a {{ margin: @gap; }}
</style>
"
            ),
        );
        assert_colored(&less, "@gap", Highlight::Variable);

        let indented = colored(
            name,
            &format!(
                "{open}<style lang=\"sass\">
$gap: 2rem
.a
  margin: $gap
</style>
"
            ),
        );
        assert_colored(&indented, "$gap", Highlight::Variable);

        let css = colored(
            name,
            &format!(
                "{open}<style>
  .a {{ margin: 2rem; }}
</style>
"
            ),
        );
        assert_colored(&css, "margin", Highlight::Property);
    }
}

// ---- how they are typed ----

#[test]
fn names_hold_hyphens_and_the_signs_of_variables() {
    let words = |name: &str| language(name).typing().expect("typing").word_chars.clone();
    assert_eq!(words("CSS"), ['-']);
    assert!(words("SCSS").contains(&'$'));
    assert!(words("Less").contains(&'@'));
    assert!(words("HTML").contains(&'-'));
    // A line that ends with a colon opens no block.
    let css = language("CSS");
    let typing = css.typing().expect("typing");
    assert_eq!(typing.indent_after.len(), 0);
}

// ---- folds ----

fn folds(name: &str, text: &str) -> Vec<(usize, usize, FoldKind)> {
    let (rope, syntax) = parse(name, text);
    syntax
        .fold_ranges(&rope)
        .into_iter()
        .map(|range| (range.start, range.end, range.kind))
        .collect()
}

#[test]
fn rules_and_at_rules_fold_from_their_first_line() {
    let css = "a {\n  b: c;\n}\n\n@media print {\n  a {\n    d: e;\n  }\n}\n";
    assert_eq!(
        folds("CSS", css),
        [
            (0, 2, FoldKind::Other),
            (4, 8, FoldKind::Other),
            (5, 7, FoldKind::Other)
        ]
    );
    let scss = ".a {\n  &:hover {\n    b: c;\n  }\n}\n";
    assert_eq!(
        folds("SCSS", scss),
        [(0, 4, FoldKind::Other), (1, 3, FoldKind::Other)]
    );
    let less = ".m() {\n  a: b;\n}\n.a {\n  .m();\n}\n";
    assert_eq!(
        folds("Less", less),
        [(0, 2, FoldKind::Other), (3, 5, FoldKind::Other)]
    );
}

#[test]
fn indented_rules_fold_by_their_indentation() {
    let sass = ".a\n  b: c\n  &:hover\n    d: e\n.f\n  g: h\n";
    assert_eq!(
        folds("Sass", sass),
        [
            (0, 3, FoldKind::Other),
            (2, 3, FoldKind::Other),
            (4, 5, FoldKind::Other)
        ]
    );
}

#[test]
fn comments_fold_in_every_style_language() {
    let text = "/* one\n   two */\na { b: c }\n";
    for name in ["CSS", "SCSS", "Less"] {
        assert_eq!(folds(name, text), [(0, 1, FoldKind::Comment)], "{name}");
    }
}

#[test]
fn html_elements_fold_from_their_opening_line() {
    let html =
        "<div\n  class=\"a\"\n  id=\"b\">\n  <p>x</p>\n  <ul>\n    <li>1</li>\n  </ul>\n</div>\n";
    assert_eq!(
        folds("HTML", html),
        [(0, 7, FoldKind::Other), (4, 6, FoldKind::Other)]
    );
    let page = "<!-- one\n  two -->\n<script>\n  let a = 1;\n</script>\n";
    assert_eq!(
        folds("HTML", page),
        [(0, 1, FoldKind::Comment), (2, 4, FoldKind::Other)]
    );
}

// ---- outline ----

fn outline(name: &str, text: &str) -> Vec<(String, OutlineKind, usize)> {
    let (rope, syntax) = parse(name, text);
    syntax
        .outline(&rope)
        .into_iter()
        .map(|item| (item.name, item.kind, item.depth))
        .collect()
}

fn item(name: &str, kind: OutlineKind, depth: usize) -> (String, OutlineKind, usize) {
    (name.to_owned(), kind, depth)
}

#[test]
fn a_stylesheet_is_outlined_by_its_rules() {
    let css = "a, b > c {\n  d: e;\n}\n@media (min-width: 40em) {\n  .x:hover {\n    f: g;\n  }\n}\n\
               @keyframes spin {\n  from { h: i }\n}\n";
    assert_eq!(
        outline("CSS", css),
        [
            item("a, b > c", OutlineKind::Class, 0),
            item("@media (min-width: 40em)", OutlineKind::Namespace, 0),
            item(".x:hover", OutlineKind::Class, 1),
            item("spin", OutlineKind::Function, 0),
        ]
    );
}

#[test]
fn scss_outlines_rules_mixins_functions_and_variables() {
    let scss = "$gap: 2px;\n@mixin respond($bp) {\n  a { b: c }\n}\n@function double($n) { @return $n; }\n\
                .card {\n  &:hover { d: e }\n}\n";
    assert_eq!(
        outline("SCSS", scss),
        [
            item("$gap", OutlineKind::Variable, 0),
            item("respond", OutlineKind::Method, 0),
            item("a", OutlineKind::Class, 1),
            item("double", OutlineKind::Function, 0),
            item(".card", OutlineKind::Class, 0),
            item("&:hover", OutlineKind::Class, 1),
        ]
    );
}

#[test]
fn less_outlines_rules_mixins_and_variables() {
    let less = "@gap: 2px;\n.bordered(@w: 2px; @s: solid) {\n  a: b;\n}\n.box {\n  .inner { c: d }\n}\n\
                @detached: { e: f };\n";
    assert_eq!(
        outline("Less", less),
        [
            item("@gap", OutlineKind::Variable, 0),
            item(".bordered(@w: 2px; @s: solid)", OutlineKind::Method, 0),
            item(".box", OutlineKind::Class, 0),
            item(".inner", OutlineKind::Class, 1),
            item("@detached", OutlineKind::Variable, 0),
        ]
    );
}

#[test]
fn sass_outlines_rules_mixins_and_variables() {
    let sass = "$gap: 2px\n=respond($bp)\n  a\n    b: c\n.card\n  &:hover\n    d: e\n";
    assert_eq!(
        outline("Sass", sass),
        [
            item("$gap", OutlineKind::Variable, 0),
            item("respond", OutlineKind::Method, 0),
            item("a", OutlineKind::Class, 1),
            item(".card", OutlineKind::Class, 0),
            item("&:hover", OutlineKind::Class, 1),
        ]
    );
}

#[test]
fn html_outlines_its_landmarks_scripts_styles_and_headings() {
    let html = "<html>\n<head>\n<style>a { b: c }</style>\n</head>\n<body>\n<nav>\n<a href=\"/\">Home</a>\n</nav>\n\
                <main>\n<h1>Big title</h1>\n<p>text</p>\n</main>\n<script>let a;</script>\n</body>\n</html>\n";
    assert_eq!(
        outline("HTML", html),
        [
            item("html", OutlineKind::Module, 0),
            item("head", OutlineKind::Module, 1),
            item("style", OutlineKind::Module, 2),
            item("body", OutlineKind::Module, 1),
            item("nav", OutlineKind::Module, 2),
            item("main", OutlineKind::Module, 2),
            item("Big title", OutlineKind::String, 3),
            item("script", OutlineKind::Module, 2),
        ]
    );
}

// ---- indentation ----

fn indent_after(name: &str, text: &str, offset: usize) -> Option<usize> {
    let (rope, syntax) = parse(name, text);
    syntax.indent_column(&rope, offset, 2)
}

#[test]
fn a_new_line_in_an_indented_rule_goes_one_level_deeper() {
    let sass = ".card\n  color: red\n";
    // At the end of the selector, and after a declaration.
    assert_eq!(indent_after("Sass", sass, ".card".len()), Some(2));
    assert_eq!(indent_after("Sass", sass, sass.len() - 1), Some(2));
    let nested = ".card\n  &:hover\n    color: red\n";
    assert_eq!(
        indent_after("Sass", nested, ".card\n  &:hover".len()),
        Some(4)
    );
}

#[test]
fn a_new_line_in_an_html_element_goes_one_level_deeper() {
    let html = "<div>\n  <p>x</p>\n</div>\n";
    assert_eq!(indent_after("HTML", html, "<div>".len()), Some(2));
    // A void element holds nothing.
    let void = "<div>\n  <br>\n</div>\n";
    assert_eq!(indent_after("HTML", void, "<div>\n  <br>".len()), Some(2));
}
