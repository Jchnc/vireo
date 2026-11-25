use crate::xml::format;
use crate::{Indent, Options};

fn xml(text: &str) -> String {
    format(text, &Options::default()).expect("formats")
}

fn error(text: &str) -> String {
    format(text, &Options::default())
        .expect_err("does not parse")
        .to_string()
}

#[test]
fn indents_elements_one_to_a_line() {
    assert_eq!(
        xml("<a><b><c/></b><d>x</d></a>"),
        "<a>\n  <b>\n    <c/>\n  </b>\n  <d>x</d>\n</a>\n"
    );
}

#[test]
fn the_indentation_is_configurable() {
    let options = |indent| Options {
        indent,
        ..Options::default()
    };
    assert_eq!(
        format("<a><b/></a>", &options(Indent::Spaces(4))).expect("formats"),
        "<a>\n    <b/>\n</a>\n"
    );
    assert_eq!(
        format("<a><b/></a>", &options(Indent::Tabs)).expect("formats"),
        "<a>\n\t<b/>\n</a>\n"
    );
}

#[test]
fn keeps_the_style_of_self_closing_tags() {
    assert_eq!(
        xml("<a><b/><c /><d></d></a>"),
        "<a>\n  <b/>\n  <c />\n  <d></d>\n</a>\n"
    );
}

#[test]
fn wraps_the_attributes_of_a_tag_that_is_too_wide() {
    let text = format!(
        "<a>{}</a>",
        r#"<e one="1111111111" two="2222222222" three="3333333333" four="4444444444" five="5"/>"#
    );
    assert_eq!(
        xml(&text),
        "<a>\n  <e\n    one=\"1111111111\"\n    two=\"2222222222\"\n    three=\"3333333333\"\n    four=\"4444444444\"\n    five=\"5\"/>\n</a>\n"
    );
    // One attribute is never split from its tag.
    let long = format!("<a name=\"{}\"/>", "x".repeat(100));
    assert_eq!(xml(&long), format!("{long}\n"));
}

#[test]
fn the_width_is_configurable() {
    let options = Options {
        print_width: 120,
        ..Options::default()
    };
    let text =
        r#"<a one="1111111111" two="2222222222" three="3333333333" four="4444444444" five="5"/>"#;
    assert_eq!(
        format(text, &options).expect("formats"),
        format!("{text}\n")
    );
}

#[test]
fn leaves_mixed_content_and_preserved_space_as_it_is() {
    let text = "<p>a  <b>b</b>\n   c</p>\n";
    assert_eq!(xml(text), text);
    let preserved = "<a xml:space=\"preserve\">\n  <b>  x </b>\n</a>\n";
    assert_eq!(xml(preserved), preserved);
    // The inside of a preserved element is not even looked at.
    let nested = "<a xml:space=\"preserve\"><b><c>  </c></b></a>\n";
    assert_eq!(xml(nested), nested);
}

#[test]
fn text_set_apart_by_line_breaks_gets_its_own_lines_with_its_relative_indent() {
    assert_eq!(
        xml("<r><a>\n      one\n        two\n    </a></r>"),
        "<r>\n  <a>\n    one\n      two\n  </a>\n</r>\n"
    );
    assert_eq!(xml("<a>x\n  y</a>"), "<a>x\n  y</a>\n");
}

#[test]
fn keeps_character_data_as_it_is() {
    let text = "<a>\n  <![CDATA[\n    x\n      y\n  ]]>\n</a>\n";
    assert_eq!(xml(text), text);
}

#[test]
fn keeps_one_blank_line_between_nodes() {
    assert_eq!(
        xml("<a>\n\n\n<b/>\n<c/>\n\n<d/>\n\n</a>"),
        "<a>\n  <b/>\n  <c/>\n\n  <d/>\n</a>\n"
    );
}

#[test]
fn a_comment_stays_on_the_line_of_the_node_before_it() {
    assert_eq!(
        xml("<a><b/>  <!-- one -->\n<!-- two --><c/></a>"),
        "<a>\n  <b/> <!-- one -->\n  <!-- two -->\n  <c/>\n</a>\n"
    );
}

#[test]
fn moves_a_comment_of_several_lines_with_its_indent() {
    assert_eq!(
        xml("<a>\n          <!--\n            x\n          -->\n<b/></a>"),
        "<a>\n  <!--\n    x\n  -->\n  <b/>\n</a>\n"
    );
}

#[test]
fn keeps_what_is_written_before_and_after_the_root() {
    let text = "<?xml version=\"1.0\"?>\n<!DOCTYPE a [<!ENTITY x \"y>\">]>\n<!-- c -->\n<a/>\n<!-- d -->\n";
    assert_eq!(xml(text), text);
}

#[test]
fn normalises_the_spaces_inside_tags_only() {
    assert_eq!(
        xml("<a   x = \"1\"   y='a b'  >text  </a  >"),
        "<a x=\"1\" y='a b'>text  </a>\n"
    );
}

#[test]
fn an_empty_file_stays_empty() {
    assert_eq!(xml(""), "");
    assert_eq!(xml("\n  \n"), "");
}

#[test]
fn lines_end_with_a_line_feed() {
    assert_eq!(
        crate::format(
            crate::Language::Xml,
            "<a>\r\n<b/>\r\n</a>",
            &Options::default()
        )
        .expect("formats"),
        "<a>\n  <b/>\n</a>\n"
    );
}

#[test]
fn refuses_what_is_not_well_formed_and_says_where() {
    assert_eq!(
        error("<a>\n  <b>\n</a>"),
        "syntax error at line 3, column 1: `</a>` does not close `<b>` of line 2"
    );
    assert_eq!(
        error("<a>"),
        "syntax error at line 1, column 1: `<a>` is never closed"
    );
    assert_eq!(
        error("</a>"),
        "syntax error at line 1, column 1: `</a>` closes nothing"
    );
    assert_eq!(
        error("<a/>\ntext"),
        "syntax error at line 2, column 1: text outside of an element"
    );
    assert_eq!(
        error("<a b></a>"),
        "syntax error at line 1, column 4: the attribute `b` has no value"
    );
    assert_eq!(
        error("<a b=1/>"),
        "syntax error at line 1, column 6: an attribute value must be quoted"
    );
    assert!(error("<a b=\"1/>").contains("never ends"));
    assert!(error("<a><!-- x</a>").contains("never ends"));
    assert!(error("<a><![CDATA[x</a>").contains("never ends"));
    assert!(error("<a><?x</a>").contains("never ends"));
    assert!(error("<a> < </a>").contains("does not start a tag"));
    assert!(error("<a").contains("never ends"));
    assert!(error("<a/ >").contains("expected `>`"));
}

#[test]
fn refuses_what_nests_too_deeply() {
    let deep = format!("{}{}", "<a>".repeat(600), "</a>".repeat(600));
    assert_eq!(error(&deep), "nested too deeply to format");
}

#[test]
fn a_second_pass_changes_nothing() {
    let texts = [
        "<a x=\"1\"><b>text</b>  <!-- c --><c/>\n\n\n<d>\n   t\n</d></a>",
        "<r>mixed <b>content</b> here<x/></r>",
        "<a><![CDATA[ x ]]><b/></a>",
        "<a>\n<b>\n\n  <c   d = \"1\" e=\"2\"/>\n</b>\n</a>",
    ];
    for text in texts {
        let once = xml(text);
        assert_eq!(xml(&once), once, "{text}");
    }
}

#[test]
fn unicode_text_and_widths_are_measured_in_columns() {
    // 40 wide characters are 80 columns, so the second attribute goes to a line of its own.
    let wide = "日".repeat(20);
    let text = format!("<a b=\"{wide}\" c=\"{wide}\"/>");
    assert!(xml(&text).contains("\n  c="));
}

#[test]
fn text_with_unusual_whitespace_does_not_panic() {
    // A line break set the text apart, and one of its lines starts with a wide space.
    let text = "<a>\n  x\n\u{3000}y\n</a>";
    assert!(format(text, &Options::default()).is_ok());
}
