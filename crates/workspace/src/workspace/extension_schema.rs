//! What the TOML language server is told about extension manifests: files
//! named `extension.toml` are completed, documented and checked by the schema
//! of the manifest, without the `#:schema` line that a new extension starts
//! with.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vireo_extensions::{SCHEMA_FILE, json_schema};
use vireo_lsp::uri_from_path;

/// The language the schema applies to, as the registry of servers has it.
const LANGUAGE: &str = "TOML";

/// The section the TOML server asks its settings for.
const SECTION: &str = "evenBetterToml";

/// The folder of the configuration folder that schemas are kept in.
const FOLDER: &str = "schemas";

/// The settings of the language server of `language` for a folder at `root`:
/// those that tie `extension.toml` to its schema, for the TOML server of a
/// folder on this machine. The schema is written first, when it is not there as
/// it should be.
pub(super) fn server_settings(language: &str, root: &Path) -> Option<Value> {
    if language != LANGUAGE || vireo_remote::is_remote_path(root) {
        return None;
    }
    let schema = write_schema(&vireo_platform::config_dir()?.join(FOLDER))?;
    settings_for(&schema)
}

/// Puts the schema of the manifest in `folder` and returns its path. Rewritten
/// only when it changed, as a newer Vireo has a newer schema.
fn write_schema(folder: &Path) -> Option<PathBuf> {
    let path = folder.join(SCHEMA_FILE);
    let schema = json_schema();
    if std::fs::read_to_string(&path).is_ok_and(|current| current == schema) {
        return Some(path);
    }
    let written = std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&path, schema));
    match written {
        Ok(()) => Some(path),
        Err(err) => {
            tracing::warn!("cannot write {}: {err}", path.display());
            None
        }
    }
}

/// The settings that make the server read the file at `schema` for every file
/// named `extension.toml`.
fn settings_for(schema: &Path) -> Option<Value> {
    let uri = uri_from_path(schema).ok()?;
    Some(json!({
        SECTION: {
            "schema": {
                "associations": {
                    r"/extension\.toml$": uri.as_str(),
                },
            },
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_schema_is_written_once_and_again_when_it_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("schemas");
        let path = write_schema(&folder).expect("written");
        assert_eq!(path, folder.join(SCHEMA_FILE));
        assert_eq!(std::fs::read_to_string(&path).expect("read"), json_schema());

        std::fs::write(&path, "stale").expect("stale");
        write_schema(&folder).expect("rewritten");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), json_schema());
    }

    #[test]
    fn the_association_names_the_schema_by_uri() {
        let dir = tempfile::tempdir().expect("tempdir");
        let schema = dir.path().join("a folder").join(SCHEMA_FILE);
        let settings = settings_for(&schema).expect("settings");
        let associations = &settings[SECTION]["schema"]["associations"];
        let uri = associations[r"/extension\.toml$"].as_str().expect("a uri");
        assert!(uri.starts_with("file:///"), "{uri}");
        assert!(uri.ends_with("/a%20folder/extension.schema.json"), "{uri}");
    }

    #[test]
    fn only_the_toml_server_gets_settings() {
        assert!(server_settings("Rust", Path::new("/work")).is_none());
    }
}
