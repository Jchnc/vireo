use super::*;

fn format(text: &str) -> String {
    super::format(text, &Options::default()).expect("formats")
}

#[test]
fn blocks_are_indented_and_statements_have_one_line_each() {
    assert_eq!(
        format("a{color:red;b{margin:0 auto}}"),
        "a {\n  color: red;\n  b {\n    margin: 0 auto;\n  }\n}\n"
    );
}

#[test]
fn selector_lists_have_a_selector_to_a_line() {
    assert_eq!(
        format(".a,.b ,\n.c>.d{x:y}"),
        ".a,\n.b,\n.c > .d {\n  x: y;\n}\n"
    );
}

#[test]
fn variables_and_mixins_are_read_as_they_are_written() {
    let less = "@color:#FF0000;\n.mixin(@a;@b:2){width:@a}\n.box{.mixin(1px;2px);&:extend(.b all);\n  .inner when (@pad>5){padding:@pad}}\n";
    assert_eq!(
        format(less),
        "@color: #FF0000;\n.mixin(@a; @b: 2) {\n  width: @a;\n}\n.box {\n  .mixin(1px; 2px);\n  &:extend(.b all);\n  .inner when (@pad > 5) {\n    padding: @pad;\n  }\n}\n"
    );
}

#[test]
fn interpolation_escapes_and_urls_are_left_alone() {
    let less = ".@{name}-x{background:url(data:image/png;base64,AA,BB);prop-@{p}:1;width:~\"calc(100% - @{pad})\"}";
    assert_eq!(
        format(less),
        ".@{name}-x {\n  background: url(data:image/png;base64,AA,BB);\n  prop-@{p}: 1;\n  width: ~\"calc(100% - @{pad})\";\n}\n"
    );
}

#[test]
fn values_with_several_parts_go_one_to_a_line() {
    assert_eq!(
        format("a{box-shadow:inset 0 1px 0 red,0 0 2px blue;font-family:A,B}"),
        "a {\n  box-shadow:\n    inset 0 1px 0 red,\n    0 0 2px blue;\n  font-family: A, B;\n}\n"
    );
}

#[test]
fn numbers_are_as_short_as_they_go_and_important_is_spaced() {
    assert_eq!(
        format("a{opacity:.50;margin:-.5em 1.0px;color:red ! important;width:a-1.0}"),
        "a {\n  opacity: 0.5;\n  margin: -0.5em 1px;\n  color: red !important;\n  width: a-1.0;\n}\n"
    );
}

#[test]
fn comments_stay_where_they_were_and_blank_lines_are_kept_once() {
    let less = "// top\n.a{ // after the brace\n  color:red; // trailing\n\n\n  /* block */\n  b:c}\n\n.d{}";
    assert_eq!(
        format(less),
        "// top\n.a {\n  // after the brace\n  color: red; // trailing\n\n  /* block */\n  b: c;\n}\n\n.d {\n}\n"
    );
}

#[test]
fn at_rules_keep_their_queries_on_a_line() {
    assert_eq!(
        format(
            "@media (min-width:768px) and (max-width:1024px),print{a{b:c}}\n@import (reference)  \"foo\";"
        ),
        "@media (min-width: 768px) and (max-width: 1024px),print {\n  a {\n    b: c;\n  }\n}\n@import (reference) \"foo\";\n"
    );
}

#[test]
fn formatting_again_changes_nothing() {
    let less = "@a:1;.m(@x;@y){c:d;e:f,g h}.b{.m(1;2);>li{x:y}}";
    let once = format(less);
    assert_eq!(format(&once), once);
}

#[test]
fn text_that_does_not_close_is_refused() {
    let options = Options::default();
    assert!(super::format("a{b:c", &options).is_err());
    assert!(super::format("a{b:c}}", &options).is_err());
    assert!(super::format("a{b:\"c}", &options).is_err());
    assert!(super::format("a{b:`js`}", &options).is_err());
    assert!(super::format("a{b: /* c */ d; e // f\n :g}", &options).is_err());
}

#[test]
fn tabs_indent_when_the_options_say_so() {
    let options = Options {
        indent: crate::Indent::Tabs,
        ..Options::default()
    };
    assert_eq!(
        super::format("a{b:c}", &options).expect("formats"),
        "a {\n\tb: c;\n}\n"
    );
}

#[test]
fn the_comparisons_of_a_guard_have_a_space_on_each_side() {
    assert_eq!(
        format(".m(@a) when (lightness(@a)>=50%){c:d}"),
        ".m(@a) when (lightness(@a) >= 50%) {\n  c: d;\n}\n"
    );
    assert_eq!(
        format(".g when (@mode=dark) and (@i<3),(@x =< 1){c:d}"),
        ".g when (@mode = dark) and (@i < 3),\n(@x =< 1) {\n  c: d;\n}\n"
    );
    // A selector before `when` and a string in the guard are not touched.
    assert_eq!(
        format(".a>.b when (@s=\"a>b\"){c:d}"),
        ".a > .b when (@s = \"a>b\") {\n  c: d;\n}\n"
    );
}

#[test]
fn a_mixin_called_outside_any_rule_is_written_as_inside_one() {
    let less = "@import \"x\";
#ns  >  .mixin(1px;2px)!important;
#ns.other();


.a{#ns > .mixin();b:c}
.plain;";
    let once = format(less);
    assert_eq!(
        once,
        "@import \"x\";
#ns > .mixin(1px; 2px) !important;
#ns.other();

.a {
  #ns > .mixin();
  b: c;
}
.plain;
"
    );
    assert_eq!(format(&once), once);
}

#[test]
fn a_statement_with_very_many_parentheses_is_read_in_time_in_proportion_to_its_length() {
    let text = format!("a{{b: {}}}", "f(".repeat(300_000));
    let started = std::time::Instant::now();
    let _ = super::format(&text, &Options::default());
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

#[test]
fn a_result_that_indentation_makes_far_longer_than_the_text_is_not_written() {
    let text = format!(
        "{}{}{}",
        "a{".repeat(100),
        "b;".repeat(20_000),
        "}".repeat(100)
    );
    assert_eq!(
        super::format(&text, &Options::default()),
        Err(Error::TooLarge)
    );
    // Nesting that is as deep with a few statements is formatted.
    let shallow = format!("{}b;{}", "a{".repeat(100), "}".repeat(100));
    assert!(super::format(&shallow, &Options::default()).is_ok());
}
