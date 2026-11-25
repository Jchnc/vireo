//! The formatters through their public functions: what they refuse, what they keep and how
//! the changes they make can be taken a part at a time.

use vireo_format::{
    Error, Indent, Language, Options, Quotes, Semicolons, TrailingCommas, changes_in, diff, edits,
    format, format_changes,
};

fn js(text: &str) -> String {
    format(Language::JavaScript, text, &Options::default()).expect("formats")
}

#[test]
fn a_file_with_a_syntax_error_is_refused_with_its_place() {
    let cases = [
        (Language::JavaScript, "const a = ;\n"),
        (Language::TypeScript, "let x: = 1;\n"),
        (Language::Css, "a { color: red\n"),
        (Language::Json, "{ \"a\": }"),
        (Language::Xml, "<a><b></a>"),
        (
            Language::Yaml,
            "a: [1, 2
b: {
",
        ),
        (
            Language::Toml,
            "[a
b = 
",
        ),
    ];
    for (language, text) in cases {
        match format(language, text, &Options::default()) {
            Err(Error::Syntax { line, column, .. }) => {
                assert!(line >= 1 && column >= 1, "{language:?}");
            }
            other => panic!("{language:?} should refuse {text:?}, got {other:?}"),
        }
    }
    let Err(Error::Syntax { line, .. }) = format(
        Language::JavaScript,
        "let a = 1;\nlet b = 2;\nlet c = ;\n",
        &Options::default(),
    ) else {
        panic!("should refuse");
    };
    assert_eq!(line, 3);
}

#[test]
fn comments_directives_and_templates_survive() {
    let text = "#!/usr/bin/env node\n'use strict'\n// a\nconst t = `a\n   ${ x }\n  b`\n/* b */ foo( /* c */ 1 )\n";
    let formatted = js(text);
    assert!(formatted.starts_with("#!/usr/bin/env node\n\"use strict\";\n// a\n"));
    assert!(formatted.contains("`a\n   ${x}\n  b`"));
    assert!(formatted.contains("/* b */ foo(/* c */ 1);"));
}

#[test]
fn jsx_in_a_javascript_file_formats() {
    let formatted = js("const a = <div   className='x'>{b}</div>\n");
    assert_eq!(formatted, "const a = <div className=\"x\">{b}</div>;\n");
}

#[test]
fn leaving_semicolons_out_adds_them_where_they_are_needed() {
    let options = Options {
        semicolons: Semicolons::AsNeeded,
        ..Options::default()
    };
    let formatted = format(
        Language::JavaScript,
        "const a = 1;\n[1, 2].forEach(f);\n`x`.length;\n(async () => {})();\n",
        &options,
    )
    .expect("formats");
    assert_eq!(
        formatted,
        "const a = 1\n;[1, 2].forEach(f)\n;`x`.length\n;(async () => {})()\n"
    );
}

#[test]
fn quotes_follow_the_option_without_escaping_more() {
    let options = Options {
        quotes: Quotes::Single,
        ..Options::default()
    };
    let formatted = format(
        Language::JavaScript,
        "a(\"x\", \"it's\", 'say \"hi\"');\n",
        &options,
    )
    .expect("formats");
    assert_eq!(formatted, "a('x', \"it's\", 'say \"hi\"');\n");
}

#[test]
fn trailing_commas_follow_the_option() {
    let text = "f(\n  argumentNumberOne,\n  argumentNumberTwo,\n  argumentNumberThree,\n  argumentNumberFour,\n  five\n);\nconst o = { a: 1,\n b: 2 };\n";
    let with = |commas| {
        let options = Options {
            trailing_commas: commas,
            print_width: 40,
            ..Options::default()
        };
        format(Language::JavaScript, text, &options).expect("formats")
    };
    assert!(with(TrailingCommas::All).contains("five,\n);"));
    assert!(!with(TrailingCommas::Es5).contains("five,\n);"));
    assert!(!with(TrailingCommas::None).contains(",\n)"));
}

#[test]
fn tabs_and_widths_follow_the_options() {
    let options = Options {
        indent: Indent::Tabs,
        print_width: 100,
        ..Options::default()
    };
    let formatted = format(Language::Css, "a{b:c;d:e}", &options).expect("formats");
    assert_eq!(formatted, "a {\n\tb: c;\n\td: e;\n}\n");
}

#[test]
fn markdown_keeps_front_matter_and_code() {
    let text = "---\ntitle: x\nlist: [1,2]\n---\n# Title\n\n```js\nconst   a=1\n```\n";
    let formatted = format(Language::Markdown, text, &Options::default()).expect("formats");
    assert_eq!(
        formatted,
        "---
title: x
list: [1,2]
---

# Title

```js
const   a=1
```
"
    );
    let toml = "+++\na = 1\n+++\n\n#   Heading\n";
    assert_eq!(
        format(Language::Markdown, toml, &Options::default()).expect("formats"),
        "+++\na = 1\n+++\n\n# Heading\n"
    );
}

#[test]
fn every_language_formats_what_it_was_given_twice_the_same() {
    let samples = [
        (Language::Xml, "<a><b x=\"1\"/>text<c>\n  t\n</c></a>"),
        (Language::Json, "{\"a\":[1,2,{\"b\":null}],\"c\":\"d\"}"),
        (Language::Jsonc, "{ // x\n \"a\": [1,\n 2,], }"),
        (Language::JavaScript, "if(a){b()}else{c()}"),
        (Language::TypeScript, "enum A{B,C}\nlet x:number|string"),
        (Language::Tsx, "const a=<A<number> b={1}/>"),
        (Language::Css, "@media (min-width:1px){a{b:c}}"),
        (Language::Html, "<ul><li>a</li><li>b</li></ul>"),
        (Language::Markdown, "* a\n* b\n\n1) c\n"),
    ];
    for (language, text) in samples {
        let options = Options::default();
        let once = format(language, text, &options).expect("formats");
        let twice = format(language, &once, &options).expect("formats again");
        assert_eq!(once, twice, "{language:?}");
    }
}

#[test]
fn nothing_changes_in_a_file_that_is_formatted() {
    let text = "{\n  \"a\": 1\n}\n";
    assert_eq!(
        format_changes(Language::Json, text, &Options::default()).expect("formats"),
        Vec::new()
    );
}

#[test]
fn a_selection_formats_only_the_lines_it_touches() {
    let css = "a{b:c}
d {
  e: f;
}
g{h:i}
";
    let changes = format_changes(Language::Css, css, &Options::default()).expect("formats");
    assert_eq!(changes.len(), 2);
    let apply = |changes: &[vireo_format::Change]| {
        let mut result = css.to_owned();
        for edit in edits(changes).collect::<Vec<_>>().into_iter().rev() {
            result.replace_range(edit.range.clone(), &edit.text);
        }
        result
    };
    // The first line only: the last is left as it is.
    let first = changes_in(changes.clone(), &(0..3));
    assert_eq!(
        apply(&first),
        "a {
  b: c;
}
d {
  e: f;
}
g{h:i}
"
    );
    // A cursor in the last line takes that line's change.
    let last = changes_in(changes.clone(), &(css.len() - 3..css.len() - 3));
    assert_eq!(
        apply(&last),
        "a{b:c}
d {
  e: f;
}
g {
  h: i;
}
"
    );
    // Between them, where nothing needs formatting, nothing changes.
    assert_eq!(changes_in(changes, &(8..14)), Vec::new());
}

#[test]
fn changes_apply_to_the_text_they_came_from() {
    let old = "a{b:c}\n\n\nd{e:f}";
    let new = format(Language::Css, old, &Options::default()).expect("formats");
    let mut result = old.to_owned();
    for edit in edits(&diff(old, &new))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        result.replace_range(edit.range.clone(), &edit.text);
    }
    assert_eq!(result, new);
}
