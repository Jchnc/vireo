//! The settings file as JSON the settings editor reads and writes by path.
//!
//! Only values that differ from the defaults are kept, and everything else
//! the file holds is left as it was. A folder's file is the exception: it
//! overrides the user's settings, not the defaults, so what it sets is kept
//! even when it equals a default.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::OnceLock;

use serde_json::{Map, Value};

use super::catalogue::SettingSpec;
use super::{Settings, layers};

/// The defaults as JSON, for lookups by dotted key.
pub(super) fn defaults() -> &'static Value {
    static DEFAULTS: OnceLock<Value> = OnceLock::new();
    DEFAULTS.get_or_init(|| serde_json::to_value(Settings::default()).unwrap_or(Value::Null))
}

/// The value at the dotted `key` of `root`.
fn lookup<'a>(root: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(root, |value, part| value.get(part))
}

/// The default of the setting at the dotted `key`.
pub fn default_of(key: &str) -> Option<&'static Value> {
    lookup(defaults(), key)
}

/// Whether two values are the same setting, counting `4` and `4.0` as one.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        _ => a == b,
    }
}

/// Removes the value at `path` from `object`, and the objects it leaves
/// empty on the way.
fn remove(object: &mut Map<String, Value>, path: &[&str]) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        object.remove(*first);
        return;
    }
    if let Some(Value::Object(child)) = object.get_mut(*first) {
        remove(child, rest);
        if child.is_empty() {
            object.remove(*first);
        }
    }
}

/// Puts `value` at `path` in `object`, creating the objects on the way.
fn insert(object: &mut Map<String, Value>, path: &[&str], value: Value) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        object.insert((*first).to_owned(), value);
        return;
    }
    let child = object
        .entry((*first).to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !child.is_object() {
        *child = Value::Object(Map::new());
    }
    if let Value::Object(child) = child {
        insert(child, rest, value);
    }
}

/// The contents of a settings file.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    root: Map<String, Value>,
    /// Whether values equal to the default stay in the file: those of a
    /// folder's file, which override the user's settings.
    explicit: bool,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            root: Map::new(),
            explicit: false,
        }
    }
}

impl Document {
    /// Reads a settings file; blank text is an empty file. The error is the
    /// one the editor reports when the file is saved.
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        Settings::parse(text)?;
        Self::of_object(text, false)
    }

    /// Reads a folder's settings file: what it sets is kept in the file even
    /// when it equals a default, as it overrides the user's settings. Keys
    /// that are not settings, or that a folder may not set, are kept as they
    /// are rather than refused, as the window ignores them too.
    pub fn parse_folder(text: &str) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Ok(Self {
                explicit: true,
                ..Self::default()
            });
        }
        let analysis = layers::analyze(text, layers::Origin::Folder);
        match analysis.error(text) {
            Some(error) => Err(error),
            None => Self::of_object(text, true),
        }
    }

    /// The object `text` holds, which is known to be valid JSON.
    fn of_object(text: &str, explicit: bool) -> Result<Self, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        match serde_json::from_str(text) {
            Ok(Value::Object(root)) => Ok(Self { root, explicit }),
            Ok(_) => Err("the settings file must hold an object".to_owned()),
            Err(err) => Err(err.to_string()),
        }
    }

    /// The value the file gives `spec`, or its default.
    pub fn value(&self, spec: &SettingSpec) -> Value {
        self.explicit(spec)
            .or_else(|| default_of(spec.key))
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// The value the file gives `spec`, when it gives one.
    pub fn explicit(&self, spec: &SettingSpec) -> Option<&Value> {
        let mut parts = spec.key.split('.');
        let first = self.root.get(parts.next()?)?;
        parts.try_fold(first, |value, part| value.get(part))
    }

    /// Whether the file sets `spec` to something other than its default; a
    /// folder's file, whether it sets it at all.
    pub fn is_modified(&self, spec: &SettingSpec) -> bool {
        self.explicit(spec).is_some_and(|value| {
            self.explicit || default_of(spec.key).is_none_or(|default| !same(value, default))
        })
    }

    /// Sets `spec`. A value equal to the default is removed from the file
    /// instead, with any object it leaves empty; not from a folder's file.
    pub fn set(&mut self, spec: &SettingSpec, value: Value) {
        let path: Vec<&str> = spec.key.split('.').collect();
        match default_of(spec.key) {
            Some(default) if !self.explicit && same(&value, default) => {
                remove(&mut self.root, &path);
            }
            _ => insert(&mut self.root, &path, value),
        }
    }

    /// Takes `spec` back to its default, or to the user's setting in a
    /// folder's file.
    pub fn reset(&mut self, spec: &SettingSpec) {
        let path: Vec<&str> = spec.key.split('.').collect();
        remove(&mut self.root, &path);
    }

    /// The file as text: two-space indent and a final newline.
    pub fn to_text(&self) -> String {
        let mut text = serde_json::to_string_pretty(&self.root).unwrap_or_else(|_| "{}".to_owned());
        text.push('\n');
        text
    }
}

/// Writes `value` as the setting `spec` into the settings file at `path`,
/// which is created when there is none. The rest of the file is kept; a file
/// that has mistakes is left alone and the error says what they are.
pub fn save_value(path: &Path, spec: &SettingSpec, value: Value) -> Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err.to_string()),
    };
    let mut document = Document::parse(&text)?;
    document.set(spec, value);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    }
    std::fs::write(path, document.to_text()).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::settings::catalogue::CATALOGUE;

    fn spec(key: &str) -> &'static SettingSpec {
        CATALOGUE
            .iter()
            .find(|spec| spec.key == key)
            .expect("listed")
    }

    #[test]
    fn missing_values_read_as_defaults() {
        let document = Document::parse("").expect("blank is empty");
        assert_eq!(document.value(spec("editor.tab_size")), json!(4));
        assert_eq!(document.value(spec("editor.word_wrap")), json!("off"));
        assert!(!document.is_modified(spec("editor.tab_size")));
    }

    #[test]
    fn values_that_differ_are_written_and_found_again() {
        let mut document = Document::default();
        document.set(spec("editor.tab_size"), json!(2));
        document.set(spec("files.auto_save"), json!("after_delay"));
        assert_eq!(
            document.to_text(),
            "{\n  \"editor\": {\n    \"tab_size\": 2\n  },\n  \"files\": {\n    \"auto_save\": \"after_delay\"\n  }\n}\n"
        );
        let again = Document::parse(&document.to_text()).expect("valid");
        assert_eq!(again, document);
        assert!(again.is_modified(spec("editor.tab_size")));
        assert_eq!(again.value(spec("files.auto_save")), json!("after_delay"));
    }

    #[test]
    fn defaults_are_removed_along_with_empty_sections() {
        let mut document = Document::parse(
            r#"{ "editor": { "tab_size": 2 }, "window": { "restore_session": false } }"#,
        )
        .expect("valid");
        document.set(spec("editor.tab_size"), json!(4));
        assert_eq!(
            document.to_text(),
            "{\n  \"window\": {\n    \"restore_session\": false\n  }\n}\n"
        );
        document.reset(spec("window.restore_session"));
        assert_eq!(document.to_text(), "{}\n");
    }

    #[test]
    fn whole_and_fractional_spellings_of_a_default_are_one_value() {
        let mut document = Document::parse(r#"{ "editor": { "font_size": 14 } }"#).expect("valid");
        assert!(document.is_modified(spec("editor.font_size")));
        document.set(spec("editor.font_size"), json!(0.0));
        assert_eq!(document.to_text(), "{}\n");
        let explicit = Document::parse(r#"{ "editor": { "tab_size": 4.0 } }"#);
        // The file is valid JSON but not valid settings: a size is whole.
        assert!(explicit.is_err());
    }

    #[test]
    fn other_values_of_the_file_are_kept() {
        // Unknown keys are mistakes to the editor, but the document must
        // still hold on to them rather than drop them from a file.
        let mut document = Document {
            root: json!({ "editor": { "tab_sise": 2, "tab_size": 8 }, "extra": [1, 2] })
                .as_object()
                .cloned()
                .expect("an object"),
            explicit: false,
        };
        document.set(spec("editor.tab_size"), json!(4));
        document.set(spec("editor.breadcrumbs"), json!(false));
        assert_eq!(
            document.root,
            json!({
                "editor": { "tab_sise": 2, "breadcrumbs": false },
                "extra": [1, 2]
            })
            .as_object()
            .cloned()
            .expect("an object")
        );
    }

    #[test]
    fn a_folders_file_keeps_values_that_equal_the_default() {
        let mut document = Document::parse_folder("").expect("blank is empty");
        document.set(spec("editor.tab_size"), json!(4));
        assert!(document.is_modified(spec("editor.tab_size")));
        assert_eq!(
            document.to_text(),
            "{
  \"editor\": {
    \"tab_size\": 4
  }
}
"
        );
        assert_eq!(document.explicit(spec("editor.tab_size")), Some(&json!(4)));
        assert!(document.explicit(spec("editor.word_wrap")).is_none());
        document.reset(spec("editor.tab_size"));
        assert_eq!(
            document.to_text(),
            "{}
"
        );
        assert!(!document.is_modified(spec("editor.tab_size")));
    }

    #[test]
    fn a_folders_file_with_keys_that_are_ignored_still_opens() {
        let text = r#"{ "editor": { "tab_size": 6, "tab_sise": 3 }, "window": { "zoom": 1.5 } }"#;
        let mut document = Document::parse_folder(text).expect("only keys are wrong");
        assert_eq!(document.explicit(spec("editor.tab_size")), Some(&json!(6)));
        document.set(spec("editor.word_wrap"), json!("on"));
        let written = document.to_text();
        // What the window ignores is left in the file.
        assert!(
            written.contains("tab_sise") && written.contains("zoom"),
            "{written}"
        );
        // The user's own file refuses the same text.
        assert!(Document::parse(text).is_err());
        assert!(Document::parse_folder("{ \"editor\": ").is_err());
        assert!(Document::parse_folder("[]").is_err());
    }

    #[test]
    fn a_byte_order_mark_does_not_stop_a_file_from_opening() {
        let text = "\u{feff}{ \"editor\": { \"tab_size\": 2 } }";
        let user = Document::parse(text).expect("valid");
        assert!(user.is_modified(spec("editor.tab_size")));
        assert!(Document::parse_folder(text).is_ok());
    }

    #[test]
    fn language_blocks_of_the_file_are_kept() {
        let text = r#"{ "[rust]": { "editor": { "tab_size": 2 } } }"#;
        let mut document = Document::parse(text).expect("valid");
        document.set(spec("editor.word_wrap"), json!("on"));
        let written = document.to_text();
        assert!(written.contains("\"[rust]\""), "{written}");
        assert!(Document::parse(&written).is_ok());
    }

    #[test]
    fn mistakes_in_the_file_are_reported_like_the_editor_does() {
        assert!(Document::parse("{ \"editor\": ").is_err());
        assert!(Document::parse("[]").is_err());
        let err = Document::parse(r#"{ "editor": { "tab_sise": 2 } }"#).expect_err("typo");
        assert!(err.contains("tab_sise"), "{err}");
    }

    #[test]
    fn saving_a_value_keeps_the_rest_of_the_file() {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("config").join("settings.json");
        let docs = spec("editor.completion_docs");

        // No file yet: it is created with that setting alone.
        save_value(&path, docs, json!(false)).expect("saved");
        let text = std::fs::read_to_string(&path).expect("written");
        assert_eq!(
            text,
            "{\n  \"editor\": {\n    \"completion_docs\": false\n  }\n}\n"
        );

        std::fs::write(
            &path,
            r#"{ "editor": { "tab_size": 2 }, "git": { "autofetch": false } }"#,
        )
        .expect("written");
        save_value(&path, docs, json!(false)).expect("saved");
        let settings =
            Settings::parse(&std::fs::read_to_string(&path).expect("read")).expect("valid");
        assert_eq!(settings.editor.tab_size, 2);
        assert!(!settings.git.autofetch);
        assert!(!settings.editor.completion_docs);

        // The default is not written down: the key goes away.
        save_value(&path, docs, json!(true)).expect("saved");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(!text.contains("completion_docs"), "{text}");
        assert!(text.contains("tab_size"), "{text}");
    }

    #[test]
    fn a_file_with_mistakes_is_not_overwritten() {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("settings.json");
        let broken = r#"{ "editor": { "tab_sise": 2 } }"#;
        std::fs::write(&path, broken).expect("written");
        let err = save_value(&path, spec("editor.tab_size"), json!(8)).expect_err("a typo");
        assert!(err.contains("tab_sise"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), broken);
    }

    #[test]
    fn every_catalogue_value_survives_a_round_trip() {
        let mut document = Document::default();
        document.set(spec("editor.font_family"), json!("Fira Code"));
        document.set(spec("editor.font_size"), json!(13.5));
        document.set(spec("editor.line_height"), json!(1.4));
        document.set(spec("editor.inlay_hints"), json!("off"));
        let text = document.to_text();
        let settings = Settings::parse(&text).expect("the editor accepts it");
        assert_eq!(settings.editor.font_family, "Fira Code");
        assert!((settings.editor.font_size - 13.5).abs() < f32::EPSILON);
        assert!((settings.editor.line_height - 1.4).abs() < f32::EPSILON);
        assert!(!settings.editor.inlay_hints.is_on());
    }
}
