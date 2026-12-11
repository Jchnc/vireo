use crate::json::{format, to_value};
use crate::{Error, Options, TrailingCommas};

fn json(text: &str) -> String {
    format(text, false, &Options::default()).expect("formats")
}

fn jsonc_with(text: &str, commas: TrailingCommas) -> String {
    let options = Options {
        trailing_commas: commas,
        ..Options::default()
    };
    format(text, true, &options).expect("formats")
}

fn error(text: &str) -> String {
    format(text, true, &Options::default())
        .expect_err("does not parse")
        .to_string()
}

#[test]
fn gathers_what_fits_and_spreads_what_does_not() {
    assert_eq!(
        json(r#"{"a":1,"b":[1,2,3]}"#),
        "{ \"a\": 1, \"b\": [1, 2, 3] }\n"
    );
    assert_eq!(json("[\n1,\n2\n]"), "[1, 2]\n");
    let long = format!("[{}]", ["\"abcdefghij\""; 8].join(","));
    let formatted = json(&long);
    assert!(formatted.starts_with("[\n  \"abcdefghij\",\n"));
    assert_eq!(formatted.lines().count(), 10);
}

#[test]
fn an_object_that_was_open_stays_open() {
    assert_eq!(json("{\n\"a\": 1}"), "{\n  \"a\": 1\n}\n");
    assert_eq!(json("{\"a\": 1}"), "{ \"a\": 1 }\n");
}

#[test]
fn a_list_of_lists_stays_open_unless_it_was_flat() {
    assert_eq!(json("[[1],\n[2]]"), "[\n  [1],\n  [2]\n]\n");
    assert_eq!(json("[[1],[2]]"), "[[1], [2]]\n");
}

#[test]
fn trailing_commas_are_only_written_in_files_with_comments_that_take_them() {
    let text = "{\n  \"a\": [\n    1,\n    2,\n  ],\n  \"b\": {\n    \"c\": 1\n  }\n}";
    // Kept where they were, and nowhere else.
    assert_eq!(
        jsonc_with(text, TrailingCommas::Auto),
        "{\n  \"a\": [1, 2],\n  \"b\": {\n    \"c\": 1\n  }\n}\n"
    );
    assert_eq!(
        jsonc_with(text, TrailingCommas::All),
        "{\n  \"a\": [1, 2],\n  \"b\": {\n    \"c\": 1,\n  },\n}\n"
    );
    assert_eq!(
        jsonc_with(
            "{\n  \"a\": {\n    \"c\": 1,\n  },\n}",
            TrailingCommas::None
        ),
        "{\n  \"a\": {\n    \"c\": 1\n  }\n}\n"
    );
    // Plain JSON never has them, whatever was written.
    assert_eq!(
        json("{\n  \"a\": {\n    \"c\": 1,\n  },\n}"),
        "{\n  \"a\": {\n    \"c\": 1\n  }\n}\n"
    );
}

#[test]
fn keeps_every_comment_where_it_belongs() {
    let text = "// top\n{\n  // above\n  \"a\": 1, // beside\n  /* own */\n  \"b\": [ // open\n    1\n  ]\n} // end\n";
    assert_eq!(
        format(text, true, &Options::default()).expect("formats"),
        text
    );
}

#[test]
fn a_comment_between_a_key_and_its_value_moves_above_the_item() {
    assert_eq!(
        json("{ \"a\": /* why */ 1 }"),
        "{\n  /* why */\n  \"a\": 1\n}\n"
    );
}

#[test]
fn a_line_comment_forces_its_list_open() {
    assert_eq!(json("[1, // one\n2]"), "[\n  1, // one\n  2\n]\n");
}

#[test]
fn a_block_comment_of_several_lines_follows_the_indent() {
    let text = "{\n        /*\n         * a\n         */\n        \"a\": 1\n}";
    assert_eq!(json(text), "{\n  /*\n   * a\n   */\n  \"a\": 1\n}\n");
}

#[test]
fn blank_lines_between_items_stay_once() {
    assert_eq!(
        json("{\n\n\n\"a\": 1,\n\n\n\n\"b\": 2\n\n}"),
        "{\n  \"a\": 1,\n\n  \"b\": 2\n}\n"
    );
}

#[test]
fn empty_text_stays_empty_and_comments_alone_stay() {
    assert_eq!(json(""), "");
    assert_eq!(json("  \n\n"), "");
    assert_eq!(
        json("// nothing\n\n\n/* more */"),
        "// nothing\n\n/* more */\n"
    );
}

#[test]
fn refuses_what_is_not_json_and_says_where() {
    assert_eq!(
        error("{\n  \"a\": 1,\n  \"b\" 2\n}"),
        "syntax error at line 3, column 7: expected `:`, found `2`"
    );
    assert_eq!(
        error("[1, 2"),
        "syntax error at line 1, column 1: this list is never closed"
    );
    assert_eq!(
        error("{\"a\": }"),
        "syntax error at line 1, column 7: expected a value, found `}`"
    );
    assert_eq!(
        error("[1,, 2]"),
        "syntax error at line 1, column 4: expected a value, found `,`"
    );
    assert_eq!(
        error("{} {}"),
        "syntax error at line 1, column 4: expected the end of the file, found `{`"
    );
    assert!(error("[1, 'a']").contains("unexpected `'`"));
    assert!(error("{\"a\": NaN}").contains("unexpected `N`"));
    assert!(error("[\"\\x\"]").contains("escape"));
    assert!(error("{1: 2}").contains("expected a key"));
    assert!(error("[1}").contains("does not close"));
    assert!(error("/* open").contains("never ends"));
}

#[test]
fn refuses_what_nests_too_deeply() {
    let deep = format!("{}1{}", "[".repeat(300), "]".repeat(300));
    assert_eq!(
        format(&deep, false, &Options::default()),
        Err(Error::TooDeep)
    );
    let fine = format!("{}1{}", "[".repeat(100), "]".repeat(100));
    assert!(format(&fine, false, &Options::default()).is_ok());
}

#[test]
fn reads_config_files_with_comments_and_trailing_commas() {
    let value = to_value("// c\n{ \"a\": [1, 2,], /* x */ \"b\": \"t\\u0041\", }").expect("parses");
    assert_eq!(value["a"][1], 2);
    assert_eq!(value["b"], "tA");
}

#[test]
fn a_second_pass_changes_nothing() {
    let texts = [
        "{\"a\":[1,2,3],\"b\":{\"c\":[{\"d\":1},{\"e\":2}]}}",
        "// x\n[\n  1, // one\n  [2, 3],\n  /* y */ {\"k\": [ ]}\n]",
        "{\n  \"a\": 1,\n\n\n  \"b\": [\n    // none\n  ]\n}",
    ];
    for text in texts {
        let once = json(text);
        assert_eq!(json(&once), once, "{text}");
    }
}

#[test]
fn a_line_comment_never_takes_the_comment_after_it_onto_its_line() {
    // The second comment follows the comma, which stands on a line of its own: written beside
    // the first it would become a part of it.
    let text = "{\n  \"d\": [\n    1,\n    2 // after last\n ,  // dangling\n  ]\n}\n";
    assert_eq!(
        jsonc_with(text, TrailingCommas::Auto),
        "{\n  \"d\": [\n    1,\n    2, // after last\n    // dangling\n  ]\n}\n"
    );
    assert_eq!(
        jsonc_with("1 // one\n// two\n", TrailingCommas::Auto),
        "1 // one\n// two\n"
    );
}

#[test]
fn a_long_flat_list_is_measured_in_time_in_proportion_to_its_length() {
    let items = vec!["1"; 300_000].join(",");
    let options = Options {
        print_width: usize::MAX / 2,
        ..Options::default()
    };
    let started = std::time::Instant::now();
    let formatted = format(&format!("[{items}]"), false, &options).expect("formats");
    assert_eq!(formatted.lines().count(), 1);
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}
