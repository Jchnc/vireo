use schemars::schema_for;
use serde_json::{Value, json};

use crate::theme::Theme;

/// JSON Schema of the theme file format, as pretty-printed JSON.
///
/// Every key is optional so that partial themes using `extends` validate.
pub fn json_schema() -> String {
    format!("{:#}", schema_value())
}

fn schema_value() -> Value {
    let mut schema =
        serde_json::to_value(schema_for!(Theme)).expect("a schema is always serializable");
    strip_required(&mut schema);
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

    const SCHEMA_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/theme.schema.json");

    #[test]
    fn committed_schema_is_up_to_date() {
        let expected = format!("{}\n", json_schema());
        if std::env::var_os("VIREO_UPDATE_SCHEMA").is_some() {
            fs::write(SCHEMA_PATH, &expected).expect("schema file is writable");
            return;
        }
        // Compared as values: in a full workspace build, feature unification
        // switches serde_json to insertion order, which reorders the keys.
        let actual: Value = serde_json::from_str(
            &fs::read_to_string(SCHEMA_PATH).expect("theme.schema.json exists"),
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
