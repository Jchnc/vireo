//! What abbreviations of declarations expand to.

use super::*;

fn css(abbreviation: &str) -> String {
    expand(Syntax::Css, abbreviation)
        .unwrap_or_else(|error| panic!("{abbreviation}: {error}"))
        .plain()
}

#[test]
fn a_number_is_a_length() {
    assert_eq!(css("m10"), "margin: 10px;");
    assert_eq!(css("p10-20"), "padding: 10px 20px;");
    assert_eq!(css("p10-20-30-40"), "padding: 10px 20px 30px 40px;");
    assert_eq!(css("m1.5"), "margin: 1.5em;");
    assert_eq!(css("m.5"), "margin: 0.5em;");
    assert_eq!(css("m0"), "margin: 0;");
    assert_eq!(css("mt-10"), "margin-top: -10px;");
    assert_eq!(css("m10--5"), "margin: 10px -5px;");
}

#[test]
fn units_are_written_out_or_short() {
    assert_eq!(css("w100p"), "width: 100%;");
    assert_eq!(css("w10e"), "width: 10em;");
    assert_eq!(css("h5x"), "height: 5ex;");
    assert_eq!(css("fz1.2r"), "font-size: 1.2rem;");
    assert_eq!(css("w50vw"), "width: 50vw;");
    assert_eq!(css("h10px"), "height: 10px;");
    assert_eq!(css("m0px"), "margin: 0px;");
}

#[test]
fn some_properties_take_a_bare_number() {
    assert_eq!(css("z10"), "z-index: 10;");
    assert_eq!(css("op.5"), "opacity: 0.5;");
    assert_eq!(css("fw700"), "font-weight: 700;");
    assert_eq!(css("lh1.5"), "line-height: 1.5;");
    assert_eq!(css("lh20"), "line-height: 20px;");
    assert_eq!(css("fx1"), "flex: 1;");
}

#[test]
fn colors_are_made_whole() {
    assert_eq!(css("c#f00"), "color: #f00;");
    assert_eq!(css("bgc#1"), "background-color: #111;");
    assert_eq!(css("bgc#12"), "background-color: #121212;");
    assert_eq!(css("c#"), "color: #000;");
    assert_eq!(css("c#112233"), "color: #112233;");
    assert_eq!(css("c#000.5"), "color: rgba(0, 0, 0, 0.5);");
    assert_eq!(css("c#ff8000.25"), "color: rgba(255, 128, 0, 0.25);");
    assert_eq!(css("c:red"), "color: red;");
}

#[test]
fn keywords_may_be_short() {
    assert_eq!(css("pos:a"), "position: absolute;");
    assert_eq!(css("pos:r"), "position: relative;");
    assert_eq!(css("ta:c"), "text-align: center;");
    assert_eq!(css("fw:b"), "font-weight: bold;");
    assert_eq!(css("d:n"), "display: none;");
    assert_eq!(css("ma"), "margin: auto;");
    assert_eq!(css("m-a"), "margin: auto;");
    assert_eq!(css("cur:p"), "cursor: pointer;");
}

#[test]
fn a_declaration_with_a_name_of_its_own() {
    assert_eq!(css("dib"), "display: inline-block;");
    assert_eq!(css("df"), "display: flex;");
    assert_eq!(css("jcc"), "justify-content: center;");
    assert_eq!(css("jcsb"), "justify-content: space-between;");
    assert_eq!(css("aic"), "align-items: center;");
    assert_eq!(css("posa"), "position: absolute;");
    assert_eq!(css("m0a"), "margin: 0 auto;");
    assert_eq!(css("tac"), "text-align: center;");
    assert_eq!(css("ovh"), "overflow: hidden;");
}

#[test]
fn a_property_may_be_written_whole() {
    assert_eq!(css("margin-top10"), "margin-top: 10px;");
    assert_eq!(css("width50p"), "width: 50%;");
    assert_eq!(css("display:flex"), "display: flex;");
}

#[test]
fn a_property_alone_waits_for_its_value() {
    let output = expand(Syntax::Css, "bgc").unwrap();
    assert_eq!(output.snippet(), "background-color: ${1};$0");
    assert_eq!(output.plain(), "background-color: ;");
}

#[test]
fn important_is_added_by_a_bang() {
    assert_eq!(css("m10!"), "margin: 10px !important;");
    assert_eq!(css("dn!"), "display: none !important;");
    assert_eq!(css("!"), "!important");
}

#[test]
fn variables_and_functions_are_written_as_they_are() {
    assert_eq!(css("m$gap"), "margin: $gap;");
    assert_eq!(css("p$a-b"), "padding: $a-b;");
    assert_eq!(css("w@width"), "width: @width;");
    assert_eq!(css("bgi:url(a.png)"), "background-image: url(a.png);");
    assert_eq!(css("trf:rotate(45deg)"), "transform: rotate(45deg);");
}

#[test]
fn several_parts_make_a_shorthand() {
    assert_eq!(css("bd1-s#000"), "border: 1px solid #000;");
    assert_eq!(css("bd1-solid-red"), "border: 1px solid red;");
}

#[test]
fn sass_has_no_semicolons() {
    assert_eq!(expand(Syntax::Sass, "m10").unwrap().plain(), "margin: 10px");
    assert_eq!(
        expand(Syntax::Scss, "m10").unwrap().plain(),
        "margin: 10px;"
    );
    assert_eq!(
        expand(Syntax::Less, "m10!").unwrap().plain(),
        "margin: 10px !important;"
    );
}

#[test]
fn what_is_not_a_declaration_does_not_expand() {
    for abbreviation in [
        "", "hello", "foo10", "m10-", "m#xyz", "ta:zz", "10", "#fff", "m(", "li:hover",
    ] {
        assert!(
            expand(Syntax::Css, abbreviation).is_err(),
            "{abbreviation:?} expanded"
        );
    }
}
