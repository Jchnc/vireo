//! Tests of the completion of stylesheets and markup. Each case is a text with `|` where the
//! cursor is.

use super::{Dialect, Kind, Suggestion, complete};

fn run(dialect: Dialect, source: &str, trigger: Option<char>) -> (String, Vec<Suggestion>) {
    let offset = source.find('|').expect("a cursor in the case");
    let text = source.replacen('|', "", 1);
    let found = complete(dialect, &text, offset, trigger);
    (text, found)
}

/// What a place that offers nothing answers.
const NONE: [&str; 0] = [];

fn labels(found: &[Suggestion]) -> Vec<&str> {
    found
        .iter()
        .map(|suggestion| suggestion.label.as_str())
        .collect()
}

fn get<'a>(found: &'a [Suggestion], label: &str) -> &'a Suggestion {
    found
        .iter()
        .find(|suggestion| suggestion.label == label)
        .unwrap_or_else(|| panic!("`{label}` is not among {:?}", labels(found)))
}

/// The text with `label` taken: what the editor would end with.
fn taking(dialect: Dialect, source: &str, label: &str) -> String {
    let (text, found) = run(dialect, source, None);
    let suggestion = get(&found, label);
    let inserted = suggestion.insert.as_deref().unwrap_or(&suggestion.label);
    let mut result = text.clone();
    result.replace_range(suggestion.replace.clone(), inserted);
    result
}

fn css(source: &str) -> Vec<Suggestion> {
    run(Dialect::Css, source, None).1
}

fn scss(source: &str) -> Vec<Suggestion> {
    run(Dialect::Scss, source, None).1
}

fn less(source: &str) -> Vec<Suggestion> {
    run(Dialect::Less, source, None).1
}

fn sass(source: &str) -> Vec<Suggestion> {
    run(Dialect::Sass, source, None).1
}

fn html(source: &str) -> Vec<Suggestion> {
    run(Dialect::Html, source, None).1
}

fn has(found: &[Suggestion], label: &str) -> bool {
    found.iter().any(|suggestion| suggestion.label == label)
}

// ---- stylesheets: names ----

#[test]
fn a_block_offers_the_names_of_properties() {
    let found = css("a { col| }");
    assert!(has(&found, "color"));
    assert!(has(&found, "column-count"));
    assert_eq!(get(&found, "color").kind, Kind::Property);
    assert!(!has(&found, "div"), "a block holds declarations");
}

#[test]
fn a_property_is_written_with_its_colon_and_a_place_for_the_value() {
    assert_eq!(
        taking(Dialect::Css, "a { disp| }", "display"),
        "a { display: $1; }"
    );
    // Already followed by a colon: the name alone.
    assert_eq!(
        taking(Dialect::Css, "a { disp|: block; }", "display"),
        "a { display: block; }"
    );
}

#[test]
fn the_top_of_a_stylesheet_offers_selectors_not_properties() {
    let found = css("di|");
    assert!(has(&found, "div"));
    assert!(!has(&found, "display"));
    assert!(has(&css("@me|"), "@media"));
}

#[test]
fn a_block_of_media_rules_holds_rules() {
    let found = css("@media print { di| }");
    assert!(has(&found, "div"));
    assert!(!has(&found, "display"));
}

#[test]
fn a_rule_inside_a_media_block_holds_declarations() {
    assert!(has(&css("@media print { a { col| } }"), "color"));
}

#[test]
fn at_rules_depend_on_the_language() {
    assert!(has(&css("@|"), "@media"));
    assert!(!has(&css("@|"), "@mixin"));
    assert!(has(&scss("@|"), "@mixin"));
    assert!(has(&scss("a { @inc| }"), "@include"));
    assert!(has(&less("@pl|"), "@plugin"));
}

#[test]
fn pseudo_classes_and_pseudo_elements_follow_their_colons() {
    let found = css("a:ho|");
    assert!(has(&found, "hover"));
    assert_eq!(get(&found, "hover").kind, Kind::Selector);
    assert!(has(&css("a::be|"), "before"));
    assert!(!has(&css("a::be|"), "hover"));
    // A pseudo-class that takes a selector is written with its parentheses.
    assert_eq!(taking(Dialect::Css, "a:no|", "not"), "a:not($1)");
    // The same inside a block of a nested language.
    assert!(has(&scss("a { &:fo| }"), "focus"));
}

#[test]
fn nothing_is_offered_inside_comments_and_strings() {
    assert_eq!(labels(&css("/* col| */")), NONE);
    assert_eq!(labels(&css("a { content: \"fl| }")), NONE);
    assert_eq!(labels(&scss("// col|")), NONE);
    assert_eq!(labels(&css("a { background: url(fo|) }")), NONE);
}

#[test]
fn a_line_comment_is_a_comment_only_where_the_language_has_them() {
    // In CSS `//` starts nothing, so what follows is not a comment.
    assert!(has(&scss("a {\n  // note\n  col|\n}"), "color"));
}

// ---- stylesheets: values ----

#[test]
fn a_value_offers_the_words_of_its_property() {
    let found = css("a { display: | }");
    for word in ["flex", "grid", "none", "inline-block"] {
        assert!(has(&found, word), "{word}");
    }
    assert!(!has(&found, "bold"));
    assert!(has(&css("a { font-weight: | }"), "bold"));
    assert!(has(&css("a { display: | }"), "inherit"));
}

#[test]
fn colors_are_offered_where_a_property_takes_one() {
    let found = css("a { color: re| }");
    assert_eq!(get(&found, "red").kind, Kind::Color);
    assert!(has(&found, "rebeccapurple"));
    assert!(has(&found, "rgb"));
    assert!(!has(&css("a { display: | }"), "red"));
}

#[test]
fn a_function_is_written_with_its_parentheses() {
    assert_eq!(
        taking(Dialect::Css, "a { color: rg| }", "rgb"),
        "a { color: rgb($1) }"
    );
    assert_eq!(get(&css("a { width: ca| }"), "calc").kind, Kind::Function);
}

#[test]
fn a_number_is_followed_by_the_units_of_its_property() {
    let found = css("a { width: 10p| }");
    assert!(has(&found, "px"));
    assert!(has(&found, "pt"));
    assert!(!has(&found, "red"));
    let found = css("a { transition-duration: 2m| }");
    assert!(has(&found, "ms"));
    assert!(!has(&found, "px"));
    let found = css("a { transform: rotate(45d| ) }");
    assert!(has(&found, "deg"));
    assert_eq!(
        taking(Dialect::Css, "a { width: 10p| }", "px"),
        "a { width: 10px }"
    );
}

#[test]
fn a_digit_of_a_name_is_not_a_number() {
    assert!(!has(&css("h1|"), "px"));
    assert!(!has(&scss("a { width: $col2| }"), "px"));
}

#[test]
fn flags_follow_an_exclamation_mark() {
    let found = css("a { color: red !imp| }");
    assert!(has(&found, "!important"));
    assert!(!has(&found, "!default"));
    assert!(has(&scss("$a: 1 !de|"), "!default"));
}

#[test]
fn a_custom_property_offers_its_own_kind_of_values() {
    let found = css(":root { --brand: re| }");
    assert!(has(&found, "red"));
}

#[test]
fn a_selector_in_not_offers_tags() {
    assert!(has(&css("a:not(di|)"), "div"));
}

// ---- stylesheets: names of the document ----

#[test]
fn var_offers_the_custom_properties_of_the_document() {
    let found = css(":root { --brand: #3366ff; --gap: 4px; }\na { color: var(--| }");
    assert!(has(&found, "--brand"));
    assert_eq!(get(&found, "--brand").detail.as_deref(), Some("#3366ff"));
    assert!(has(&found, "--gap"));
    assert_eq!(
        taking(
            Dialect::Css,
            ":root { --brand: red; }\na { color: var(--br| }",
            "--brand"
        ),
        ":root { --brand: red; }\na { color: var(--brand }"
    );
}

#[test]
fn the_word_being_typed_does_not_offer_itself() {
    let found = css("a { color: var(--zz|) }");
    assert!(!has(&found, "--zz"));
}

#[test]
fn scss_offers_its_variables_after_the_sign() {
    let found = scss("$gap: 4px;\n$color-main: #333;\na { margin: $| }");
    assert!(has(&found, "$gap"));
    assert_eq!(get(&found, "$gap").detail.as_deref(), Some("4px"));
    assert!(has(&found, "$color-main"));
    // The sign is part of what is replaced, so that no second one is written.
    assert_eq!(
        taking(Dialect::Scss, "$gap: 4px;\na { margin: $ga| }", "$gap"),
        "$gap: 4px;\na { margin: $gap }"
    );
}

#[test]
fn scss_offers_its_mixins_after_include() {
    let source = "@mixin card($pad, $radius: 4px) { padding: $pad; }\n@mixin flat { margin: 0; }\na { @include ca| }";
    let found = scss(source);
    assert!(has(&found, "card"));
    assert_eq!(get(&found, "card").kind, Kind::Mixin);
    assert_eq!(
        get(&found, "card").detail.as_deref(),
        Some("($pad, $radius: 4px)")
    );
    assert_eq!(
        taking(Dialect::Scss, source, "card"),
        "@mixin card($pad, $radius: 4px) { padding: $pad; }
@mixin flat { margin: 0; }
a { @include card($1) }"
    );
    let found = scss("@mixin flat { margin: 0; }\na { @include | }");
    assert!(has(&found, "flat"));
    assert_eq!(
        taking(
            Dialect::Scss,
            "@mixin flat { margin: 0; }\na { @include fl| }",
            "flat"
        ),
        "@mixin flat { margin: 0; }\na { @include flat }"
    );
}

#[test]
fn scss_offers_the_placeholders_to_extend_and_its_own_functions() {
    let found = scss("%button { color: red; }\na { @extend %| }");
    assert!(has(&found, "%button"));
    let found = scss("@function double($n) { @return $n * 2; }\na { width: dou| }");
    assert_eq!(get(&found, "double").kind, Kind::Function);
    assert!(has(&scss("a { color: dar| }"), "darken"));
    assert!(has(&scss("a { width: math.| }"), "math.div"));
}

#[test]
fn less_offers_its_variables_and_mixins() {
    let found = less("@gap: 4px;\n@color: #333;\na { margin: @| }");
    assert!(has(&found, "@gap"));
    assert_eq!(get(&found, "@gap").detail.as_deref(), Some("4px"));
    assert!(!has(&found, "@media"));
    assert!(has(&less("@gap: 4px;\n@c: 1;\na { margin: @ga| }"), "@gap"));
    let found = less(".rounded(@radius: 4px) { border-radius: @radius; }\na { .ro| }");
    assert_eq!(get(&found, ".rounded").kind, Kind::Mixin);
    assert_eq!(
        taking(
            Dialect::Less,
            ".rounded(@r) { border-radius: @r; }\na { .ro| }",
            ".rounded"
        ),
        ".rounded(@r) { border-radius: @r; }\na { .rounded(); }"
    );
    assert!(has(&less("a { color: lig| }"), "lighten"));
}

#[test]
fn less_variables_can_be_set_with_a_value_anywhere() {
    let found = less("@c: re|");
    assert!(has(&found, "red"));
}

// ---- stylesheets: Sass, in the indented syntax ----

#[test]
fn sass_completes_by_indentation() {
    let found = sass("a\n  col|");
    assert!(has(&found, "color"));
    assert_eq!(
        taking(Dialect::Sass, "a\n  disp|", "display"),
        "a\n  display: "
    );
    // Not indented: a selector.
    let found = sass("di|");
    assert!(has(&found, "div"));
    assert!(!has(&found, "display"));
    let found = sass("a\n  display: fl|");
    assert!(has(&found, "flex"));
}

#[test]
fn sass_offers_its_variables_and_mixins() {
    let found = sass("$gap: 4px\n=card($pad)\n  padding: $pad\na\n  margin: $|");
    assert!(has(&found, "$gap"));
    let found = sass("=card($pad)\n  padding: $pad\na\n  +ca|");
    assert!(has(&found, "card"));
    let found = sass("=card($pad)\n  padding: $pad\na\n  @include ca|");
    assert!(has(&found, "card"));
}

// ---- media queries ----

#[test]
fn media_queries_offer_their_words_and_features() {
    let found = css("@media pr|");
    assert!(has(&found, "print"));
    assert!(has(&found, "and"));
    let found = css("@media (min-|");
    assert!(has(&found, "min-width"));
    let found = css("@media (prefers-color-scheme: |");
    assert!(has(&found, "dark"));
}

// ---- markup ----

#[test]
fn a_tag_name_follows_the_angle_bracket() {
    let found = html("<di|");
    assert!(has(&found, "div"));
    assert_eq!(get(&found, "div").kind, Kind::Tag);
    // The element is opened and closed in one go, with the cursor between.
    assert_eq!(taking(Dialect::Html, "<di|", "div"), "<div>$0</div>");
    // A void element has no end tag.
    assert_eq!(taking(Dialect::Html, "<b|", "br"), "<br>");
    // Whatever follows an existing `>` is left as it is.
    assert_eq!(taking(Dialect::Html, "<di|>", "div"), "<div>");
}

#[test]
fn attributes_follow_the_name_of_the_element() {
    let found = html("<a hr|");
    assert!(has(&found, "href"));
    assert_eq!(get(&found, "href").kind, Kind::Attribute);
    assert_eq!(taking(Dialect::Html, "<a hr|", "href"), "<a href=\"$1\"");
    // Global, ARIA and event attributes come after those of the element.
    assert!(has(&html("<a cl|"), "class"));
    assert!(has(&html("<a aria-la|"), "aria-label"));
    assert!(has(&html("<a onc|"), "onclick"));
    // A boolean attribute has no value.
    assert_eq!(
        taking(Dialect::Html, "<input dis|", "disabled"),
        "<input disabled"
    );
    assert!(!has(&html("<div hr|"), "href"));
}

#[test]
fn an_attribute_that_is_written_is_not_offered_again() {
    let found = html("<input type=\"text\" name=x ty|");
    assert!(!has(&found, "type"));
    assert!(!has(&found, "name"));
    assert!(has(&found, "value"));
    // Nor is one offered before an equals sign that is there.
    assert_eq!(
        taking(Dialect::Html, "<a hr|=\"x\">", "href"),
        "<a href=\"x\">"
    );
}

#[test]
fn attributes_after_a_complete_one_are_offered() {
    assert!(has(&html("<a href=\"x\" ta|"), "target"));
    assert!(has(&html("<a href=\"x\"\n   ta|"), "target"));
}

#[test]
fn enumerated_values_are_offered_inside_the_quotes() {
    assert!(has(&html("<input type=\"|"), "checkbox"));
    assert!(has(&html("<a target=\"_b|"), "_blank"));
    assert!(!has(&html("<a type=\"|"), "checkbox"));
    assert!(has(&html("<button type=\"|"), "submit"));
    assert!(has(&html("<a rel=\"noopener n|"), "noreferrer"));
    assert_eq!(
        taking(Dialect::Html, "<a rel=\"noopener n|\">", "noreferrer"),
        "<a rel=\"noopener noreferrer\">"
    );
    assert!(has(&html("<input type=ch|"), "checkbox"));
}

#[test]
fn class_values_are_the_classes_the_page_uses() {
    let page = "<style>.card { } .card-title { }</style>\n<p class=\"lead muted\"></p>\n<p class=\"|\"></p>";
    let found = html(page);
    for class in ["card", "card-title", "lead", "muted"] {
        assert!(has(&found, class), "{class}");
    }
    // What is being typed does not offer itself.
    let found = html("<p class=\"zzz\"></p>\n<p class=\"zz|\"></p>");
    assert!(has(&found, "zzz"));
    assert_eq!(found.len(), 1);
}

#[test]
fn id_references_offer_the_ids_of_the_page() {
    let found = html("<input id=\"email\"><label for=\"|\">");
    assert!(has(&found, "email"));
}

#[test]
fn an_end_tag_closes_the_nearest_open_element() {
    let found = html("<div><ul><li></|");
    assert_eq!(found[0].label, "</li>");
    let mut order: Vec<&Suggestion> = found.iter().collect();
    order.sort_by(|a, b| a.sort.cmp(&b.sort));
    assert_eq!(
        order.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
        ["</li>", "</ul>", "</div>"]
    );
    assert_eq!(
        taking(Dialect::Html, "<div><span>text</|", "</span>"),
        "<div><span>text</span>"
    );
    // The end of a tag that is already written is not written twice.
    assert_eq!(
        taking(Dialect::Html, "<div><span>text</|>", "</span>"),
        "<div><span>text</span>"
    );
}

#[test]
fn an_end_tag_skips_what_is_closed_and_void() {
    let found = html("<div><p>a</p><br><img src=x><span></span></|");
    assert_eq!(labels(&found), ["</div>"]);
    let found = html("<div><!-- <b> --><i>x</i></|");
    assert_eq!(labels(&found), ["</div>"]);
}

#[test]
fn the_end_tag_of_an_element_that_was_just_opened_is_offered() {
    let (text, found) = run(Dialect::Html, "<div class=\"a\">|", Some('>'));
    assert_eq!(labels(&found), ["</div>"]);
    assert_eq!(found[0].insert.as_deref(), Some("$0</div>"));
    assert!(found[0].snippet);
    assert_eq!(found[0].replace, text.len()..text.len());
    // Not when something closes it already.
    let (_, found) = run(Dialect::Html, "<div>|</div>", Some('>'));
    assert_eq!(labels(&found), NONE);
    // Not for an element that has no end tag, nor when `>` ends something else.
    assert_eq!(labels(&run(Dialect::Html, "<br>|", Some('>')).1), NONE);
    assert_eq!(labels(&run(Dialect::Html, "<p>a</p>|", Some('>')).1), NONE);
    assert_eq!(labels(&run(Dialect::Html, "<p>a >|", Some('>')).1), NONE);
}

#[test]
fn character_references_follow_an_ampersand() {
    let found = html("<p>fish &am|");
    assert!(has(&found, "&amp;"));
    assert_eq!(get(&found, "&copy;").detail.as_deref(), Some("©"));
    assert_eq!(taking(Dialect::Html, "<p>&co|", "&copy;"), "<p>&copy;");
    assert_eq!(labels(&html("<p>plain te|")), NONE);
}

#[test]
fn a_style_element_is_completed_as_css() {
    let found = html("<style>\n  a { col| }\n</style>");
    assert!(has(&found, "color"));
    assert_eq!(
        taking(Dialect::Html, "<style>\n  a { col| }\n</style>", "color"),
        "<style>\n  a { color: $1; }\n</style>"
    );
    // After the element ends, text is text again.
    assert_eq!(labels(&html("<style>a { }</style>\n<p>col|")), NONE);
    assert!(has(&html("<style>a { display: fl| }</style>"), "flex"));
}

#[test]
fn a_style_attribute_is_completed_as_declarations() {
    assert!(has(&html("<div style=\"col|\">"), "color"));
    assert!(has(&html("<div style=\"color: red; disp|\">"), "display"));
    assert!(has(&html("<div style=\"display: fl|\">"), "flex"));
    assert_eq!(
        taking(Dialect::Html, "<div style=\"disp|\">", "display"),
        "<div style=\"display: $1;\">"
    );
}

#[test]
fn nothing_is_offered_in_scripts_comments_and_declarations() {
    assert_eq!(labels(&html("<script>\n  const a = |\n</script>")), NONE);
    assert_eq!(labels(&html("<!-- <di| -->")), NONE);
    assert_eq!(labels(&html("<!DOCTYPE ht|")), NONE);
    assert_eq!(labels(&html("<div onclick=\"al|\">")), NONE);
}

#[test]
fn text_after_a_script_is_text_again() {
    let found = html("<script>if (a < b) {}</script><di|");
    assert!(has(&found, "div"));
}

#[test]
fn every_suggestion_replaces_a_range_that_ends_at_the_cursor() {
    let cases = [
        (Dialect::Css, "a { col| }"),
        (Dialect::Css, "a { color: re| }"),
        (Dialect::Css, "a { width: 10p| }"),
        (Dialect::Css, "a:ho|"),
        (Dialect::Css, "@me|"),
        (Dialect::Scss, "$a: 1;\nb { c: $| }"),
        (Dialect::Less, "@a: 1;\nb { c: @a| }"),
        (Dialect::Sass, "a\n  col|"),
        (Dialect::Html, "<di|"),
        (Dialect::Html, "<a hr|"),
        (Dialect::Html, "<a target=\"_b|"),
        (Dialect::Html, "<div></|"),
        (Dialect::Html, "<p>&am|"),
        (Dialect::Html, "<style>a { col| }</style>"),
        (Dialect::Html, "<i style=\"col|\">"),
    ];
    for (dialect, source) in cases {
        let (text, found) = run(dialect, source, None);
        let offset = source.find('|').unwrap();
        assert!(!found.is_empty(), "{source}");
        for suggestion in found {
            assert_eq!(
                suggestion.replace.end, offset,
                "{source}: {}",
                suggestion.label
            );
            assert!(suggestion.replace.start <= offset, "{source}");
            assert!(text.is_char_boundary(suggestion.replace.start), "{source}");
        }
    }
}

#[test]
fn a_label_is_offered_once() {
    for source in ["a { color: | }", "a { width: | }", "a { background: | }"] {
        let found = css(source);
        let mut seen = std::collections::HashSet::new();
        for suggestion in &found {
            assert!(
                seen.insert((suggestion.label.clone(), suggestion.kind)),
                "{source}: {}",
                suggestion.label
            );
        }
    }
}

#[test]
fn the_language_names_of_the_registry_map_to_dialects() {
    assert_eq!(Dialect::of_language("CSS"), Some(Dialect::Css));
    assert_eq!(Dialect::of_language("SCSS"), Some(Dialect::Scss));
    assert_eq!(Dialect::of_language("Sass"), Some(Dialect::Sass));
    assert_eq!(Dialect::of_language("Less"), Some(Dialect::Less));
    assert_eq!(Dialect::of_language("HTML"), Some(Dialect::Html));
    assert_eq!(Dialect::of_language("Rust"), None);
    assert!(Dialect::Scss.is_stylesheet());
    assert!(!Dialect::Html.is_stylesheet());
}

#[test]
fn an_offset_inside_a_character_does_not_panic() {
    let text = "a { content: \"é\" }";
    let at = text.find('é').unwrap() + 1;
    let _ = complete(Dialect::Css, text, at, None);
    let _ = complete(Dialect::Css, text, text.len() + 10, None);
}

// ---- where an abbreviation may be written ----

mod scope {
    use super::super::{Dialect, Flavor, Scope, markup_scope, stylesheet_scope};

    /// The scope at the `|` of `source`.
    fn markup(flavor: Flavor, source: &str) -> Option<Scope> {
        let offset = source.find('|').unwrap();
        markup_scope(flavor, &source.replacen('|', "", 1), offset)
    }

    fn stylesheet(dialect: Dialect, source: &str) -> Option<Scope> {
        let offset = source.find('|').unwrap();
        stylesheet_scope(dialect, &source.replacen('|', "", 1), offset)
    }

    #[test]
    fn markup_is_written_between_elements() {
        for source in ["|", "<div>|", "<div>\n  ul|\n</div>", "<p>a</p>\n|"] {
            assert_eq!(
                markup(Flavor::Html, source),
                Some(Scope::Markup),
                "{source}"
            );
        }
    }

    #[test]
    fn markup_is_not_written_inside_a_tag_a_value_a_comment_or_a_script() {
        for source in [
            "<div |",
            "<div cl|",
            "<a href=\"x|\"",
            "<!-- x| -->",
            "<script>var a = b|</script>",
            "<div|",
        ] {
            assert_eq!(markup(Flavor::Html, source), None, "{source}");
        }
    }

    #[test]
    fn a_style_element_holds_declarations() {
        let scope = markup(Flavor::Html, "<style>\n  a {\n    m|\n  }\n</style>");
        let Some(Scope::Declaration { dialect, statement }) = scope else {
            panic!("a declaration, not {scope:?}");
        };
        assert_eq!(dialect, Dialect::Css);
        assert_eq!(
            &"<style>\n  a {\n    m\n  }\n</style>"[statement..statement + 5],
            "\n    "
        );
        assert_eq!(markup(Flavor::Html, "<style>\n  a| {\n  }\n</style>"), None);
        // XML has no stylesheets of its own.
        assert_eq!(markup(Flavor::Xml, "<style>a { m| }</style>"), None);
    }

    #[test]
    fn a_declaration_is_written_in_a_block_that_holds_declarations() {
        let at = |dialect, source| stylesheet(dialect, source).is_some();
        assert!(at(Dialect::Css, "a { | }"));
        assert!(at(Dialect::Css, "a { color: red; | }"));
        assert!(at(Dialect::Scss, "a { b { | } }"));
        assert!(at(Dialect::Css, "@media print { a { | } }"));
        assert!(at(Dialect::Sass, "a\n  |"));
    }

    #[test]
    fn a_declaration_is_not_written_outside_a_block_in_a_comment_a_string_or_a_function() {
        let at = |dialect, source| stylesheet(dialect, source).is_some();
        assert!(!at(Dialect::Css, "|"));
        assert!(!at(Dialect::Css, "@media print { | }"));
        assert!(!at(Dialect::Css, "a { /* x| */ }"));
        assert!(!at(Dialect::Css, "a { content: \"x| }"));
        assert!(!at(Dialect::Css, "a { width: calc(1px + | }"));
        assert!(!at(Dialect::Sass, "a|"));
    }

    #[test]
    fn the_statement_starts_after_the_last_semicolon() {
        let source = "a { color: red; m";
        let Some(Scope::Declaration { statement, .. }) =
            stylesheet_scope(Dialect::Css, source, source.len())
        else {
            panic!("a declaration");
        };
        assert_eq!(&source[statement..], " m");
    }
}

#[test]
fn a_property_is_described_with_the_syntax_of_its_value() {
    let (_, found) = run(Dialect::Css, "a { ma| }", None);
    let margin = get(&found, "margin");
    assert_eq!(
        margin.documentation.as_deref(),
        Some(
            "Shorthand for the space outside the box on all four sides.

```
[ <length-percentage> | auto ]{1,4}
```"
        )
    );
    // What is listed one by one for the keywords is taken from the words of the table.
    let (_, found) = run(Dialect::Css, "a { box-siz| }", None);
    let text = get(&found, "box-sizing").documentation.as_deref().unwrap();
    assert!(
        text.ends_with(
            "```
border-box | content-box
```"
        ),
        "{text}"
    );
    // A side of a border is written from its family.
    let (_, found) = run(Dialect::Scss, "a { border-block-start-w| }", None);
    let text = get(&found, "border-block-start-width")
        .documentation
        .as_deref()
        .unwrap();
    assert!(
        text.starts_with("The width of the border at the block-start edge"),
        "{text}"
    );
    assert!(
        text.ends_with(
            "```
<line-width>
```"
        ),
        "{text}"
    );
}

#[test]
fn only_the_names_of_properties_have_documentation() {
    let (_, found) = run(Dialect::Css, "a { display: |}", None);
    assert!(
        found
            .iter()
            .all(|suggestion| suggestion.documentation.is_none())
    );
}

#[test]
fn a_space_that_takes_more_than_a_byte_ends_the_word_before_the_cursor() {
    // A no-break space, the ideographic space and a line separator.
    for space in ['\u{a0}', '\u{3000}', '\u{2028}'] {
        let page = format!("<p class=\"muted\"></p>\n<a class=\"lead{space}mu|\">");
        let found = html(&page);
        assert!(has(&found, "muted"), "{space:?}");
    }
}

#[test]
fn a_document_of_many_elements_is_read_in_one_pass() {
    // What copies the rest of the text for each raw-text element, or looks through every open
    // element for each end tag that closes none, takes minutes on these.
    let raw = "<title></title>".repeat(40_000);
    assert!(has(&html(&format!("{raw}<di|")), "div"));
    let unmatched = format!("{}{}", "<a>".repeat(80_000), "</b>".repeat(80_000));
    assert!(has(&html(&format!("{unmatched}<di|")), "div"));
}

#[test]
fn the_end_tag_of_raw_text_is_found_in_any_case() {
    assert!(has(&html("<STYLE>a{}</Style>\n<di|"), "div"));
    assert!(has(
        &html(
            "<script>a</SCRIPT>
<di|"
        ),
        "div"
    ));
}

#[test]
fn mixins_that_are_never_closed_are_read_in_one_pass() {
    // The search for a closing parenthesis ran to the end of the text for each of them.
    let page = format!("{}a {{ @inc| }}", "@mixin m(\n".repeat(30_000));
    assert!(has(&scss(&page), "@include"));
    let page = format!("{}a {{ @inc| }}", "@function f(\n".repeat(30_000));
    assert!(has(&scss(&page), "@include"));
}
