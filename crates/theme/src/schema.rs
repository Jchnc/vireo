use schemars::schema_for;
use serde_json::{Value, json};

use crate::icon_theme::IconThemeFile;
use crate::theme::{SYNTAX_CLASSES, Theme};

/// JSON Schema of the theme file format, as pretty-printed JSON.
///
/// Every key is optional so that partial themes using `extends` validate.
pub fn json_schema() -> String {
    format!("{:#}", schema_value())
}

/// JSON Schema of the icon theme file format, as pretty-printed JSON.
///
/// # Panics
///
/// Never: a schema of plain data always serializes.
pub fn icon_theme_json_schema() -> String {
    let schema =
        serde_json::to_value(schema_for!(IconThemeFile)).expect("a schema is always serializable");
    format!("{schema:#}")
}

fn schema_value() -> Value {
    let mut schema =
        serde_json::to_value(schema_for!(Theme)).expect("a schema is always serializable");
    strip_required(&mut schema);
    schema["properties"]["syntax"]["properties"] = SYNTAX_CLASSES
        .iter()
        .map(|(class, description)| {
            let style = json!({ "$ref": "#/$defs/SyntaxStyle", "description": description });
            ((*class).to_owned(), style)
        })
        .collect();
    schema["properties"]["extends"] = json!({
        "type": "string",
        "description": "Name of a theme to inherit from; keys set here override it."
    });
    schema
}

fn strip_required(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.remove("required");
            map.values_mut().for_each(strip_required);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_required),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    // Resolved when the test runs: a path baked in at compile time goes stale
    // when checkouts in different directories share one target directory.
    fn schema_path() -> std::path::PathBuf {
        std::path::PathBuf::from(
            std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"),
        )
        .join("theme.schema.json")
    }

    #[test]
    fn committed_icon_theme_schema_is_up_to_date() {
        let path = schema_path().with_file_name("icon-theme.schema.json");
        let expected = format!(
            "{}
",
            icon_theme_json_schema()
        );
        if std::env::var_os("VIREO_UPDATE_SCHEMA").is_some() {
            fs::write(path, &expected).expect("schema file is writable");
            return;
        }
        let actual: Value =
            serde_json::from_str(&fs::read_to_string(path).expect("icon-theme.schema.json exists"))
                .expect("icon-theme.schema.json is valid JSON");
        let expected: Value = serde_json::from_str(&expected).expect("generated schema is JSON");
        assert!(
            actual == expected,
            "crates/theme/icon-theme.schema.json is stale; regenerate it with              `VIREO_UPDATE_SCHEMA=1 cargo test -p vireo-theme committed_icon_theme_schema_is_up_to_date`"
        );
    }

    #[test]
    fn committed_schema_is_up_to_date() {
        let expected = format!("{}\n", json_schema());
        if std::env::var_os("VIREO_UPDATE_SCHEMA").is_some() {
            fs::write(schema_path(), &expected).expect("schema file is writable");
            return;
        }
        // Compared as values: in a full workspace build, feature unification
        // switches serde_json to insertion order, which reorders the keys.
        let actual: Value = serde_json::from_str(
            &fs::read_to_string(schema_path()).expect("theme.schema.json exists"),
        )
        .expect("theme.schema.json is valid JSON");
        let expected: Value = serde_json::from_str(&expected).expect("generated schema is JSON");
        assert!(
            actual == expected,
            "crates/theme/theme.schema.json is stale; regenerate it with \
             `VIREO_UPDATE_SCHEMA=1 cargo test -p vireo-theme committed_schema_is_up_to_date`"
        );
    }
}
