//! A settings file as one nested object, and a settings file made to hold
//! the settings of another object by editing its text in place.
//!
//! A file may write a setting nested, dotted or both, and the later member
//! wins: [`read`] settles that into one object, in which a setting is written
//! one way. [`apply`] goes the other way and changes only the settings that
//! differ, with the editor of [`super::edit`], so that the comments, the
//! order, the layout and the spelling of what stays are the person's own.
//!
//! A setting is what is not an object of settings: a value, a list, a language
//! block (`"[rust]"`), or an object that is not a section, such as a map of
//! patterns. A section is an object the defaults have, such as `editor`.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::document::default_of;
use super::edit;
use super::scan::scan;
use crate::jsonc::lenient_json;

/// Whether the members of the object at `path` are settings of their own:
/// a section of the settings, or a language block, whose members are settings
/// of the same sections.
fn is_section(path: &[String]) -> bool {
    let own: Vec<&str> = path
        .iter()
        .map(String::as_str)
        .filter(|part| !part.starts_with('['))
        .collect();
    own.is_empty()
        || matches!(
            default_of(&own.join(".")),
            Some(Value::Object(section)) if !section.is_empty()
        )
}

/// The settings `text` holds, nested whichever way each is written, and the
/// last of two members that name one setting kept. Text that is not an object
/// holds none.
pub(crate) fn read(text: &str) -> Map<String, Value> {
    let clean = lenient_json(text);
    let found = scan(&clean);
    let mut settings = Map::new();
    if !clean[found.root.clone()].starts_with('{') {
        return settings;
    }
    // Whether a member is in the value of a setting that is kept whole.
    let mut within = vec![false; found.members.len()];
    for (index, member) in found.members.iter().enumerate() {
        if member.parent.is_some_and(|parent| within[parent]) {
            within[index] = true;
            continue;
        }
        let section = clean[member.value.clone()].starts_with('{')
            && found.children(Some(index)).next().is_some()
            && is_section(&member.path);
        if section {
            continue;
        }
        within[index] = true;
        if let Ok(value) = serde_json::from_str(&clean[member.value.clone()]) {
            insert_at(&mut settings, &member.path, value);
        }
    }
    settings
}

/// Puts `value` at `path` in `object`, making the objects on the way.
pub(crate) fn insert_at(object: &mut Map<String, Value>, path: &[String], value: Value) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        object.insert(first.clone(), value);
        return;
    }
    let slot = object.entry(first.clone()).or_insert(Value::Null);
    if !slot.is_object() {
        *slot = Value::Object(Map::new());
    }
    if let Value::Object(inner) = slot {
        insert_at(inner, rest, value);
    }
}

/// The settings of `object` by their path: an object that is not a section
/// and a language block are one each.
fn settings_of(object: &Map<String, Value>) -> BTreeMap<Vec<String>, Value> {
    fn walk(
        path: &mut Vec<String>,
        object: &Map<String, Value>,
        into: &mut BTreeMap<Vec<String>, Value>,
    ) {
        for (key, value) in object {
            path.push(key.clone());
            match value {
                Value::Object(inner)
                    if !inner.is_empty() && !key.starts_with('[') && is_section(path) =>
                {
                    walk(path, inner, into);
                }
                other => {
                    into.insert(path.clone(), other.clone());
                }
            }
            path.pop();
        }
    }
    let mut settings = BTreeMap::new();
    walk(&mut Vec::new(), object, &mut settings);
    settings
}

/// The parts of a setting's path, as the editor takes them.
fn parts(path: &[String]) -> Vec<&str> {
    path.iter().map(String::as_str).collect()
}

/// `text` changed to hold `wanted`: what it sets differently is set where it
/// sets it, what it sets and `wanted` does not is removed, and the rest of the
/// text is left as it is. `text` must be an object, which the caller has
/// checked.
pub(crate) fn apply(text: &str, wanted: &Map<String, Value>) -> String {
    let have = settings_of(&read(text));
    let want = settings_of(wanted);
    let mut text = text.to_owned();
    for (path, value) in &want {
        if have.get(path) != Some(value) {
            text = edit::set_at(&text, &parts(path), value);
        }
    }
    for path in have.keys().filter(|path| !want.contains_key(*path)) {
        text = edit::remove_at(&text, &parts(path));
    }
    text
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn object(value: &Value) -> Map<String, Value> {
        value.as_object().cloned().expect("an object")
    }

    #[test]
    fn both_spellings_are_one_object_and_the_later_member_wins() {
        let text = "// mine\n{\n  \"editor.tab_size\": 8, // wide\n  \"editor\": { \"minimap\": true, \"tab_size\": 2 },\n  \"window.zoom\": 1.5,\n}\n";
        assert_eq!(
            Value::Object(read(text)),
            json!({ "editor": { "tab_size": 2, "minimap": true }, "window": { "zoom": 1.5 } })
        );
        let reversed = r#"{ "editor": { "tab_size": 2 }, "editor.tab_size": 8 }"#;
        assert_eq!(
            Value::Object(read(reversed)),
            json!({ "editor": { "tab_size": 8 } })
        );
    }

    #[test]
    fn language_blocks_and_unknown_objects_are_read_too() {
        let text = r#"{ "[rust]": { "editor.tab_size": 4, "editor": { "minimap": false } }, "mystery": { "a.b": 1 } }"#;
        assert_eq!(
            Value::Object(read(text)),
            json!({
                "[rust]": { "editor": { "tab_size": 4, "minimap": false } },
                "mystery": { "a.b": 1 },
            })
        );
        assert!(read("").is_empty());
        assert!(read("[1, 2]").is_empty());
    }

    #[test]
    fn a_changed_setting_is_set_where_the_file_has_it() {
        let text = "{\n  // wide tabs\n  \"editor.tab_size\": 8, // eight\n  \"git\": { \"autofetch\": true },\n}\n";
        let wanted = object(&json!({ "editor": { "tab_size": 2 }, "git": { "autofetch": true } }));
        assert_eq!(
            apply(text, &wanted),
            text.replace("\"editor.tab_size\": 8", "\"editor.tab_size\": 2")
        );
    }

    #[test]
    fn a_new_setting_is_written_the_way_the_file_writes_the_others() {
        let dotted = "{\n  // fonts\n  \"editor.font_size\": 14,\n  \"window.zoom\": 1.5\n}\n";
        let wanted = object(&json!({
            "editor": { "font_size": 14, "tab_size": 2 },
            "window": { "zoom": 1.5 },
        }));
        let written = apply(dotted, &wanted);
        assert_eq!(
            written,
            "{\n  // fonts\n  \"editor.font_size\": 14,\n  \"window.zoom\": 1.5,\n  \"editor.tab_size\": 2\n}\n"
        );
        // Written once, and read back as it was meant.
        assert_eq!(Value::Object(read(&written)), Value::Object(wanted));

        let nested = "{\n    \"editor\": { \"font_size\": 14 }\n}\n";
        assert_eq!(
            apply(
                nested,
                &object(&json!({ "editor": { "font_size": 14, "tab_size": 2 } }))
            ),
            "{\n    \"editor\": { \"font_size\": 14, \"tab_size\": 2 }\n}\n"
        );
    }

    #[test]
    fn a_setting_the_file_has_and_the_wanted_lack_is_removed_with_its_comment_kept_apart() {
        let text = "{\n  // keep\n  \"git\": { \"autofetch\": false },\n  \"editor\": {\n    \"tab_size\": 8, // eight\n    \"minimap\": true\n  }\n}\n";
        let wanted = object(&json!({ "editor": { "minimap": true } }));
        assert_eq!(
            apply(text, &wanted),
            "{\n  // keep\n  \"editor\": {\n    \"minimap\": true\n  }\n}\n"
        );
        assert_eq!(apply("{ \"window.zoom\": 1.5 }", &Map::new()), "{}\n");
    }

    #[test]
    fn a_file_that_holds_what_is_wanted_is_not_touched() {
        let text =
            "// mine\n{ \"editor.tab_size\": 2,\n  \"[rust]\": { \"editor.tab_size\": 4 } }\n";
        let wanted = object(&json!({
            "editor": { "tab_size": 2 },
            "[rust]": { "editor": { "tab_size": 4 } },
        }));
        assert_eq!(apply(text, &wanted), text);
    }

    #[test]
    fn a_language_block_is_set_whole_and_can_be_added() {
        let text = "{\n  \"[rust]\": { \"editor.tab_size\": 4 },\n  \"window.zoom\": 1.5\n}\n";
        let wanted = object(&json!({
            "window": { "zoom": 1.5 },
            "[rust]": { "editor": { "tab_size": 2 } },
            "[c.sharp]": { "editor": { "tab_size": 8 } },
        }));
        let written = apply(text, &wanted);
        assert!(written.contains("\"window.zoom\": 1.5"), "{written}");
        assert_eq!(Value::Object(read(&written)), Value::Object(wanted));
    }

    #[test]
    fn a_blank_file_becomes_the_wanted_settings() {
        let wanted = object(&json!({ "editor": { "tab_size": 2 } }));
        assert_eq!(
            apply("", &wanted),
            "{\n  \"editor\": {\n    \"tab_size\": 2\n  }\n}\n"
        );
        assert_eq!(read(&apply("", &wanted)), wanted);
    }
}
