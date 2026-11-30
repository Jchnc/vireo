//! The JSON Schema of a registry's `index.json`, generated from the types
//! that Vireo reads and publishing writes, so the two cannot drift apart.

use schemars::schema_for;
use serde_json::Value;

use crate::index::IndexFile;

/// File name the schema is committed under, in this crate's folder.
pub const SCHEMA_FILE: &str = "registry.schema.json";

/// JSON Schema of an index, as pretty-printed JSON.
///
/// # Panics
///
/// Never: a schema of plain data always serializes.
pub fn json_schema() -> String {
    let schema: Value = serde_json::to_value(schema_for!(IndexFile)).expect("a schema serializes");
    format!("{schema:#}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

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
            serde_json::from_str(&fs::read_to_string(path).expect("registry.schema.json exists"))
                .expect("registry.schema.json is valid JSON");
        assert!(
            committed == schema(),
            "crates/gallery/registry.schema.json is stale; regenerate it with \
             `VIREO_UPDATE_SCHEMA=1 cargo test -p vireo-gallery committed_schema_is_up_to_date`"
        );
    }

    #[test]
    fn every_field_is_documented_for_hover() {
        fn undocumented(value: &Value, path: &str, found: &mut Vec<String>) {
            if let Some(properties) = value.get("properties").and_then(Value::as_object) {
                for (name, property) in properties {
                    // A property that points to a definition is described there.
                    if property.get("description").is_none() && property.get("$ref").is_none() {
                        found.push(format!("{path}.{name}"));
                    }
                }
            }
            if let Some(definitions) = value.get("$defs").and_then(Value::as_object) {
                for (name, definition) in definitions {
                    undocumented(definition, name, found);
                }
            }
        }
        let mut found = Vec::new();
        undocumented(&schema(), "index", &mut found);
        assert_eq!(found, Vec::<String>::new());
    }

    #[test]
    fn the_schema_names_the_fields_the_index_reads() {
        let schema = schema();
        let listing = &schema["$defs"]["Listing"]["properties"];
        for field in [
            "id",
            "name",
            "publisher",
            "categories",
            "tags",
            "icon",
            "readme",
            "versions",
        ] {
            assert!(listing.get(field).is_some(), "Listing has no `{field}`");
        }
        let release = &schema["$defs"]["Release"]["properties"];
        for field in [
            "version",
            "url",
            "sha256",
            "size",
            "signature",
            "api",
            "min_vireo",
            "permissions",
        ] {
            assert!(release.get(field).is_some(), "Release has no `{field}`");
        }
    }
}
