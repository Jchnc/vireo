//! What is offered at the end of a text, in the languages and the places there are.

use super::*;

/// The abbreviation offered at the `|` of `source`, in `language`.
fn offered(language: &str, source: &str, ask: Ask) -> Option<Proposal> {
    offered_with(&Config::default(), language, source, ask)
}

fn offered_with(config: &Config, language: &str, source: &str, ask: Ask) -> Option<Proposal> {
    let offset = source.find('|').unwrap();
    propose(config, language, &source.replacen('|', "", 1), offset, ask)
}

fn abbreviation(language: &str, source: &str, ask: Ask) -> Option<String> {
    offered(language, source, ask).map(|proposal| proposal.abbreviation)
}

#[test]
fn an_abbreviation_with_an_operator_is_offered_in_a_page() {
    assert_eq!(
        abbreviation("HTML", "<body>\n  ul>li*3|", Ask::Menu).as_deref(),
        Some("ul>li*3")
    );
    assert_eq!(
        abbreviation("HTML", ".box|", Ask::Menu).as_deref(),
        Some(".box")
    );
    assert_eq!(
        abbreviation("HTML", "#main>p|", Ask::Menu).as_deref(),
        Some("#main>p")
    );
    assert_eq!(
        abbreviation("Vue", "<template>\n  div.a>p|", Ask::Menu).as_deref(),
        Some("div.a>p")
    );
    assert_eq!(
        abbreviation("Svelte", "<div>\n  li*2|", Ask::Menu).as_deref(),
        Some("li*2")
    );
}

#[test]
fn the_proposal_knows_where_it_is_and_what_it_writes() {
    let proposal = offered("HTML", "<div>\n  ul>li*2|", Ask::Menu).unwrap();
    assert_eq!(proposal.range, 8..15);
    assert_eq!(proposal.syntax, Syntax::Html);
    assert_eq!(
        proposal.output.plain(),
        "<ul>\n\t<li></li>\n\t<li></li>\n</ul>"
    );
}

#[test]
fn a_bare_word_is_not_offered_in_the_list_but_expands_on_tab() {
    assert_eq!(abbreviation("HTML", "<body>\n  div|", Ask::Menu), None);
    assert_eq!(abbreviation("HTML", "<body>\n  ul|", Ask::Menu), None);
    assert_eq!(
        abbreviation("HTML", "<body>\n  ul|", Ask::Tab).as_deref(),
        Some("ul")
    );
    assert_eq!(
        abbreviation("HTML", "<body>\n  my-card|", Ask::Tab).as_deref(),
        Some("my-card")
    );
    // Prose is left alone.
    assert_eq!(abbreviation("HTML", "<p>\n  hello|", Ask::Tab), None);
    assert_eq!(
        abbreviation("HTML", "<p>\n  hello|", Ask::Command).as_deref(),
        Some("hello")
    );
}

#[test]
fn a_name_that_stands_for_more_is_offered() {
    assert_eq!(
        abbreviation("HTML", "<body>\n  bq|", Ask::Menu).as_deref(),
        Some("bq")
    );
    assert_eq!(
        abbreviation("HTML", "<body>\n  a:link|", Ask::Menu).as_deref(),
        Some("a:link")
    );
    assert_eq!(
        abbreviation("HTML", "<body>\n  input:email|", Ask::Menu).as_deref(),
        Some("input:email")
    );
    assert_eq!(
        abbreviation("HTML", "<body>\n  lorem10|", Ask::Menu).as_deref(),
        Some("lorem10")
    );
}

#[test]
fn what_starts_with_something_that_is_not_an_element_is_not_offered() {
    assert_eq!(abbreviation("HTML", "<p>see example.com|", Ask::Menu), None);
    assert_eq!(
        abbreviation("HTML", "<p>see example.com|", Ask::Tab).as_deref(),
        Some("example.com")
    );
}

#[test]
fn nothing_is_offered_in_a_tag_a_value_a_comment_or_a_script() {
    for source in [
        "<div ul|",
        "<a href=\"ul>li|\">",
        "<!-- ul>li| -->",
        "<script>\n  ul>li|\n</script>",
        "<div cl|",
    ] {
        assert_eq!(abbreviation("HTML", source, Ask::Command), None, "{source}");
    }
}

#[test]
fn a_page_is_offered_at_the_start_of_a_document() {
    assert_eq!(abbreviation("HTML", "!|", Ask::Menu).as_deref(), Some("!"));
    assert_eq!(
        abbreviation("HTML", "\n  html:5|", Ask::Menu).as_deref(),
        Some("html:5")
    );
    assert_eq!(abbreviation("HTML", "<body>\n  !|", Ask::Menu), None);
    assert_eq!(
        abbreviation("HTML", "<body>\n  !|", Ask::Tab).as_deref(),
        Some("!")
    );
}

#[test]
fn an_abbreviation_after_a_tag_on_the_same_line_is_found() {
    assert_eq!(
        abbreviation("HTML", "<div>ul>li|", Ask::Menu).as_deref(),
        Some("ul>li")
    );
}

#[test]
fn declarations_are_written_in_the_blocks_of_a_stylesheet() {
    assert_eq!(
        abbreviation("CSS", "a {\n  m10|", Ask::Menu).as_deref(),
        Some("m10")
    );
    assert_eq!(
        abbreviation("SCSS", "a {\n  b {\n    bgc#fff|", Ask::Menu).as_deref(),
        Some("bgc#fff")
    );
    assert_eq!(
        abbreviation("Less", "a {\n  dib|", Ask::Menu).as_deref(),
        Some("dib")
    );
    assert_eq!(
        abbreviation("Sass", "a\n  pos:a|", Ask::Menu).as_deref(),
        Some("pos:a")
    );
    assert_eq!(
        abbreviation("HTML", "<style>\n  a {\n    m10|", Ask::Menu).as_deref(),
        Some("m10")
    );
}

#[test]
fn a_declaration_is_not_written_outside_a_block_or_after_a_property() {
    assert_eq!(abbreviation("CSS", "m10|", Ask::Command), None);
    assert_eq!(abbreviation("CSS", "a { margin: m10|", Ask::Command), None);
    assert_eq!(abbreviation("CSS", "a { /* m10| */ }", Ask::Command), None);
}

#[test]
fn a_property_with_no_value_is_left_to_the_completion() {
    assert_eq!(abbreviation("CSS", "a {\n  m|", Ask::Menu), None);
    assert_eq!(abbreviation("CSS", "a {\n  bgc|", Ask::Menu), None);
    assert_eq!(
        abbreviation("CSS", "a {\n  m|", Ask::Tab).as_deref(),
        Some("m")
    );
}

#[test]
fn a_nested_rule_is_not_taken_for_a_declaration() {
    assert_eq!(abbreviation("SCSS", "a {\n  h1|", Ask::Menu), None);
    assert_eq!(abbreviation("SCSS", "a {\n  p:hover|", Ask::Tab), None);
}

#[test]
fn jsx_takes_an_abbreviation_where_an_element_may_be() {
    let jsx = |source, ask| abbreviation("TSX", source, ask);
    assert_eq!(
        jsx("  return (\n    ul>li*2|", Ask::Menu).as_deref(),
        Some("ul>li*2")
    );
    assert_eq!(
        jsx("const x = () => div>p|", Ask::Menu).as_deref(),
        Some("div>p")
    );
    assert_eq!(jsx("  return ul>li|", Ask::Menu).as_deref(), Some("ul>li"));
    assert_eq!(jsx("  <div>ul>li|", Ask::Menu).as_deref(), Some("ul>li"));
    // Not in the middle of code, or in a string.
    assert_eq!(jsx("const a = b.c>d|", Ask::Menu), None);
    assert_eq!(jsx("const a = \"ul>li|", Ask::Tab), None);
    assert_eq!(jsx("// ul>li|", Ask::Tab), None);
    // Member access that has the shape of a class is code.
    assert_eq!(jsx("  console.log|", Ask::Menu), None);
}

#[test]
fn jsx_writes_class_name() {
    let proposal = offered("JavaScript", "  return (\n    .box>p|", Ask::Menu).unwrap();
    assert!(
        proposal
            .output
            .plain()
            .starts_with("<div className=\"box\">")
    );
}

#[test]
fn xml_takes_operators_that_make_a_tree_and_not_a_bare_word() {
    assert_eq!(
        abbreviation("XML", "<a>\n  b>c|", Ask::Menu).as_deref(),
        Some("b>c")
    );
    assert_eq!(abbreviation("XML", "<a>\n  b|", Ask::Tab), None);
    assert_eq!(
        abbreviation("XML", "<a>\n  b*2|", Ask::Tab).as_deref(),
        Some("b*2")
    );
    assert_eq!(abbreviation("XML", "<a>\n  b.c|", Ask::Menu), None);
}

#[test]
fn what_is_not_a_language_of_emmet_has_nothing() {
    assert_eq!(abbreviation("Rust", "ul>li|", Ask::Command), None);
    assert_eq!(abbreviation("Markdown", "ul>li|", Ask::Command), None);
}

#[test]
fn the_settings_may_name_more_languages() {
    let config = Config {
        languages: vec![
            ("php".to_owned(), Syntax::Html),
            ("Stylus".to_owned(), Syntax::Css),
        ],
        ..Config::default()
    };
    assert_eq!(syntax_of(&config, "PHP"), Some(Syntax::Html));
    assert_eq!(syntax_of(&config, "Stylus"), Some(Syntax::Css));
    assert_eq!(syntax_of(&config, "Go"), None);
    // The markup after a block of PHP is a page again.
    assert!(
        offered_with(
            &config,
            "PHP",
            "<?php ?>
<div>
  ul>li|",
            Ask::Menu
        )
        .is_some()
    );
}

#[test]
fn it_can_be_turned_off_as_a_whole_and_for_tab() {
    let off = Config {
        enabled: false,
        ..Config::default()
    };
    assert_eq!(
        offered_with(&off, "HTML", "<p>\n  ul>li|", Ask::Command),
        None
    );
    let no_tab = Config {
        trigger_on_tab: false,
        ..Config::default()
    };
    assert_eq!(
        offered_with(&no_tab, "HTML", "<p>\n  ul>li|", Ask::Tab),
        None
    );
    assert!(offered_with(&no_tab, "HTML", "<p>\n  ul>li|", Ask::Menu).is_some());
    assert!(offered_with(&no_tab, "HTML", "<p>\n  ul>li|", Ask::Command).is_some());
}

#[test]
fn an_abbreviation_that_does_not_expand_is_not_offered() {
    assert_eq!(abbreviation("HTML", "<p>\n  ul>|", Ask::Command), None);
    assert_eq!(abbreviation("HTML", "<p>\n  a*0|", Ask::Command), None);
}

#[test]
fn the_cursor_may_be_inside_a_character() {
    let text = "<p>é ul>li";
    let config = Config::default();
    assert_eq!(propose(&config, "HTML", text, 4, Ask::Command), None);
    assert!(propose(&config, "HTML", text, text.len() + 5, Ask::Command).is_some());
}

#[test]
fn wrapping_is_for_markup() {
    assert_eq!(wrap(Syntax::Html, "p", "hi").unwrap().plain(), "<p>hi</p>");
    assert!(wrap(Syntax::Css, "m10", "hi").is_err());
}

#[test]
fn a_large_document_is_read_in_a_fraction_of_a_second() {
    let mut text = "<div class=\"row\"><p>some text</p></div>\n".repeat(30_000);
    text.push_str("ul>li*3");
    let started = std::time::Instant::now();
    let found = propose(&Config::default(), "HTML", &text, text.len(), Ask::Menu).unwrap();
    eprintln!("{:?} for {} bytes", started.elapsed(), text.len());
    assert_eq!(found.abbreviation, "ul>li*3");
    // A bound only for a read that has gone wrong; a debug build, run beside others, is slow.
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}
