//! The settings extensions declare, as entries of the settings editor.
//!
//! They live in the settings file like any other, under `extensions`, in an
//! object named after the extension with its dots as underscores (an id never
//! holds one): `"extensions": { "acme_word-count": { "goal": 500 } }`.
//! The editor wants entries that live for the whole run, so each extension's
//! are leaked once, and again only when its declaration changes.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

use serde_json::{Map, Value};
use vireo_extensions::{Extension, SettingContribution, SettingKind};

use super::catalogue::{Kind, Scope, Section, SettingSpec};

/// The settings of one extension, as the editor lists them.
pub(crate) struct Entries {
    /// The extension's name, which titles its group.
    pub name: &'static str,
    pub specs: Vec<&'static SettingSpec>,
}

#[derive(Default)]
struct Registry {
    /// Extension id, what it was registered from (to tell a changed declaration) and its entries.
    entries: Vec<(String, String, &'static Entries)>,
    /// The default of every setting registered, by dotted key.
    defaults: HashMap<String, &'static Value>,
}

static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(Mutex::default);

/// The object an extension's settings are in, in the settings file.
pub(crate) fn section_of(extension: &str) -> String {
    extension.replace('.', "_")
}

/// The dotted key of an extension's setting.
pub(crate) fn key_of(extension: &str, setting: &str) -> String {
    format!("extensions.{}.{setting}", section_of(extension))
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn spec_of(extension: &Extension, setting: &SettingContribution) -> SettingSpec {
    let kind = match &setting.kind {
        SettingKind::Bool { .. } => Kind::Bool,
        SettingKind::Number {
            min, max, whole, ..
        } => Kind::Number {
            min: min.unwrap_or(f64::MIN),
            max: max.unwrap_or(f64::MAX),
            step: if *whole { 1.0 } else { 0.1 },
        },
        SettingKind::Text { .. } => Kind::Text { placeholder: "" },
        SettingKind::Choice { options, .. } => Kind::Enum(Box::leak(
            options
                .iter()
                .map(|option| (leak(option.clone()), leak(option.clone())))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        )),
    };
    SettingSpec {
        key: leak(key_of(&extension.manifest.id, &setting.key)),
        section: Section::Editor,
        scope: Scope::User,
        group: leak(extension.manifest.name.clone()),
        title: leak(setting.title.clone()),
        description: leak(setting.description.clone()),
        kind,
    }
}

/// Makes the settings of `extensions` the ones the editor lists, those of
/// extensions that left included. Whether that changed what the editor lists.
pub(crate) fn register(extensions: &[Extension]) -> bool {
    let mut registry = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
    let mut kept = Vec::new();
    for extension in extensions
        .iter()
        .filter(|extension| !extension.manifest.settings.is_empty())
    {
        let id = extension.manifest.id.clone();
        let signature = format!(
            "{}{:?}",
            extension.manifest.name, extension.manifest.settings
        );
        let known = registry
            .entries
            .iter()
            .find(|(known, same, _)| *known == id && *same == signature)
            .map(|(_, _, entries)| *entries);
        let entries = known.unwrap_or_else(|| leak_entries(extension, &mut registry.defaults));
        kept.push((id, signature, entries));
    }
    let same = registry.entries.len() == kept.len()
        && registry
            .entries
            .iter()
            .zip(&kept)
            .all(|(old, new)| old.0 == new.0 && old.1 == new.1);
    registry.entries = kept;
    !same
}

fn leak_entries(
    extension: &Extension,
    defaults: &mut HashMap<String, &'static Value>,
) -> &'static Entries {
    let specs = extension
        .manifest
        .settings
        .iter()
        .map(|setting| {
            let spec: &'static SettingSpec = Box::leak(Box::new(spec_of(extension, setting)));
            let default: &'static Value = Box::leak(Box::new(setting.default_value()));
            defaults.insert(spec.key.to_owned(), default);
            spec
        })
        .collect();
    let name = leak(extension.manifest.name.clone());
    Box::leak(Box::new(Entries { name, specs }))
}

/// The settings of every extension that declares some, in the order of the extensions.
pub(crate) fn entries() -> Vec<&'static Entries> {
    REGISTRY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entries
        .iter()
        .map(|(_, _, entries)| *entries)
        .collect()
}

/// Every setting an extension declares.
pub(crate) fn specs() -> Vec<&'static SettingSpec> {
    entries()
        .into_iter()
        .flat_map(|entries| entries.specs.iter().copied())
        .collect()
}

/// The default of the extension setting at the dotted `key`.
pub(crate) fn default_of(key: &str) -> Option<&'static Value> {
    REGISTRY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .defaults
        .get(key)
        .copied()
}

/// What the `extensions` object of the settings holds for `extension`.
pub(crate) fn values_of(extensions: &Map<String, Value>, extension: &str) -> Map<String, Value> {
    extensions
        .get(&section_of(extension))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn keys_name_the_extension_without_dots() {
        assert_eq!(
            key_of("acme.word-count", "goal"),
            "extensions.acme_word-count.goal"
        );
        let all = json!({ "acme_word-count": { "goal": 7 } });
        let all = all.as_object().cloned().unwrap_or_default();
        assert_eq!(values_of(&all, "acme.word-count")["goal"], 7);
        assert!(values_of(&all, "acme.other").is_empty());
    }
}
