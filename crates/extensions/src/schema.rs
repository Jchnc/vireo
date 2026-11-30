//! The JSON Schema of `extension.toml`.
//!
//! It is generated from the manifest types, so the keys, their documentation
//! and their values are the ones [`Manifest`](crate::Manifest) reads. Editors
//! use it for completion, hover and validation of the manifest.

use schemars::schema_for;
use serde_json::Value;

use crate::manifest::Manifest;

/// File name the schema is written under, beside the manifest of a new
/// extension. The manifest points to it with `#:schema ./extension.schema.json`.
pub const SCHEMA_FILE: &str = "extension.schema.json";

/// JSON Schema of `extension.toml`, as pretty-printed JSON.
///
/// # Panics
///
/// Never: a schema of plain data always serializes.
pub fn json_schema() -> String {
    let mut schema = serde_json::to_value(schema_for!(Manifest)).expect("a schema serializes");
    drop_null(&mut schema);
    name_values(&mut schema);
    format!("{schema:#}")
}

/// Starts the description of each value of a closed set with the value: an editor lists the
/// descriptions of all of them in one popup, which says nothing when it does not tell which is which.
fn name_values(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for key in ["oneOf", "anyOf"] {
                let Some(Value::Array(options)) = map.get_mut(key) else {
                    continue;
                };
                for option in options {
                    let named = option["const"]
                        .as_str()
                        .zip(option["description"].as_str())
                        .map(|(name, text)| format!("`{name}`: {text}"));
                    if let Some(text) = named {
                        option["description"] = text.into();
                    }
                }
            }
            map.values_mut().for_each(name_values);
        }
        Value::Array(items) => items.iter_mut().for_each(name_values),
        _ => {}
    }
}

/// Removes what only a JSON document could use: TOML has no null, so an
/// optional key is a key that may be left out, not one that may be null.
fn drop_null(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.values_mut().for_each(drop_null);
            if map.get("default").is_some_and(Value::is_null) {
                map.remove("default");
            }
            if let Some(Value::Array(types)) = map.get_mut("type") {
                types.retain(|kind| kind != "null");
                if let [only] = types.as_slice() {
                    let only = only.clone();
                    map.insert("type".to_owned(), only);
                }
            }
            if let Some(Value::Array(options)) = map.get_mut("anyOf") {
                options.retain(|option| option["type"] != "null");
                if let [only] = options.as_slice() {
                    let only = only.clone();
                    map.remove("anyOf");
                    if let Value::Object(only) = only {
                        for (key, value) in only {
                            map.entry(key).or_insert(value);
                        }
                    }
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(drop_null),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use serde_json::Value;

    use super::*;

    fn schema() -> Value {
        serde_json::from_str(&json_schema()).expect("the schema is JSON")
    }

    #[test]
    fn committed_schema_is_up_to_date() {
        // Resolved when the test runs: a path baked in at compile time goes
        // stale when checkouts in different directories share a target directory.
        let path = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it"))
            .join(SCHEMA_FILE);
        if std::env::var_os("VIREO_UPDATE_SCHEMA").is_some() {
            fs::write(&path, format!("{}\n", json_schema())).expect("schema file is writable");
            return;
        }
        // Compared as values: in a full workspace build, feature unification
        // switches serde_json to insertion order, which reorders the keys.
        let committed: Value =
            serde_json::from_str(&fs::read_to_string(path).expect("extension.schema.json exists"))
                .expect("extension.schema.json is valid JSON");
        assert!(
            committed == schema(),
            "crates/extensions/extension.schema.json is stale; regenerate it with \
             `VIREO_UPDATE_SCHEMA=1 cargo test -p vireo-extensions committed_schema_is_up_to_date`"
        );
    }

    /// The keys the manifest reads in the table that `table` opens (`""` for
    /// the top level), which serde lists when it meets one it does not know.
    fn keys_read_in(table: &str) -> Vec<String> {
        let header = if table.is_empty() {
            String::new()
        } else {
            format!("[[{table}]]\n")
        };
        let source =
            format!("id = \"a.b\"\nname = \"A\"\nversion = \"1.0.0\"\n{header}bogus = 1\n");
        let message = match Manifest::parse(&source, Path::new("extension.toml")) {
            Err(crate::ExtensionError::Manifest { message, .. }) => message,
            other => panic!("`bogus` is accepted in `{table}`: {other:?}"),
        };
        let (_, list) = message
            .split_once("expected ")
            .unwrap_or_else(|| panic!("no list of keys in {message:?}"));
        list.split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect()
    }

    fn property_names(schema: &Value) -> Vec<String> {
        let mut names: Vec<String> = schema["properties"]
            .as_object()
            .map(|properties| properties.keys().cloned().collect())
            .unwrap_or_default();
        names.sort();
        names
    }

    fn sorted(mut names: Vec<String>) -> Vec<String> {
        names.sort();
        names
    }

    #[test]
    fn the_schema_has_every_key_the_manifest_reads() {
        let schema = schema();
        assert_eq!(
            property_names(&schema),
            sorted(keys_read_in("")),
            "keys of the top level"
        );
        for (key, property) in schema["properties"].as_object().expect("properties") {
            // A list of tables is an array whose items are a definition.
            let Some(reference) = property["items"]["$ref"].as_str() else {
                continue;
            };
            let name = reference.rsplit('/').next().expect("a definition name");
            assert_eq!(
                property_names(&schema["$defs"][name]),
                sorted(keys_read_in(key)),
                "keys of [[{key}]]"
            );
        }
    }

    #[test]
    fn every_key_is_documented_for_hover() {
        let schema = schema();
        let mut tables = vec![("the manifest", &schema)];
        tables.extend(
            schema["$defs"]
                .as_object()
                .expect("definitions")
                .iter()
                .map(|(name, table)| (name.as_str(), table)),
        );
        for (name, table) in tables {
            let Some(properties) = table["properties"].as_object() else {
                continue;
            };
            for (key, property) in properties {
                let described = property["description"].as_str().is_some()
                    || property["$ref"].as_str().is_some();
                assert!(described, "`{key}` of {name} has no description");
            }
        }
    }

    #[test]
    fn the_schema_accepts_every_activation_event() {
        use crate::Activation;

        let events = [
            Activation::OnStartup,
            Activation::OnSave,
            Activation::OnTests,
            Activation::OnCommand("acme.run".to_owned()),
            Activation::OnLanguage("Rust".to_owned()),
            Activation::OnView("acme.notes".to_owned()),
            Activation::OnPage("acme.notes.board".to_owned()),
            Activation::OnDebug("acme".to_owned()),
        ];
        let schema = schema();
        let alternatives = schema["$defs"]["Activation"]["anyOf"]
            .as_array()
            .expect("alternatives");
        for event in &events {
            // A variant added to the enum stops this from compiling until it is listed above.
            match event {
                Activation::OnStartup
                | Activation::OnSave
                | Activation::OnTests
                | Activation::OnCommand(_)
                | Activation::OnLanguage(_)
                | Activation::OnView(_)
                | Activation::OnPage(_)
                | Activation::OnDebug(_) => {}
            }
            let text = event.to_string();
            let accepted = alternatives.iter().any(|alternative| {
                alternative["const"] == text.as_str()
                    || alternative["pattern"].as_str().is_some_and(|pattern| {
                        let prefix = pattern.trim_start_matches('^').split_inclusive(':').next();
                        prefix.is_some_and(|prefix| text.starts_with(prefix))
                    })
            });
            assert!(accepted, "the schema does not accept `{text}`");
        }
        assert_eq!(alternatives.len(), events.len());
    }

    #[test]
    fn the_schema_lists_the_values_of_closed_sets() {
        let schema = schema();
        let permissions = &schema["$defs"]["Permission"]["oneOf"];
        let named: Vec<&str> = permissions
            .as_array()
            .expect("permissions")
            .iter()
            .filter_map(|permission| permission["const"].as_str())
            .collect();
        let known: Vec<&str> = crate::Permission::ALL.iter().map(|p| p.name()).collect();
        assert_eq!(named, known);
    }
}
