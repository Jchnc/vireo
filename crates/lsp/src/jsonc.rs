//! Reading the configuration files that are JSON with comments, such as `pyrightconfig.json` and
//! `.vscode/settings.json`, as the tools that read them do: with `//` and `/* */` comments and a
//! comma after the last entry, and with the escapes of JSON in the names of keys decoded.

use serde_json::Value;

/// The value `text` holds, `None` when it is not JSON with comments. A file with nothing in it
/// holds an empty object, as it is read as no settings.
#[must_use]
pub fn parse(text: &str) -> Option<Value> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let plain = without_trailing_commas(&without_comments(text)?);
    if plain.trim().is_empty() {
        return Some(Value::Object(serde_json::Map::new()));
    }
    serde_json::from_str(&plain).ok()
}

/// Whether some key of an object in `value`, at any depth, has a name that `wanted` accepts. A
/// name written with dots is also taken apart, as `"runtime.plugin"` and `"runtime": { "plugin" }`
/// are one setting.
#[must_use]
pub fn has_key(value: &Value, wanted: &dyn Fn(&str) -> bool) -> bool {
    match value {
        Value::Object(fields) => fields.iter().any(|(name, inner)| {
            name.split('.').any(wanted) || wanted(name) || has_key(inner, wanted)
        }),
        Value::Array(items) => items.iter().any(|item| has_key(item, wanted)),
        _ => false,
    }
}

/// `text` with its comments replaced by a space; `None` for a block comment that is not closed.
fn without_comments(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                out.push(ch);
                copy_string(&mut chars, &mut out);
            }
            '/' if chars.peek() == Some(&'/') => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = ' ';
                let mut closed = false;
                for next in chars.by_ref() {
                    if previous == '*' && next == '/' {
                        closed = true;
                        break;
                    }
                    previous = next;
                }
                if !closed {
                    return None;
                }
                out.push(' ');
            }
            _ => out.push(ch),
        }
    }
    Some(out)
}

/// What is left of a string after its opening quote, up to and with the closing one.
fn copy_string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, out: &mut String) {
    while let Some(ch) = chars.next() {
        out.push(ch);
        match ch {
            '\\' => {
                if let Some(escaped) = chars.next() {
                    out.push(escaped);
                }
            }
            '"' => return,
            _ => {}
        }
    }
}

/// `text` without the commas that are followed by nothing but the end of an object or an array.
fn without_trailing_commas(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                out.push(ch);
                copy_string(&mut chars, &mut out);
            }
            ',' => {
                let mut ahead = chars.clone();
                let next = ahead.find(|next| !next.is_whitespace());
                if !matches!(next, Some('}' | ']')) {
                    out.push(ch);
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn comments_and_trailing_commas_are_read_past() {
        let text = "\u{feff}{
  // the interpreter
  \"venv\": \".venv\", /* where */
  \"paths\": [\"a\", \"b\",],
  \"url\": \"http://example.com/*not a comment*/\",
}";
        assert_eq!(
            parse(text),
            Some(json!({
                "venv": ".venv",
                "paths": ["a", "b"],
                "url": "http://example.com/*not a comment*/"
            }))
        );
    }

    #[test]
    fn a_file_with_nothing_in_it_has_no_settings() {
        assert_eq!(parse(" \n"), Some(json!({})));
        assert_eq!(parse("// only a comment\n"), Some(json!({})));
    }

    #[test]
    fn text_that_is_not_json_is_not_read() {
        assert_eq!(parse("{ \"a\": "), None);
        assert_eq!(parse("{ /* open"), None);
        assert_eq!(parse("not json"), None);
    }

    #[test]
    fn the_escapes_in_the_name_of_a_key_are_decoded() {
        let value = parse(r#"{ "runtime.plugin": "p.lua" }"#).expect("read");
        assert!(has_key(&value, &|name| name == "plugin"));
    }

    #[test]
    fn a_key_is_found_at_any_depth_and_in_a_dotted_name() {
        let wanted = |name: &str| name == "plugin";
        assert!(has_key(
            &json!({ "a": { "b": [{ "plugin": 1 }] } }),
            &wanted
        ));
        assert!(has_key(&json!({ "Lua.runtime.plugin": 1 }), &wanted));
        assert!(!has_key(&json!({ "plugins": 1, "a": "plugin" }), &wanted));
    }
}
