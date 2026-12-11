//! What abbreviations of markup expand to, as the text they write.

use super::*;

fn written(syntax: Syntax, abbreviation: &str) -> String {
    expand(syntax, abbreviation, None)
        .unwrap_or_else(|error| panic!("{abbreviation}: {error}"))
        .plain()
}

fn html(abbreviation: &str) -> String {
    written(Syntax::Html, abbreviation)
}

fn snippet(abbreviation: &str) -> String {
    expand(Syntax::Html, abbreviation, None).unwrap().snippet()
}

#[test]
fn a_name_is_an_element() {
    assert_eq!(html("div"), "<div></div>");
    assert_eq!(html("br"), "<br>");
    assert_eq!(html("my-element"), "<my-element></my-element>");
}

#[test]
fn shorthands_for_id_and_classes() {
    assert_eq!(html("div#a.b.c"), "<div id=\"a\" class=\"b c\"></div>");
    assert_eq!(html(".box"), "<div class=\"box\"></div>");
    assert_eq!(html("#main"), "<div id=\"main\"></div>");
}

#[test]
fn children_go_on_lines_of_their_own() {
    assert_eq!(html("ul>li"), "<ul>\n\t<li></li>\n</ul>");
    assert_eq!(
        html("div>ul>li"),
        "<div>\n\t<ul>\n\t\t<li></li>\n\t</ul>\n</div>"
    );
}

#[test]
fn siblings_follow_each_other() {
    assert_eq!(html("h1+p"), "<h1></h1>\n<p></p>");
    assert_eq!(html("div>h1+p"), "<div>\n\t<h1></h1>\n\t<p></p>\n</div>");
}

#[test]
fn climbing_leaves_the_element() {
    assert_eq!(
        html("div>p>span^p"),
        "<div>\n\t<p><span></span></p>\n\t<p></p>\n</div>"
    );
    assert_eq!(
        html("div>div>p^^h1"),
        "<div>\n\t<div>\n\t\t<p></p>\n\t</div>\n</div>\n<h1></h1>"
    );
}

#[test]
fn multiplication_repeats_the_element() {
    assert_eq!(
        html("ul>li*3"),
        "<ul>\n\t<li></li>\n\t<li></li>\n\t<li></li>\n</ul>"
    );
}

#[test]
fn numbering_counts_in_names_ids_classes_attributes_and_text() {
    assert_eq!(
        html("ul>li.item$*2>a[href=#$]{Link $}"),
        "<ul>\n\t<li class=\"item1\"><a href=\"#1\">Link 1</a></li>\n\t<li class=\"item2\"><a href=\"#2\">Link 2</a></li>\n</ul>"
    );
    assert_eq!(
        html("h$[title=H$]*3"),
        "<h1 title=\"H1\"></h1>\n<h2 title=\"H2\"></h2>\n<h3 title=\"H3\"></h3>"
    );
}

#[test]
fn numbers_may_be_padded_reversed_and_started_late() {
    assert_eq!(
        html("i.n$$*2"),
        "<i class=\"n01\"></i>\n<i class=\"n02\"></i>"
    );
    assert_eq!(
        html("i.n$@-*3"),
        "<i class=\"n3\"></i>\n<i class=\"n2\"></i>\n<i class=\"n1\"></i>"
    );
    assert_eq!(
        html("i.n$@10*2"),
        "<i class=\"n10\"></i>\n<i class=\"n11\"></i>"
    );
    assert_eq!(
        html("i.n$@-5*2"),
        "<i class=\"n6\"></i>\n<i class=\"n5\"></i>"
    );
}

#[test]
fn a_group_repeats_what_it_holds() {
    assert_eq!(html("(h2+p)*2"), "<h2></h2>\n<p></p>\n<h2></h2>\n<p></p>");
    assert_eq!(
        html("div>(i+b)*2"),
        "<div>\n\t<i></i>\n\t<b></b>\n\t<i></i>\n\t<b></b>\n</div>"
    );
}

#[test]
fn text_stays_in_its_element() {
    assert_eq!(html("p{Hello, world}"), "<p>Hello, world</p>");
    assert_eq!(html("a{go}+b{on}"), "<a href=\"\">go</a>\n<b>on</b>");
    assert_eq!(html("p>{plain}"), "<p>plain</p>");
}

#[test]
fn text_beside_elements_stays_on_the_line_of_a_small_paragraph() {
    assert_eq!(
        html("p>{Hello }+b{big}+{ world}"),
        "<p>Hello <b>big</b> world</p>"
    );
}

#[test]
fn attributes_are_written_in_quotes() {
    assert_eq!(
        html("a[href=x title=\"two words\"]"),
        "<a href=\"x\" title=\"two words\"></a>"
    );
    assert_eq!(html("div[data-a=b c]"), "<div data-a=\"b\" c=\"\"></div>");
    assert_eq!(
        html("div[title='say \"hi\"']"),
        "<div title='say \"hi\"'></div>"
    );
}

#[test]
fn boolean_attributes_have_no_value() {
    assert_eq!(html("input[disabled]"), "<input type=\"text\" disabled>");
    assert_eq!(html("button[disabled]"), "<button disabled></button>");
}

#[test]
fn inline_elements_stay_on_the_line_of_their_parent() {
    assert_eq!(html("p>a"), "<p><a href=\"\"></a></p>");
    assert_eq!(html("li>a>span"), "<li><a href=\"\"><span></span></a></li>");
    assert_eq!(
        html("ul>li*2>a"),
        "<ul>\n\t<li><a href=\"\"></a></li>\n\t<li><a href=\"\"></a></li>\n</ul>"
    );
}

#[test]
fn many_inline_elements_start_lines_of_their_own() {
    assert_eq!(
        html("nav>a*3"),
        "<nav>\n\t<a href=\"\"></a>\n\t<a href=\"\"></a>\n\t<a href=\"\"></a>\n</nav>"
    );
    assert_eq!(html("p>b+i"), "<p><b></b><i></i></p>");
}

#[test]
fn a_block_inside_an_inline_element_breaks_its_lines() {
    assert_eq!(html("a>div"), "<a href=\"\">\n\t<div></div>\n</a>");
}

#[test]
fn names_that_are_left_out_come_from_the_parent() {
    assert_eq!(
        html("ul>.a+.b"),
        "<ul>\n\t<li class=\"a\"></li>\n\t<li class=\"b\"></li>\n</ul>"
    );
    assert_eq!(
        html("table>.row>.cell"),
        "<table>\n\t<tr class=\"row\">\n\t\t<td class=\"cell\"></td>\n\t</tr>\n</table>"
    );
    assert_eq!(html("em>.x"), "<em><span class=\"x\"></span></em>");
}

#[test]
fn a_plus_at_the_end_adds_the_child_that_suits() {
    assert_eq!(html("ul+"), "<ul>\n\t<li></li>\n</ul>");
    assert_eq!(
        html("table+"),
        "<table>\n\t<tr>\n\t\t<td></td>\n\t</tr>\n</table>"
    );
}

#[test]
fn names_that_stand_for_more_write_it() {
    assert_eq!(html("a:link"), "<a href=\"http://\"></a>");
    assert_eq!(html("a:mail"), "<a href=\"mailto:\"></a>");
    assert_eq!(html("bq"), "<blockquote></blockquote>");
    assert_eq!(html("img"), "<img src=\"\" alt=\"\">");
    assert_eq!(
        html("link:css"),
        "<link rel=\"stylesheet\" href=\"style.css\">"
    );
    assert_eq!(html("script:src"), "<script src=\"\"></script>");
    assert_eq!(
        html("meta:vp"),
        "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">"
    );
    assert_eq!(
        html("input:email"),
        "<input type=\"email\" name=\"\" id=\"\">"
    );
    assert_eq!(
        html("input:c"),
        "<input type=\"checkbox\" name=\"\" id=\"\">"
    );
    assert_eq!(
        html("form:post"),
        "<form action=\"\" method=\"post\"></form>"
    );
    assert_eq!(html("btn:s"), "<button type=\"submit\"></button>");
    assert_eq!(
        html("select>opt*2"),
        "<select name=\"\" id=\"\">\n\t<option value=\"\"></option>\n\t<option value=\"\"></option>\n</select>"
    );
}

#[test]
fn what_follows_a_name_that_stands_for_more_is_added_to_it() {
    assert_eq!(
        html("a:link.btn#go[target=_blank]{Go}"),
        "<a href=\"http://\" class=\"btn\" id=\"go\" target=\"_blank\">Go</a>"
    );
    assert_eq!(html("a:link[href=/x]"), "<a href=\"/x\"></a>");
}

#[test]
fn a_page_is_written_for_the_bang_and_for_html5() {
    for abbreviation in ["!", "html:5"] {
        let page = html(abbreviation);
        assert!(page.starts_with(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n\t<meta charset=\"UTF-8\">"
        ));
        assert!(page.contains("name=\"viewport\""));
        assert!(page.ends_with("<body>\n\t\n</body>\n</html>"));
    }
    assert_eq!(snippet("!").matches("${1}").count(), 1);
    assert!(html("html:xt").contains("XHTML 1.0 Transitional"));
    assert!(html("html:4s").contains("HTML 4.01//EN"));
}

#[test]
fn lorem_fills_a_text() {
    let paragraph = html("p>lorem10");
    assert!(paragraph.starts_with("<p>Lorem ipsum"));
    assert_eq!(
        paragraph
            .trim_start_matches("<p>")
            .trim_end_matches("</p>")
            .split_whitespace()
            .count(),
        10
    );
    assert!(html("lorem").starts_with("Lorem ipsum"));
    // Each paragraph says something of its own.
    let paragraphs = html("p*2>lorem6");
    let (first, second) = paragraphs.split_once('\n').unwrap();
    assert_ne!(first, second);
}

#[test]
fn the_places_to_type_are_numbered_in_the_order_they_are_in() {
    assert_eq!(
        snippet("ul>li*2"),
        "<ul>\n\t<li>${1}</li>\n\t<li>${2}</li>\n</ul>$0"
    );
    assert_eq!(snippet("a"), "<a href=\"${1}\">${2}</a>$0");
    assert_eq!(snippet("p{x}"), "<p>x</p>");
}

#[test]
fn text_that_a_snippet_reads_as_its_own_is_escaped() {
    assert_eq!(snippet("p{cost \\$5}"), "<p>cost \\$5</p>");
    assert_eq!(snippet("p{a\\}b}"), "<p>a\\}b</p>");
}

#[test]
fn jsx_has_class_name_and_closes_what_has_no_content() {
    assert_eq!(
        written(Syntax::Jsx, "div.box>label[for=x]+img"),
        "<div className=\"box\"><label htmlFor=\"x\"></label><img src=\"\" alt=\"\" /></div>"
    );
    assert_eq!(
        written(Syntax::Jsx, "Card[onClick={go}]"),
        "<Card onClick={go}></Card>"
    );
}

#[test]
fn xml_closes_elements_that_have_no_content() {
    assert_eq!(
        written(Syntax::Xml, "item>name{Ann}+br"),
        "<item>\n\t<name>Ann</name>\n\t<br/>\n</item>"
    );
    // Names mean nothing more than they say.
    assert_eq!(written(Syntax::Xml, "a"), "<a/>");
    assert_eq!(
        written(Syntax::Xml, "input[disabled]"),
        "<input disabled=\"\"/>"
    );
}

#[test]
fn wrapping_puts_the_text_in_the_deepest_last_element() {
    let wrapped = |abbreviation: &str, text: &str| {
        expand(Syntax::Html, abbreviation, Some(text))
            .unwrap()
            .plain()
    };
    assert_eq!(wrapped("div", "hello"), "<div>hello</div>");
    assert_eq!(
        wrapped("div.card>p", "one\ntwo"),
        "<div class=\"card\">\n\t<p>\n\t\tone\n\t\ttwo\n\t</p>\n</div>"
    );
    assert_eq!(
        wrapped("ul>li*", "  a\n  b\n\n"),
        "<ul>\n\t<li>a</li>\n\t<li>b</li>\n</ul>"
    );
    assert_eq!(
        wrapped("a[href=$#]", "http://x.test"),
        "<a href=\"http://x.test\"></a>"
    );
}

#[test]
fn wrapped_text_keeps_the_indentation_it_has_inside() {
    let wrapped = expand(Syntax::Html, "div", Some("    a\n      b\n    c"))
        .unwrap()
        .plain();
    assert_eq!(wrapped, "<div>\n\ta\n\t  b\n\tc\n</div>");
}

#[test]
fn what_is_not_an_abbreviation_does_not_expand() {
    for abbreviation in [
        "", "div>", ">div", "a b", "1+1", "div.", "a[b", "(a>b", "a*0", "a)",
    ] {
        assert!(
            expand(Syntax::Html, abbreviation, None).is_err(),
            "{abbreviation:?} expanded"
        );
    }
}

#[test]
fn an_expansion_that_is_far_too_large_is_refused() {
    assert_eq!(
        expand(Syntax::Html, "div*500>div*500", None),
        Err(Error::TooLarge)
    );
}
#[test]
fn an_abbreviation_that_nests_too_deep_is_refused() {
    let groups = |depth: usize| format!("{}a{}", "(".repeat(depth), ")".repeat(depth));
    let chain = |depth: usize| "a>".repeat(depth) + "a";
    for abbreviation in [groups(200), chain(200)] {
        assert_eq!(
            expand(Syntax::Html, &abbreviation, None),
            Err(Error::TooLarge)
        );
    }
    for abbreviation in [groups(40), chain(40)] {
        assert!(expand(Syntax::Html, &abbreviation, None).is_ok());
    }
}

#[test]
fn an_abbreviation_longer_than_any_person_writes_is_refused() {
    let long = format!("a.{}", "$".repeat(crate::LONGEST_ABBREVIATION));
    assert_eq!(expand(Syntax::Html, &long, None), Err(Error::TooLarge));
}
