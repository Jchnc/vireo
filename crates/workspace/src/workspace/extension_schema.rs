//! What the language servers are told about files Vireo knows the shape of: the TOML server
//! completes, documents and checks files named `extension.toml` by the schema of the manifest,
//! without the `#:schema` line that a new extension starts with, and the JSON servers do the
//! same for `.vireo/launch.json` by a schema that includes the debuggers of extensions.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vireo_extensions::{SCHEMA_FILE, json_schema};
use vireo_lsp::uri_from_path;

/// The language the schema of the manifest applies to, as the registry of servers has it.
const LANGUAGE: &str = "TOML";

/// The languages of the servers that check launch files.
const JSON_LANGUAGES: [&str; 2] = ["JSON", "JSONC"];

/// File name the schema of launch files is written under.
const LAUNCH_SCHEMA_FILE: &str = "launch.schema.json";

/// The section the TOML server asks its settings for.
const SECTION: &str = "evenBetterToml";

/// The folder of the configuration folder that schemas are kept in.
const FOLDER: &str = "schemas";

/// The settings of the language server of `language` for a folder at `root`:
/// those that tie `extension.toml` to its schema, for the TOML server of a
/// folder on this machine. The schema is written first, when it is not there as
/// it should be.
pub(super) fn server_settings(
    language: &str,
    root: &Path,
    debuggers: &[crate::extensions::DebuggerSpec],
) -> Option<Value> {
    if vireo_remote::is_remote_path(root) {
        return None;
    }
    let folder = vireo_platform::config_dir()?.join(FOLDER);
    if JSON_LANGUAGES.contains(&language) {
        let schema = write_launch_schema(&folder, debuggers)?;
        return launch_settings(&schema);
    }
    if language != LANGUAGE {
        return None;
    }
    let schema = write_schema(&folder)?;
    settings_for(&schema)
}

/// Puts the schema of launch files in `folder` and returns its path. Rewritten only when it
/// changed, which it does with the debuggers the extensions bring.
fn write_launch_schema(
    folder: &Path,
    debuggers: &[crate::extensions::DebuggerSpec],
) -> Option<PathBuf> {
    let path = folder.join(LAUNCH_SCHEMA_FILE);
    let schema = format!("{:#}", crate::debug::launch_schema::schema(debuggers));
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

/// The settings that make the JSON server read the schema at `schema` for every launch file.
fn launch_settings(schema: &Path) -> Option<Value> {
    let uri = uri_from_path(schema).ok()?;
    Some(json!({
        "json": {
            "schemas": [{
                "fileMatch": ["**/.vireo/launch.json"],
                "url": uri.as_str(),
            }],
        },
    }))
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
    fn only_the_toml_and_json_servers_get_settings() {
        assert!(server_settings("Rust", Path::new("/work"), &[]).is_none());
    }

    #[test]
    fn the_launch_schema_is_written_again_when_the_debuggers_change() {
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("schemas");
        let path = write_launch_schema(&folder, &[]).expect("written");
        let before = std::fs::read_to_string(&path).expect("read");
        assert!(before.contains("\"codelldb\"") && !before.contains("\"dart\""));
        assert_eq!(write_launch_schema(&folder, &[]), Some(path.clone()));

        std::fs::write(&path, "stale").expect("stale");
        write_launch_schema(&folder, &[]).expect("rewritten");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), before);
    }

    #[test]
    fn the_association_names_launch_files_by_their_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let settings = launch_settings(&dir.path().join(LAUNCH_SCHEMA_FILE)).expect("settings");
        let schema = &settings["json"]["schemas"][0];
        assert_eq!(schema["fileMatch"][0], "**/.vireo/launch.json");
        assert!(
            schema["url"]
                .as_str()
                .is_some_and(|url| url.ends_with("/launch.schema.json"))
        );
    }
}
