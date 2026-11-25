//! Changes to the text of a settings file that leave the rest of it as the
//! person who wrote it had it: its comments, the order of its keys, its
//! indentation and line endings, and whether a setting is written nested or
//! dotted.
//!
//! The settings editor asks for one setting to be set or removed; nothing is
//! written here. The text must be JSON, which the caller has checked.

use serde_json::Value;

use super::scan::{Scan, scan};
use crate::jsonc::{blank_comments, cut_element, lenient_json};

/// What a file that is not there, or blank, starts as.
const BLANK: &str = "{}\n";

/// How a file is laid out, to lay out what is added to it the same way.
struct Style {
    /// What ends a line.
    eol: &'static str,
    /// One level of indentation.
    unit: String,
}

impl Style {
    fn of(text: &str, found: &Scan) -> Self {
        let unit = found
            .children(None)
            .find_map(|(_, member)| line_indent(text, member.key.start))
            .filter(|indent| !indent.is_empty())
            .unwrap_or("  ");
        Self {
            eol: if text.contains("\r\n") { "\r\n" } else { "\n" },
            unit: unit.to_owned(),
        }
    }
}

/// The whitespace the line of byte `at` starts with, when nothing but
/// whitespace comes before `at` on the line.
fn line_indent(text: &str, at: usize) -> Option<&str> {
    let start = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let before = &text[start..at];
    before.chars().all(char::is_whitespace).then_some(before)
}

/// A value as it is written in the file.
fn render(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned())
}

/// A string as it is written in the file, quotes included.
fn quoted(text: &str) -> String {
    render(&Value::String(text.to_owned()))
}

/// What a new member looks like, which depends on where it goes: laid out on
/// lines of their own with `Some(indent)`, or inside an object that is all on
/// one line with `None`.
type Make<'a> = &'a dyn Fn(Option<&str>) -> String;

/// `text` with the setting at the dotted `key` set to `value`: where the file
/// sets it already, as that member says; else beside the settings of its
/// section, or in a new member written the way the file writes its others.
pub(super) fn set(text: &str, key: &str, value: &Value) -> String {
    let parts: Vec<&str> = key.split('.').collect();
    set_at(text, &parts, value)
}

/// [`set`] for a setting named by its parts, which may hold a dot: a language
/// block, `"[c.sharp]"`, is one part.
pub(super) fn set_at(text: &str, parts: &[&str], value: &Value) -> String {
    let key = parts.join(".");
    let mut text = if text.trim().is_empty() {
        BLANK.to_owned()
    } else {
        text.to_owned()
    };
    let clean = lenient_json(&text);
    let found = scan(&clean);
    if !clean[found.root.clone()].starts_with('{') {
        return text;
    }
    if let Some(index) = found.last_named(parts) {
        text.replace_range(found.members[index].value.clone(), &render(value));
        return text;
    }
    let style = Style::of(&text, &found);
    let (leaf, section) = parts
        .split_last()
        .map_or((key.as_str(), &[][..]), |(leaf, rest)| (*leaf, rest));
    let host = (!section.is_empty())
        .then(|| {
            found.members.iter().rposition(|member| {
                member
                    .path
                    .iter()
                    .map(String::as_str)
                    .eq(section.iter().copied())
                    && clean[member.value.clone()].starts_with('{')
            })
        })
        .flatten();
    let dotted = found
        .children(None)
        .any(|(_, member)| member.path.len() > 1);
    match host {
        Some(host) => insert(&mut text, &clean, &found, Some(host), &style, &|_| {
            format!("{}: {}", quoted(leaf), render(value))
        }),
        None if section.is_empty() || dotted => {
            insert(&mut text, &clean, &found, None, &style, &|_| {
                format!("{}: {}", quoted(&key), render(value))
            });
        }
        None => insert(&mut text, &clean, &found, None, &style, &|indent| {
            let entry = format!("{}: {}", quoted(leaf), render(value));
            let section = quoted(&section.join("."));
            match indent {
                Some(indent) => format!(
                    "{section}: {{{eol}{indent}{unit}{entry}{eol}{indent}}}",
                    eol = style.eol,
                    unit = style.unit
                ),
                None => format!("{section}: {{ {entry} }}"),
            }
        }),
    }
    text
}

/// Adds the member `make` writes at the end of the object that `host` has as
/// its value, or of the root object.
fn insert(
    text: &mut String,
    clean: &str,
    found: &Scan,
    host: Option<usize>,
    style: &Style,
    make: Make<'_>,
) {
    let object = host.map_or_else(
        || found.root.clone(),
        |host| found.members[host].value.clone(),
    );
    let Some(close) = object
        .end
        .checked_sub(1)
        .filter(|&at| clean.as_bytes().get(at) == Some(&b'}'))
    else {
        return;
    };
    let Some((_, last)) = found.children(host).last() else {
        // An object that is written inside a line stays inside it.
        let outer = match host {
            None => Some(String::new()),
            Some(host) => line_indent(text, found.members[host].key.start).map(str::to_owned),
        };
        insert_into_empty(text, object.start + 1..close, outer.as_deref(), style, make);
        return;
    };
    let after = last.value.end;
    // The comma is looked for where the cleaning has not blanked it.
    let commented = blank_comments(text);
    let comma = commented[after..close]
        .find(|c: char| !c.is_whitespace())
        .map(|offset| after + offset)
        .filter(|&at| commented.as_bytes()[at] == b',');
    let indent = line_indent(text, last.key.start).map(str::to_owned);
    match indent {
        Some(indent) if text[after..close].contains('\n') => {
            // On a line of its own after the last member, and after the
            // comment that member may have been given.
            let from = comma.map_or(after, |at| at + 1);
            let mut at = text[from..close]
                .find('\n')
                .map_or(close, |newline| from + newline);
            if text[..at].ends_with('\r') {
                at -= 1;
            }
            let trailing = if comma.is_some() { "," } else { "" };
            let piece = format!("{}{indent}{}{trailing}", style.eol, make(Some(&indent)));
            text.insert_str(at, &piece);
            if comma.is_none() {
                text.insert(after, ',');
            }
        }
        _ => match comma {
            Some(at) => text.insert_str(at + 1, &format!(" {},", make(None))),
            None => text.insert_str(after, &format!(", {}", make(None))),
        },
    }
}

/// Adds the member `make` writes to an object that has no members: `body` is
/// the text between its braces.
fn insert_into_empty(
    text: &mut String,
    body: std::ops::Range<usize>,
    outer: Option<&str>,
    style: &Style,
    make: Make<'_>,
) {
    let Some(outer) = outer else {
        if text[body.clone()].trim().is_empty() {
            text.replace_range(body, &format!(" {} ", make(None)));
        }
        return;
    };
    let indent = format!("{outer}{}", style.unit);
    if text[body.clone()].trim().is_empty() {
        let piece = format!(
            "{eol}{indent}{}{eol}{outer}",
            make(Some(&indent)),
            eol = style.eol
        );
        text.replace_range(body, &piece);
        return;
    }
    // Only comments are in it: the member goes after them.
    let close = body.end;
    let line = text[..close].rfind('\n').map_or(0, |newline| newline + 1);
    if text[line..close].trim().is_empty() {
        text.insert_str(
            line,
            &format!("{indent}{}{}", make(Some(&indent)), style.eol),
        );
    } else {
        text.insert_str(close, &format!(" {} ", make(None)));
    }
}

/// `text` without the setting at the dotted `key`, wherever the file sets it,
/// and without the objects that leaves empty.
pub(super) fn remove(text: &str, key: &str) -> String {
    let parts: Vec<&str> = key.split('.').collect();
    remove_at(text, &parts)
}

/// [`remove`] for a setting named by its parts.
pub(super) fn remove_at(text: &str, parts: &[&str]) -> String {
    let mut text = text.to_owned();
    loop {
        let found = scan(&lenient_json(&text));
        let Some(index) = found.last_named(parts) else {
            break;
        };
        let mut parent = found.members[index]
            .parent
            .map(|parent| found.members[parent].key.start);
        cut_element(&mut text, &found.members[index].span());
        // The sections it was the last of go as well, when nothing else is in
        // them, comments included.
        while let Some(start) = parent {
            let found = scan(&lenient_json(&text));
            let Some(member) = found
                .members
                .iter()
                .find(|member| member.key.start == start)
            else {
                break;
            };
            let inner = member.value.start + 1..member.value.end.saturating_sub(1);
            if !text.get(inner).is_some_and(|inner| inner.trim().is_empty()) {
                break;
            }
            parent = member.parent.map(|parent| found.members[parent].key.start);
            cut_element(&mut text, &member.span());
        }
    }
    // A file that holds nothing any more is written as an empty one.
    if text.chars().filter(|c| !c.is_whitespace()).eq("{}".chars()) {
        return BLANK.to_owned();
    }
    text
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_blank_file_starts_as_an_object_with_the_new_section() {
        assert_eq!(
            set("", "editor.tab_size", &json!(2)),
            "{\n  \"editor\": {\n    \"tab_size\": 2\n  }\n}\n"
        );
        assert_eq!(
            set("  \n", "window.zoom", &json!(1.5)),
            "{\n  \"window\": {\n    \"zoom\": 1.5\n  }\n}\n"
        );
    }

    #[test]
    fn a_setting_the_file_has_is_replaced_in_place_in_either_spelling() {
        let text = "{\n  // wide tabs\n  \"editor\": { \"tab_size\": 8, /* keep */ \"minimap\": true },\n  \"window.zoom\": 1.2, // bigger\n}\n";
        assert_eq!(
            set(text, "editor.tab_size", &json!(2)),
            text.replace("\"tab_size\": 8", "\"tab_size\": 2")
        );
        assert_eq!(
            set(text, "window.zoom", &json!(1.5)),
            text.replace("1.2", "1.5")
        );
    }

    #[test]
    fn the_later_of_two_members_is_the_one_replaced() {
        let text = r#"{ "editor": { "tab_size": 2 }, "editor.tab_size": 8 }"#;
        assert_eq!(
            set(text, "editor.tab_size", &json!(4)),
            r#"{ "editor": { "tab_size": 2 }, "editor.tab_size": 4 }"#
        );
    }

    #[test]
    fn a_new_setting_joins_its_section_and_keeps_the_comments() {
        let text = "{\n  \"editor\": {\n    \"tab_size\": 8, // eight\n    \"minimap\": true\n  },\n  \"git\": {}\n}\n";
        assert_eq!(
            set(text, "editor.word_wrap", &json!("on")),
            "{\n  \"editor\": {\n    \"tab_size\": 8, // eight\n    \"minimap\": true,\n    \"word_wrap\": \"on\"\n  },\n  \"git\": {}\n}\n"
        );
        assert_eq!(
            set(text, "git.autofetch", &json!(false)),
            text.replace("\"git\": {}", "\"git\": {\n    \"autofetch\": false\n  }")
        );
    }

    #[test]
    fn a_trailing_comma_and_a_comment_after_the_last_member_stay_where_they_are() {
        let text = "{\n  \"editor\": {\n    \"tab_size\": 8, // eight\n  },\n}\n";
        assert_eq!(
            set(text, "editor.minimap", &json!(true)),
            "{\n  \"editor\": {\n    \"tab_size\": 8, // eight\n    \"minimap\": true,\n  },\n}\n"
        );
    }

    #[test]
    fn a_file_that_writes_dotted_keys_gets_a_dotted_key() {
        let text = "{\n  \"window.zoom\": 1.5,\n  // fonts\n  \"editor.font_size\": 14\n}\n";
        assert_eq!(
            set(text, "editor.tab_size", &json!(2)),
            "{\n  \"window.zoom\": 1.5,\n  // fonts\n  \"editor.font_size\": 14,\n  \"editor.tab_size\": 2\n}\n"
        );
        // The section of a new setting that the file has nested is used.
        let mixed = "{\n  \"window.zoom\": 1.5,\n  \"editor\": {\n    \"minimap\": true\n  }\n}\n";
        assert_eq!(
            set(mixed, "editor.tab_size", &json!(2)),
            "{\n  \"window.zoom\": 1.5,\n  \"editor\": {\n    \"minimap\": true,\n    \"tab_size\": 2\n  }\n}\n"
        );
    }

    #[test]
    fn a_file_that_writes_sections_gets_a_section() {
        let text = "{\n    \"editor\": { \"tab_size\": 8 }\n}\n";
        assert_eq!(
            set(text, "files.format_on_save", &json!(true)),
            "{\n    \"editor\": { \"tab_size\": 8 },\n    \"files\": {\n        \"format_on_save\": true\n    }\n}\n"
        );
    }

    #[test]
    fn objects_on_one_line_stay_on_one_line() {
        assert_eq!(
            set(
                r#"{ "editor": { "tab_size": 8 } }"#,
                "editor.minimap",
                &json!(true)
            ),
            r#"{ "editor": { "tab_size": 8, "minimap": true } }"#
        );
        assert_eq!(
            set(
                r#"{ "editor": { "tab_size": 8 } }"#,
                "git.autofetch",
                &json!(false)
            ),
            r#"{ "editor": { "tab_size": 8 }, "git": { "autofetch": false } }"#
        );
        assert_eq!(
            set("{\"editor\":{}}", "editor.minimap", &json!(true)),
            "{\"editor\":{ \"minimap\": true }}"
        );
    }

    #[test]
    fn an_object_with_only_comments_keeps_them() {
        let text = "{\n  // Add settings here.\n}\n";
        assert_eq!(
            set(text, "window.zoom", &json!(1.5)),
            "{\n  // Add settings here.\n  \"window\": {\n    \"zoom\": 1.5\n  }\n}\n"
        );
    }

    #[test]
    fn crlf_files_and_tab_indents_are_kept() {
        let text = "{\r\n\t\"editor\": {\r\n\t\t\"tab_size\": 8\r\n\t}\r\n}\r\n";
        assert_eq!(
            set(text, "editor.minimap", &json!(true)),
            "{\r\n\t\"editor\": {\r\n\t\t\"tab_size\": 8,\r\n\t\t\"minimap\": true\r\n\t}\r\n}\r\n"
        );
        assert_eq!(
            set(text, "git.autofetch", &json!(false)),
            "{\r\n\t\"editor\": {\r\n\t\t\"tab_size\": 8\r\n\t},\r\n\t\"git\": {\r\n\t\t\"autofetch\": false\r\n\t}\r\n}\r\n"
        );
    }

    #[test]
    fn a_byte_order_mark_and_the_comments_before_the_object_stay() {
        let text = "\u{feff}// mine\n{}\n";
        assert_eq!(
            set(text, "window.zoom", &json!(1.5)),
            "\u{feff}// mine\n{\n  \"window\": {\n    \"zoom\": 1.5\n  }\n}\n"
        );
    }

    #[test]
    fn removing_a_setting_takes_its_line_and_comment_and_the_sections_it_empties() {
        let text = "{\n  // keep\n  \"git\": { \"autofetch\": false },\n  \"editor\": {\n    \"tab_size\": 8, // eight\n    \"minimap\": true\n  },\n  \"window.zoom\": 1.5\n}\n";
        assert_eq!(
            remove(text, "editor.tab_size"),
            "{\n  // keep\n  \"git\": { \"autofetch\": false },\n  \"editor\": {\n    \"minimap\": true\n  },\n  \"window.zoom\": 1.5\n}\n"
        );
        assert_eq!(
            remove(text, "window.zoom"),
            "{\n  // keep\n  \"git\": { \"autofetch\": false },\n  \"editor\": {\n    \"tab_size\": 8, // eight\n    \"minimap\": true\n  }\n}\n"
        );
        assert_eq!(
            remove(text, "git.autofetch"),
            "{\n  // keep\n  \"editor\": {\n    \"tab_size\": 8, // eight\n    \"minimap\": true\n  },\n  \"window.zoom\": 1.5\n}\n"
        );
    }

    #[test]
    fn removing_takes_every_member_that_sets_the_key_so_that_none_comes_back() {
        let text = r#"{ "editor": { "tab_size": 2, "minimap": true }, "editor.tab_size": 8 }"#;
        assert_eq!(
            remove(text, "editor.tab_size"),
            r#"{ "editor": { "minimap": true } }"#
        );
    }

    #[test]
    fn removing_the_last_setting_leaves_an_empty_file_unless_there_are_comments() {
        assert_eq!(
            remove(
                "{\n  \"window\": {\n    \"zoom\": 1.5\n  }\n}\n",
                "window.zoom"
            ),
            "{}\n"
        );
        assert_eq!(
            remove("// mine\n{\n  \"window.zoom\": 1.5\n}\n", "window.zoom"),
            "// mine\n{\n}\n"
        );
        // Another section's settings and a setting that is not there are left alone.
        let text = "{\n  \"git\": { \"autofetch\": false }\n}\n";
        assert_eq!(remove(text, "window.zoom"), text);
    }

    #[test]
    fn a_section_that_holds_a_comment_is_not_removed_with_its_last_setting() {
        let text = "{\n  \"editor\": {\n    // my own\n    \"tab_size\": 8\n  }\n}\n";
        assert_eq!(
            remove(text, "editor.tab_size"),
            "{\n  \"editor\": {\n    // my own\n  }\n}\n"
        );
    }

    #[test]
    fn what_is_written_reads_back() {
        let mut text = String::new();
        for (key, value) in [
            ("editor.tab_size", json!(2)),
            ("editor.font_family", json!("Fira \"Code\"")),
            ("window.zoom", json!(1.25)),
            ("files.format_on_save", json!(true)),
        ] {
            text = set(&text, key, &value);
        }
        let read = super::super::layers::analyze(&text, super::super::layers::Origin::User);
        assert!(read.problems.is_empty(), "{:?}", read.problems);
        assert_eq!(
            read.layer.get("editor.font_family"),
            Some(&json!("Fira \"Code\""))
        );
        assert_eq!(read.layer.get("window.zoom"), Some(&json!(1.25)));
    }
}
