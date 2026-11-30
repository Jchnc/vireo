//! The settings file as the settings editor reads and writes it, by key.
//!
//! The file is kept as the text the person wrote, and a change touches only
//! the setting that changed: its comments, the order of its keys and whether it
//! writes `"editor": { "font_size": 14 }` or `"editor.font_size": 14` stay as
//! they were. Only values that differ from the defaults are written, and
//! everything else the file holds is left as it was. A folder's file is the
//! exception: it overrides the user's settings, not the defaults, so what it
//! sets is kept even when it equals a default.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::OnceLock;

use serde_json::Value;

use super::catalogue::SettingSpec;
use super::layers::{self, Layer, Origin};
use super::{Settings, edit};

/// What the text of a file that holds no settings is.
const BLANK: &str = "{}\n";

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
    lookup(defaults(), key).or_else(|| super::extension::default_of(key))
}

/// Whether two values are the same setting, counting `4` and `4.0` as one.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        _ => a == b,
    }
}

/// The contents of a settings file.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    /// The file's text, which a change edits in place.
    text: String,
    /// What the text sets, as far as it is in order.
    layer: Layer,
    /// Whether values equal to the default stay in the file: those of a
    /// folder's file, which override the user's settings.
    explicit: bool,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            text: BLANK.to_owned(),
            layer: Layer::default(),
            explicit: false,
        }
    }
}

impl Document {
    /// Reads a settings file; blank text is an empty file. The error is the
    /// one the editor reports when the file is saved: that it is not JSON.
    /// Keys that are not right do not stop the file from being read, and a
    /// change leaves them as they are.
    pub fn parse(text: &str) -> Result<Self, String> {
        Self::read(text, false)
    }

    /// Reads a folder's settings file: what it sets is kept in the file even
    /// when it equals a default, as it overrides the user's settings. Keys
    /// that are not settings, or that a folder may not set, are kept as they
    /// are rather than refused, as the window ignores them too.
    pub fn parse_folder(text: &str) -> Result<Self, String> {
        Self::read(text, true)
    }

    fn read(text: &str, explicit: bool) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Ok(Self {
                explicit,
                ..Self::default()
            });
        }
        let analysis = layers::analyze(text, Self::origin(explicit));
        match analysis.error() {
            Some(error) => Err(error),
            None => Ok(Self {
                text: text.to_owned(),
                layer: analysis.layer,
                explicit,
            }),
        }
    }

    fn origin(explicit: bool) -> Origin {
        if explicit {
            Origin::Folder
        } else {
            Origin::User
        }
    }

    /// Takes in the text a change made.
    fn changed(&mut self, text: String) {
        self.layer = layers::analyze(&text, Self::origin(self.explicit)).layer;
        self.text = text;
    }

    /// The value the file gives `spec`, or its default.
    pub fn value(&self, spec: &SettingSpec) -> Value {
        self.explicit(spec)
            .or_else(|| default_of(spec.key))
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// The value the file gives `spec`, when it gives one that is in order.
    pub fn explicit(&self, spec: &SettingSpec) -> Option<&Value> {
        self.layer.get(spec.key)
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
    pub fn set(&mut self, spec: &SettingSpec, value: &Value) {
        self.set_key(spec.key, value);
    }

    /// [`set`](Self::set) for a setting that has no entry in the catalogue, a list, by its dotted
    /// `key`.
    pub fn set_key(&mut self, key: &str, value: &Value) {
        let text = match default_of(key) {
            Some(default) if !self.explicit && same(value, default) => {
                edit::remove(&self.text, key)
            }
            _ => edit::set(&self.text, key, value),
        };
        self.changed(text);
    }

    /// Takes `spec` back to its default, or to the user's setting in a
    /// folder's file.
    pub fn reset(&mut self, spec: &SettingSpec) {
        let text = edit::remove(&self.text, spec.key);
        self.changed(text);
    }

    /// The file as text: the text that was read with the changes made to it.
    pub fn to_text(&self) -> String {
        self.text.clone()
    }
}

/// Writes `value` as the setting `spec` into the settings file at `path`,
/// which is created when there is none. The rest of the file is kept, comments
/// and all; a file that is not JSON is left alone and the error says where.
pub fn save_value(path: &Path, spec: &SettingSpec, value: &Value) -> Result<(), String> {
    save_key(path, spec.key, value)
}

/// [`save_value`] for a setting that has no entry in the catalogue, a list, by its dotted `key`.
pub fn save_key(path: &Path, key: &str, value: &Value) -> Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err.to_string()),
    };
    let mut document = Document::parse(&text)?;
    document.set_key(key, value);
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
        document.set(spec("editor.tab_size"), &json!(2));
        document.set(spec("files.auto_save"), &json!("after_delay"));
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
        document.set(spec("editor.tab_size"), &json!(4));
        assert_eq!(
            document.to_text(),
            "{ \"window\": { \"restore_session\": false } }"
        );
        document.reset(spec("window.restore_session"));
        assert_eq!(document.to_text(), "{}\n");
    }

    #[test]
    fn whole_and_fractional_spellings_of_a_default_are_one_value() {
        let mut document = Document::parse(r#"{ "editor": { "font_size": 14 } }"#).expect("valid");
        assert!(document.is_modified(spec("editor.font_size")));
        document.set(spec("editor.font_size"), &json!(0.0));
        assert_eq!(document.to_text(), "{}\n");
        // A size is whole: the value is left out, as a mistake in the file is,
        // and is not a setting the file has.
        let fractional = Document::parse(r#"{ "editor": { "tab_size": 4.5 } }"#).expect("read");
        assert!(!fractional.is_modified(spec("editor.tab_size")));
        assert!(fractional.explicit(spec("editor.tab_size")).is_none());
    }

    #[test]
    fn what_the_file_has_that_is_not_a_setting_is_kept() {
        // Unknown keys are mistakes the window reports, but writing a setting
        // must leave them where they are.
        let text = r#"{ "editor": { "tab_sise": 2, "tab_size": 8 }, "extra": [1, 2] }"#;
        let mut document = Document::parse(text).expect("read");
        document.set(spec("editor.tab_size"), &json!(4));
        document.set(spec("editor.breadcrumbs"), &json!(false));
        assert_eq!(
            document.to_text(),
            r#"{ "editor": { "tab_sise": 2, "breadcrumbs": false }, "extra": [1, 2] }"#
        );
    }

    #[test]
    fn a_folders_file_keeps_values_that_equal_the_default() {
        let mut document = Document::parse_folder("").expect("blank is empty");
        document.set(spec("editor.tab_size"), &json!(4));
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
        document.set(spec("editor.word_wrap"), &json!("on"));
        let written = document.to_text();
        // What the window ignores is left in the file.
        assert!(
            written.contains("tab_sise") && written.contains("zoom"),
            "{written}"
        );
        // The user's file reads the same text the same way.
        assert!(Document::parse(text).is_ok());
        assert!(Document::parse_folder("{ \"editor\": ").is_err());
        assert!(Document::parse_folder("[]").is_err());
    }

    #[test]
    fn a_byte_order_mark_does_not_stop_a_file_from_opening_and_stays() {
        let text = "\u{feff}{ \"editor\": { \"tab_size\": 2 } }";
        let mut user = Document::parse(text).expect("valid");
        assert!(user.is_modified(spec("editor.tab_size")));
        assert!(Document::parse_folder(text).is_ok());
        user.set(spec("editor.tab_size"), &json!(3));
        assert_eq!(
            user.to_text(),
            "\u{feff}{ \"editor\": { \"tab_size\": 3 } }"
        );
    }

    #[test]
    fn language_blocks_of_the_file_are_kept() {
        let text = r#"{ "[rust]": { "editor": { "tab_size": 2 } } }"#;
        let mut document = Document::parse(text).expect("valid");
        document.set(spec("editor.word_wrap"), &json!("on"));
        let written = document.to_text();
        assert!(written.contains("\"[rust]\""), "{written}");
        assert!(Document::parse(&written).is_ok());
        // The setting of the language is not the file's: it is not read as one.
        assert!(!document.is_modified(spec("editor.tab_size")));
    }

    #[test]
    fn only_a_file_that_is_not_json_is_refused() {
        assert!(Document::parse("{ \"editor\": ").is_err());
        assert!(Document::parse("[]").is_err());
        let err = Document::parse("{\n  // note\n  \"editor\" 1\n}").expect_err("not JSON");
        assert!(err.contains("at line 3 column"), "{err}");
        // A typo is a mistake the window reports, not one that locks the file.
        assert!(Document::parse(r#"{ "editor": { "tab_sise": 2 } }"#).is_ok());
    }

    #[test]
    fn a_dotted_or_commented_file_reads_and_keeps_its_form() {
        let text = "// mine\n{\n  \"window.zoom\": 1.5, // bigger\n  \"editor\": { \"minimap\": true },\n}\n";
        let mut document = Document::parse(text).expect("valid");
        assert_eq!(document.value(spec("window.zoom")), json!(1.5));
        assert!(document.is_modified(spec("editor.minimap")));
        document.set(spec("window.zoom"), &json!(1.2));
        document.set(spec("editor.tab_size"), &json!(2));
        assert_eq!(
            document.to_text(),
            "// mine\n{\n  \"window.zoom\": 1.2, // bigger\n  \"editor\": { \"minimap\": true, \"tab_size\": 2 },\n}\n"
        );
        // Back to the default, and the line goes with its comment.
        document.set(spec("window.zoom"), &json!(1.0));
        assert_eq!(
            document.to_text(),
            "// mine\n{\n  \"editor\": { \"minimap\": true, \"tab_size\": 2 },\n}\n"
        );
    }

    #[test]
    fn a_setting_with_a_wrong_value_is_replaced_by_the_new_one() {
        let mut document =
            Document::parse(r#"{ "editor.tab_size": "wide", "editor.minimap": true }"#)
                .expect("read");
        assert_eq!(document.value(spec("editor.tab_size")), json!(4));
        document.set(spec("editor.tab_size"), &json!(2));
        assert_eq!(
            document.to_text(),
            r#"{ "editor.tab_size": 2, "editor.minimap": true }"#
        );
        assert_eq!(document.value(spec("editor.tab_size")), json!(2));
    }

    #[test]
    fn saving_a_value_keeps_the_rest_of_the_file() {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("config").join("settings.json");
        let docs = spec("editor.completion_docs");

        // No file yet: it is created with that setting alone.
        save_value(&path, docs, &json!(false)).expect("saved");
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
        save_value(&path, docs, &json!(false)).expect("saved");
        let settings =
            Settings::parse(&std::fs::read_to_string(&path).expect("read")).expect("valid");
        assert_eq!(settings.editor.tab_size, 2);
        assert!(!settings.git.autofetch);
        assert!(!settings.editor.completion_docs);

        // The default is not written down: the key goes away.
        save_value(&path, docs, &json!(true)).expect("saved");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(!text.contains("completion_docs"), "{text}");
        assert!(text.contains("tab_size"), "{text}");
    }

    #[test]
    fn saving_a_value_leaves_comments_typos_and_the_way_keys_are_written() {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("settings.json");
        let before = "{\n  // my setup\n  \"editor.font_size\": 14, // readable\n  \"editr\": { \"tab_size\": 2 },\n  \"window.zoom\": 9,\n}\n";
        std::fs::write(&path, before).expect("written");
        save_value(&path, spec("editor.tab_size"), &json!(2)).expect("saved");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "{\n  // my setup\n  \"editor.font_size\": 14, // readable\n  \"editr\": { \"tab_size\": 2 },\n  \"window.zoom\": 9,\n  \"editor.tab_size\": 2,\n}\n"
        );
    }

    #[test]
    fn a_file_that_is_not_json_is_not_overwritten() {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("settings.json");
        let broken = "{ \"editor\": { \"tab_size\": } }";
        std::fs::write(&path, broken).expect("written");
        let err = save_value(&path, spec("editor.tab_size"), &json!(8)).expect_err("broken");
        assert!(err.contains("line 1"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), broken);
    }

    #[test]
    fn every_catalogue_value_survives_a_round_trip() {
        let mut document = Document::default();
        document.set(spec("editor.font_family"), &json!("Fira Code"));
        document.set(spec("editor.font_size"), &json!(13.5));
        document.set(spec("editor.line_height"), &json!(1.4));
        document.set(spec("editor.inlay_hints"), &json!("off"));
        let text = document.to_text();
        let settings = Settings::parse(&text).expect("the editor accepts it");
        assert_eq!(settings.editor.font_family, "Fira Code");
        assert!((settings.editor.font_size - 13.5).abs() < f32::EPSILON);
        assert!((settings.editor.line_height - 1.4).abs() < f32::EPSILON);
        assert!(!settings.editor.inlay_hints.is_on());
    }
}
