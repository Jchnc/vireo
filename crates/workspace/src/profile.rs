//! Profiles: everything a user configured, in one file that can be taken to
//! another machine.
//!
//! A `.vireo-profile` file is JSON. Its `version` says how to read it, and
//! each section is optional, so a profile may hold only the key bindings or
//! only the settings:
//!
//! ```json
//! {
//!     "kind": "vireo-profile",
//!     "version": 1,
//!     "created": "2026-11-24T14:30:05Z",
//!     "settings": { "editor": { "tab_size": 2 } },
//!     "keybindings": [{ "key": "ctrl-b", "command": "-workspace::ToggleSidebar" }],
//!     "snippets": { "rust.json": "{ ... }" },
//!     "appearance": { "theme": "Night Owl", "icon_theme": "Material" },
//!     "extensions": [{ "id": "acme.tools", "version": "1.2.0" }],
//!     "ui_state": { "sidebar_width": 260.0 }
//! }
//! ```
//!
//! This module reads, writes, compares and merges profiles; [`disk`] moves
//! them between the configuration folder and memory, and keeps the backups
//! an import is undone from.

pub(crate) mod disk;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

/// The `kind` of a profile file.
pub(crate) const KIND: &str = "vireo-profile";

/// The version of the format this build writes and reads.
pub(crate) const VERSION: u32 = 1;

/// Keys a profile may hold at its top level.
const KNOWN_KEYS: [&str; 10] = [
    "kind",
    "version",
    "created",
    "app_version",
    "settings",
    "keybindings",
    "snippets",
    "appearance",
    "extensions",
    "ui_state",
];

/// The key of the settings file that names the icon theme, which a profile
/// keeps with the appearance.
const ICON_THEME: [&str; 2] = ["workbench", "icon_theme"];

/// The parts of a profile that are chosen apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Section {
    Settings,
    Keybindings,
    Snippets,
    Appearance,
    Extensions,
    UiState,
}

impl Section {
    pub(crate) const ALL: [Self; 6] = [
        Self::Settings,
        Self::Keybindings,
        Self::Snippets,
        Self::Appearance,
        Self::Extensions,
        Self::UiState,
    ];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Settings => "Settings",
            Self::Keybindings => "Keyboard shortcuts",
            Self::Snippets => "User snippets",
            Self::Appearance => "Theme and icons",
            Self::Extensions => "Extensions",
            Self::UiState => "Window layout",
        }
    }

    /// What the section holds, as a line under its title.
    pub(crate) fn summary(self) -> &'static str {
        match self {
            Self::Settings => "Everything in settings.json",
            Self::Keybindings => "Your own key bindings",
            Self::Snippets => "The files of your snippets folder",
            Self::Appearance => "The color theme and the file icon theme",
            Self::Extensions => "Which extensions are installed, by id and version",
            Self::UiState => "Sidebar, panel and tab list sizes",
        }
    }

    /// Whether importing the section changes anything: the extensions can
    /// only be listed.
    pub(crate) fn applies(self) -> bool {
        self != Self::Extensions
    }

    /// Whether a profile is made with the section unless it is unticked.
    pub(crate) fn exported_by_default(self) -> bool {
        self != Self::UiState
    }
}

/// An installed extension, by what identifies it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ExtensionRef {
    pub id: String,
    pub version: String,
}

/// The color theme and the file icon theme.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Appearance {
    pub theme: Option<String>,
    pub icon_theme: Option<String>,
}

/// What a person configured. A part that is `None` is not in the profile.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Profile {
    /// The settings file, without the icon theme.
    pub settings: Option<Map<String, Value>>,
    /// The entries of the key bindings file.
    pub keybindings: Option<Vec<Value>>,
    /// The text of each snippet file by name.
    pub snippets: Option<BTreeMap<String, String>>,
    pub appearance: Option<Appearance>,
    pub extensions: Option<Vec<ExtensionRef>>,
    /// The window layout as the saved state holds it.
    pub ui_state: Option<Value>,
}

/// A profile that was read, and what was odd about it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Parsed {
    pub profile: Profile,
    /// Things that do not stop the profile from being used: keys that
    /// are not known, which are left out.
    pub warnings: Vec<String>,
    /// The Vireo that wrote the file, when it says.
    pub made_by: Option<String>,
    /// When it was made, as the file says.
    pub created: Option<String>,
}

impl Profile {
    /// Whether the profile has the section.
    pub(crate) fn has(&self, section: Section) -> bool {
        match section {
            Section::Settings => self.settings.is_some(),
            Section::Keybindings => self.keybindings.is_some(),
            Section::Snippets => self.snippets.is_some(),
            Section::Appearance => self.appearance.is_some(),
            Section::Extensions => self.extensions.is_some(),
            Section::UiState => self.ui_state.is_some(),
        }
    }

    /// What the section holds, as a short phrase: `12 settings`.
    pub(crate) fn describe(&self, section: Section) -> String {
        let plural = |count: usize, one: &str, many: &str| {
            format!("{count} {}", if count == 1 { one } else { many })
        };
        match section {
            Section::Settings => {
                let count = self.settings.as_ref().map_or(0, flatten_len);
                plural(count, "setting", "settings")
            }
            Section::Keybindings => plural(
                self.keybindings.as_ref().map_or(0, Vec::len),
                "entry",
                "entries",
            ),
            Section::Snippets => plural(
                self.snippets.as_ref().map_or(0, BTreeMap::len),
                "snippet file",
                "snippet files",
            ),
            Section::Appearance => {
                let count = self.appearance.as_ref().map_or(0, |appearance| {
                    usize::from(appearance.theme.is_some())
                        + usize::from(appearance.icon_theme.is_some())
                });
                plural(count, "choice", "choices")
            }
            Section::Extensions => plural(
                self.extensions.as_ref().map_or(0, Vec::len),
                "extension",
                "extensions",
            ),
            Section::UiState => plural(
                self.ui_state
                    .as_ref()
                    .and_then(Value::as_object)
                    .map_or(0, flatten_len),
                "layout value",
                "layout values",
            ),
        }
    }

    /// The profile with only `sections`.
    pub(crate) fn only(&self, sections: &[Section]) -> Self {
        let keep = |section: Section| sections.contains(&section);
        Self {
            settings: self.settings.clone().filter(|_| keep(Section::Settings)),
            keybindings: self
                .keybindings
                .clone()
                .filter(|_| keep(Section::Keybindings)),
            snippets: self.snippets.clone().filter(|_| keep(Section::Snippets)),
            appearance: self
                .appearance
                .clone()
                .filter(|_| keep(Section::Appearance)),
            extensions: self
                .extensions
                .clone()
                .filter(|_| keep(Section::Extensions)),
            ui_state: self.ui_state.clone().filter(|_| keep(Section::UiState)),
        }
    }

    /// What the configuration is when nothing was configured, for resetting.
    pub(crate) fn defaults() -> Self {
        Self {
            settings: Some(Map::new()),
            keybindings: Some(Vec::new()),
            snippets: Some(BTreeMap::new()),
            appearance: Some(Appearance::default()),
            extensions: None,
            ui_state: None,
        }
    }

    /// The profile as the text of a file, made at `created` (seconds since
    /// the Unix epoch) by Vireo `app_version`.
    pub(crate) fn encode(&self, created: u64, app_version: &str) -> String {
        let mut file = Map::new();
        file.insert("kind".into(), json!(KIND));
        file.insert("version".into(), json!(VERSION));
        file.insert("created".into(), json!(disk::iso_time(created)));
        file.insert("app_version".into(), json!(app_version));
        if let Some(settings) = &self.settings {
            file.insert("settings".into(), Value::Object(settings.clone()));
        }
        if let Some(entries) = &self.keybindings {
            file.insert("keybindings".into(), Value::Array(entries.clone()));
        }
        if let Some(snippets) = &self.snippets {
            file.insert("snippets".into(), json!(snippets));
        }
        if let Some(appearance) = &self.appearance {
            let mut object = Map::new();
            for (key, value) in [
                ("theme", &appearance.theme),
                ("icon_theme", &appearance.icon_theme),
            ] {
                if let Some(value) = value {
                    object.insert(key.into(), json!(value));
                }
            }
            file.insert("appearance".into(), Value::Object(object));
        }
        if let Some(extensions) = &self.extensions {
            let list: Vec<Value> = extensions
                .iter()
                .map(|extension| json!({ "id": extension.id, "version": extension.version }))
                .collect();
            file.insert("extensions".into(), Value::Array(list));
        }
        if let Some(state) = &self.ui_state {
            file.insert("ui_state".into(), state.clone());
        }
        let mut text = serde_json::to_string_pretty(&Value::Object(file)).unwrap_or_default();
        text.push('\n');
        text
    }

    /// Reads the text of a profile file. The error says why it cannot be
    /// used: it is not JSON, not a profile, or from a newer Vireo.
    pub(crate) fn decode(text: &str) -> Result<Parsed, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let value: Value =
            serde_json::from_str(text).map_err(|err| format!("The file is not JSON: {err}."))?;
        let Value::Object(file) = value else {
            return Err("The file is not a Vireo profile: it does not hold an object.".to_owned());
        };
        match file.get("kind") {
            Some(Value::String(kind)) if kind == KIND => {}
            _ => return Err("The file is not a Vireo profile: it has no \"kind\".".to_owned()),
        }
        let version = file
            .get("version")
            .and_then(Value::as_u64)
            .ok_or_else(|| "The profile has no \"version\".".to_owned())?;
        if version > u64::from(VERSION) {
            return Err(format!(
                "The profile has version {version}, which is newer than this Vireo reads ({VERSION}). Update Vireo to import it."
            ));
        }
        if version == 0 {
            return Err("The profile has version 0, which is not a version.".to_owned());
        }
        let mut warnings: Vec<String> = file
            .keys()
            .filter(|key| !KNOWN_KEYS.contains(&key.as_str()))
            .map(|key| format!("Unknown section \"{key}\" was left out."))
            .collect();
        let profile = Profile {
            settings: settings_of(&file, &mut warnings)?,
            keybindings: keybindings_of(&file)?,
            snippets: snippets_of(&file)?,
            appearance: appearance_of(&file)?,
            extensions: extensions_of(&file)?,
            ui_state: match file.get("ui_state") {
                None | Some(Value::Null) => None,
                Some(state @ Value::Object(_)) => Some(state.clone()),
                Some(_) => return Err("\"ui_state\" must be an object.".to_owned()),
            },
        };
        let text_of = |key: &str| file.get(key).and_then(Value::as_str).map(str::to_owned);
        Ok(Parsed {
            profile,
            warnings,
            made_by: text_of("app_version"),
            created: text_of("created"),
        })
    }
}

fn settings_of(
    file: &Map<String, Value>,
    warnings: &mut Vec<String>,
) -> Result<Option<Map<String, Value>>, String> {
    match file.get("settings") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(settings)) => {
            let (usable, left_out) = disk::vet_settings(settings);
            warnings.extend(left_out);
            Ok(Some(usable))
        }
        Some(_) => Err("\"settings\" must be an object.".to_owned()),
    }
}

fn keybindings_of(file: &Map<String, Value>) -> Result<Option<Vec<Value>>, String> {
    match file.get("keybindings") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(entries)) if entries.iter().all(Value::is_object) => {
            Ok(Some(entries.clone()))
        }
        Some(_) => Err("\"keybindings\" must be a list of entries.".to_owned()),
    }
}

fn snippets_of(file: &Map<String, Value>) -> Result<Option<BTreeMap<String, String>>, String> {
    let Some(value) = file.get("snippets").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let Value::Object(files) = value else {
        return Err("\"snippets\" must be an object of files.".to_owned());
    };
    let mut snippets = BTreeMap::new();
    for (name, text) in files {
        let Some(text) = text.as_str() else {
            return Err(format!("The snippet file \"{name}\" must be text."));
        };
        if !disk::is_snippet_name(name) {
            return Err(format!("\"{name}\" is not a name a snippet file can have."));
        }
        snippets.insert(name.clone(), text.to_owned());
    }
    Ok(Some(snippets))
}

fn appearance_of(file: &Map<String, Value>) -> Result<Option<Appearance>, String> {
    let Some(value) = file.get("appearance").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let Value::Object(object) = value else {
        return Err("\"appearance\" must be an object.".to_owned());
    };
    let name = |key: &str| -> Result<Option<String>, String> {
        match object.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(name)) => Ok(Some(name.clone())),
            Some(_) => Err(format!("\"{key}\" must be a name.")),
        }
    };
    Ok(Some(Appearance {
        theme: name("theme")?,
        icon_theme: name("icon_theme")?,
    }))
}

fn extensions_of(file: &Map<String, Value>) -> Result<Option<Vec<ExtensionRef>>, String> {
    let Some(value) = file.get("extensions").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let Value::Array(list) = value else {
        return Err("\"extensions\" must be a list.".to_owned());
    };
    list.iter()
        .map(|item| {
            let text = |key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);
            match (text("id"), text("version")) {
                (Some(id), Some(version)) => Ok(ExtensionRef { id, version }),
                _ => Err("Every extension needs an \"id\" and a \"version\".".to_owned()),
            }
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

/// How an import treats what the configuration already holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// What the profile has is added or changed; the rest stays.
    Merge,
    /// What the profile has takes the place of the sections, so what it
    /// lacks is removed.
    Replace,
}

/// What an import does to one thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Added,
    Changed,
    Removed,
}

/// One difference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub kind: Kind,
    /// What changes: a setting's key, a key binding, a file name.
    pub label: String,
    /// The value before, when there was one.
    pub before: Option<String>,
    /// The value after, when there will be one.
    pub after: Option<String>,
}

/// The differences within one part of a section, such as the editor
/// settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub title: String,
    pub items: Vec<Item>,
}

/// The differences of one section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SectionDiff {
    pub section: Section,
    pub groups: Vec<Group>,
}

impl SectionDiff {
    pub(crate) fn count(&self) -> usize {
        self.groups.iter().map(|group| group.items.len()).sum()
    }
}

/// What importing would change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Diff {
    /// The sections with differences, in the order of [`Section::ALL`].
    pub sections: Vec<SectionDiff>,
    /// What cannot be applied but is worth knowing, such as extensions the
    /// profile lists that are not installed.
    pub notes: Vec<String>,
}

impl Diff {
    pub(crate) fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    /// Counts of added, changed and removed things.
    pub(crate) fn totals(&self) -> [usize; 3] {
        let mut totals = [0; 3];
        for item in self
            .sections
            .iter()
            .flat_map(|s| &s.groups)
            .flat_map(|g| &g.items)
        {
            totals[match item.kind {
                Kind::Added => 0,
                Kind::Changed => 1,
                Kind::Removed => 2,
            }] += 1;
        }
        totals
    }

    /// The differences of `section`.
    pub(crate) fn of(&self, section: Section) -> Option<&SectionDiff> {
        self.sections.iter().find(|diff| diff.section == section)
    }
}

/// What `current` becomes when `sections` of `incoming` are imported.
pub(crate) fn merge(
    current: &Profile,
    incoming: &Profile,
    mode: Mode,
    sections: &[Section],
) -> Profile {
    let mut result = current.clone();
    let takes = |section: Section| sections.contains(&section) && incoming.has(section);
    if takes(Section::Settings) {
        let theirs = incoming.settings.clone().unwrap_or_default();
        result.settings = Some(match (mode, &current.settings) {
            (Mode::Merge, Some(ours)) => {
                let mut merged = ours.clone();
                merge_objects(&mut merged, &theirs);
                merged
            }
            _ => theirs,
        });
    }
    if takes(Section::Keybindings) {
        let theirs = incoming.keybindings.clone().unwrap_or_default();
        result.keybindings = Some(match (mode, &current.keybindings) {
            (Mode::Merge, Some(ours)) => {
                let mut merged = ours.clone();
                let known: BTreeSet<String> = ours.iter().map(entry_name).collect();
                merged.extend(
                    theirs
                        .into_iter()
                        .filter(|e| !known.contains(&entry_name(e))),
                );
                merged
            }
            _ => theirs,
        });
    }
    if takes(Section::Snippets) {
        let theirs = incoming.snippets.clone().unwrap_or_default();
        result.snippets = Some(match (mode, &current.snippets) {
            (Mode::Merge, Some(ours)) => {
                let mut merged = ours.clone();
                merged.extend(theirs);
                merged
            }
            _ => theirs,
        });
    }
    if takes(Section::Appearance) {
        let theirs = incoming.appearance.clone().unwrap_or_default();
        let ours = current.appearance.clone().unwrap_or_default();
        result.appearance = Some(match mode {
            Mode::Merge => Appearance {
                theme: theirs.theme.or(ours.theme),
                icon_theme: theirs.icon_theme.or(ours.icon_theme),
            },
            Mode::Replace => theirs,
        });
    }
    if takes(Section::UiState) {
        result.ui_state.clone_from(&incoming.ui_state);
    }
    result
}

/// Puts the members of `theirs` into `ours`, going into objects both have.
fn merge_objects(ours: &mut Map<String, Value>, theirs: &Map<String, Value>) {
    for (key, value) in theirs {
        match (ours.get_mut(key), value) {
            (Some(Value::Object(inner)), Value::Object(other)) => merge_objects(inner, other),
            _ => {
                ours.insert(key.clone(), value.clone());
            }
        }
    }
}

/// What identifies an entry of the key bindings file.
fn entry_name(entry: &Value) -> String {
    let text = |key: &str| entry.get(key).map(Value::to_string).unwrap_or_default();
    format!("{} {} {}", text("key"), text("command"), text("context"))
}

/// How an entry of the key bindings file reads in a list of changes.
fn entry_label(entry: &Value) -> String {
    let text = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_owned);
    let keys = text("key").unwrap_or_else(|| "all keys".to_owned());
    let command = text("command").unwrap_or_else(|| "(no command)".to_owned());
    match text("context") {
        Some(context) => format!("{keys}  \u{2192}  {command}  ({context})"),
        None => format!("{keys}  \u{2192}  {command}"),
    }
}

/// What importing `sections` of `incoming` into `current` changes.
pub(crate) fn diff(
    current: &Profile,
    incoming: &Profile,
    mode: Mode,
    sections: &[Section],
    installed: &[ExtensionRef],
) -> Diff {
    let mut result = Diff::default();
    for section in Section::ALL {
        if !sections.contains(&section) || !incoming.has(section) {
            continue;
        }
        let groups = match section {
            Section::Settings => settings_groups(current, incoming, mode),
            Section::Keybindings => keybinding_groups(current, incoming, mode),
            Section::Snippets => snippet_groups(current, incoming, mode),
            Section::Appearance => appearance_groups(current, incoming, mode),
            Section::UiState => layout_groups(current, incoming),
            Section::Extensions => {
                result.notes.extend(extension_notes(incoming, installed));
                Vec::new()
            }
        };
        if !groups.is_empty() {
            result.sections.push(SectionDiff { section, groups });
        }
    }
    result
}

/// The leaves of nested settings by their dotted path.
fn flatten(object: &Map<String, Value>) -> BTreeMap<String, Value> {
    fn walk(prefix: &str, object: &Map<String, Value>, into: &mut BTreeMap<String, Value>) {
        for (key, value) in object {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            match value {
                Value::Object(inner) if !inner.is_empty() => walk(&path, inner, into),
                other => {
                    into.insert(path, other.clone());
                }
            }
        }
    }
    let mut leaves = BTreeMap::new();
    walk("", object, &mut leaves);
    leaves
}

fn flatten_len(object: &Map<String, Value>) -> usize {
    flatten(object).len()
}

/// A value as a line of the preview shows it.
fn show(value: &Value) -> String {
    match value {
        Value::String(text) => format!("\"{text}\""),
        other => other.to_string(),
    }
}

/// The differences between two sets of leaves, grouped by the first part of
/// the path.
fn leaf_groups(
    ours: &BTreeMap<String, Value>,
    theirs: &BTreeMap<String, Value>,
    removes: bool,
) -> Vec<Group> {
    let mut groups: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    let mut add = |path: &str, item: Item| {
        let head = path.split('.').next().unwrap_or(path);
        groups.entry(head.to_owned()).or_default().push(item);
    };
    for (path, value) in theirs {
        match ours.get(path) {
            None => add(
                path,
                Item {
                    kind: Kind::Added,
                    label: path.clone(),
                    before: None,
                    after: Some(show(value)),
                },
            ),
            Some(before) if before != value => add(
                path,
                Item {
                    kind: Kind::Changed,
                    label: path.clone(),
                    before: Some(show(before)),
                    after: Some(show(value)),
                },
            ),
            Some(_) => {}
        }
    }
    if removes {
        for (path, before) in ours.iter().filter(|(path, _)| !theirs.contains_key(*path)) {
            add(
                path,
                Item {
                    kind: Kind::Removed,
                    label: path.clone(),
                    before: Some(show(before)),
                    after: None,
                },
            );
        }
    }
    groups
        .into_iter()
        .map(|(title, mut items)| {
            items.sort_by(|a, b| a.label.cmp(&b.label));
            Group {
                title: titled(&title),
                items,
            }
        })
        .collect()
}

/// A settings section's name as a heading: `local_history` is `Local history`.
fn titled(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut letters = spaced.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

fn settings_groups(current: &Profile, incoming: &Profile, mode: Mode) -> Vec<Group> {
    let ours = current.settings.as_ref().map(flatten).unwrap_or_default();
    let theirs = incoming.settings.as_ref().map(flatten).unwrap_or_default();
    leaf_groups(&ours, &theirs, mode == Mode::Replace)
}

fn layout_groups(current: &Profile, incoming: &Profile) -> Vec<Group> {
    let leaves = |profile: &Profile| match &profile.ui_state {
        Some(Value::Object(object)) => flatten(object),
        _ => BTreeMap::new(),
    };
    // One group for the whole layout.
    let items: Vec<Item> = leaf_groups(&leaves(current), &leaves(incoming), true)
        .into_iter()
        .flat_map(|group| group.items)
        .collect();
    if items.is_empty() {
        Vec::new()
    } else {
        vec![Group {
            title: "Layout".to_owned(),
            items,
        }]
    }
}

fn keybinding_groups(current: &Profile, incoming: &Profile, mode: Mode) -> Vec<Group> {
    let ours = current.keybindings.clone().unwrap_or_default();
    let theirs = incoming.keybindings.clone().unwrap_or_default();
    let ours_names: BTreeSet<String> = ours.iter().map(entry_name).collect();
    let theirs_names: BTreeSet<String> = theirs.iter().map(entry_name).collect();
    let mut items = Vec::new();
    for entry in theirs
        .iter()
        .filter(|e| !ours_names.contains(&entry_name(e)))
    {
        items.push(Item {
            kind: Kind::Added,
            label: entry_label(entry),
            before: None,
            after: None,
        });
    }
    if mode == Mode::Replace {
        for entry in ours
            .iter()
            .filter(|e| !theirs_names.contains(&entry_name(e)))
        {
            items.push(Item {
                kind: Kind::Removed,
                label: entry_label(entry),
                before: None,
                after: None,
            });
        }
    }
    if items.is_empty() {
        Vec::new()
    } else {
        vec![Group {
            title: "Key bindings".to_owned(),
            items,
        }]
    }
}

fn snippet_groups(current: &Profile, incoming: &Profile, mode: Mode) -> Vec<Group> {
    let ours = current.snippets.clone().unwrap_or_default();
    let theirs = incoming.snippets.clone().unwrap_or_default();
    let mut items = Vec::new();
    for (name, text) in &theirs {
        match ours.get(name) {
            None => items.push(Item {
                kind: Kind::Added,
                label: name.clone(),
                before: None,
                after: None,
            }),
            Some(before) if before != text => items.push(Item {
                kind: Kind::Changed,
                label: name.clone(),
                before: None,
                after: None,
            }),
            Some(_) => {}
        }
    }
    if mode == Mode::Replace {
        for name in ours.keys().filter(|name| !theirs.contains_key(*name)) {
            items.push(Item {
                kind: Kind::Removed,
                label: name.clone(),
                before: None,
                after: None,
            });
        }
    }
    if items.is_empty() {
        Vec::new()
    } else {
        vec![Group {
            title: "Snippet files".to_owned(),
            items,
        }]
    }
}

fn appearance_groups(current: &Profile, incoming: &Profile, mode: Mode) -> Vec<Group> {
    let ours = current.appearance.clone().unwrap_or_default();
    let theirs = incoming.appearance.clone().unwrap_or_default();
    let mut items = Vec::new();
    for (label, before, after) in [
        ("Color theme", ours.theme, theirs.theme),
        ("File icon theme", ours.icon_theme, theirs.icon_theme),
    ] {
        let kind = match (&before, &after) {
            (None, Some(_)) => Kind::Added,
            (Some(before), Some(after)) if before != after => Kind::Changed,
            (Some(_), None) if mode == Mode::Replace => Kind::Removed,
            _ => continue,
        };
        items.push(Item {
            kind,
            label: label.to_owned(),
            before,
            after,
        });
    }
    if items.is_empty() {
        Vec::new()
    } else {
        vec![Group {
            title: "Appearance".to_owned(),
            items,
        }]
    }
}

/// The extensions of a profile that are missing here.
fn extension_notes(incoming: &Profile, installed: &[ExtensionRef]) -> Vec<String> {
    let missing: Vec<String> = incoming
        .extensions
        .iter()
        .flatten()
        .filter(|wanted| !installed.iter().any(|have| have.id == wanted.id))
        .map(|wanted| format!("{} {}", wanted.id, wanted.version))
        .collect();
    if missing.is_empty() {
        return Vec::new();
    }
    vec![format!(
        "{} extension{} of the profile {} not installed here: {}. Extensions are not installed by an import.",
        missing.len(),
        if missing.len() == 1 { "" } else { "s" },
        if missing.len() == 1 { "is" } else { "are" },
        missing.join(", ")
    )]
}

/// Moves the icon theme from the settings of a file into the appearance.
pub(crate) fn split_icon_theme(settings: &mut Map<String, Value>) -> Option<String> {
    let [section, key] = ICON_THEME;
    let Some(Value::Object(workbench)) = settings.get_mut(section) else {
        return None;
    };
    let name = match workbench.remove(key) {
        Some(Value::String(name)) if !name.is_empty() => Some(name),
        _ => None,
    };
    if workbench.is_empty() {
        settings.remove(section);
    }
    name
}

/// Puts the icon theme back among the settings of a file.
pub(crate) fn join_icon_theme(settings: &mut Map<String, Value>, name: Option<&str>) {
    let [section, key] = ICON_THEME;
    let Some(name) = name else {
        return;
    };
    let workbench = settings
        .entry(section)
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(workbench) = workbench {
        workbench.insert(key.to_owned(), json!(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(value: &Value) -> Map<String, Value> {
        value.as_object().cloned().expect("an object")
    }

    fn sections_of(profile: &Profile) -> Vec<Section> {
        Section::ALL
            .into_iter()
            .filter(|section| profile.has(*section))
            .collect()
    }

    fn sample() -> Profile {
        Profile {
            settings: Some(object(&json!({
                "editor": { "tab_size": 2, "word_wrap": "on" },
                "git": { "autofetch": true },
            }))),
            keybindings: Some(vec![
                json!({ "key": "ctrl-b", "command": "-workspace::ToggleSidebar" }),
                json!({ "key": "ctrl-shift-d", "command": "editor::DuplicateLines", "context": "Editor" }),
            ]),
            snippets: Some(BTreeMap::from([("rust.json".to_owned(), "{}".to_owned())])),
            appearance: Some(Appearance {
                theme: Some("Night Owl".into()),
                icon_theme: Some("Material".into()),
            }),
            extensions: Some(vec![ExtensionRef {
                id: "acme.tools".into(),
                version: "1.2.0".into(),
            }]),
            ui_state: Some(json!({ "sidebar_width": 260.0 })),
        }
    }

    #[test]
    fn a_profile_survives_its_file() {
        let text = sample().encode(1_700_000_000, "0.28.0");
        let parsed = Profile::decode(&text).expect("readable");
        assert_eq!(parsed.profile, sample());
        assert_eq!(parsed.made_by.as_deref(), Some("0.28.0"));
        assert_eq!(parsed.created.as_deref(), Some("2023-11-14T22:13:20Z"));
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    }

    #[test]
    fn sections_are_optional() {
        let text = r#"{ "kind": "vireo-profile", "version": 1, "keybindings": [] }"#;
        let parsed = Profile::decode(text).expect("readable").profile;
        assert_eq!(sections_of(&parsed), [Section::Keybindings]);
        assert!(!parsed.has(Section::Settings));
    }

    #[test]
    fn files_that_are_not_profiles_are_refused_with_a_reason() {
        for (text, wanted) in [
            ("nope", "not JSON"),
            ("[]", "does not hold an object"),
            (r#"{ "version": 1 }"#, "no \"kind\""),
            (r#"{ "kind": "other", "version": 1 }"#, "no \"kind\""),
            (r#"{ "kind": "vireo-profile" }"#, "no \"version\""),
            (r#"{ "kind": "vireo-profile", "version": 0 }"#, "version 0"),
            (r#"{ "kind": "vireo-profile", "version": 99 }"#, "newer"),
            (
                r#"{ "kind": "vireo-profile", "version": 1, "settings": 3 }"#,
                "\"settings\" must be an object",
            ),
            (
                r#"{ "kind": "vireo-profile", "version": 1, "keybindings": [3] }"#,
                "\"keybindings\"",
            ),
            (
                r#"{ "kind": "vireo-profile", "version": 1, "snippets": { "a.json": 3 } }"#,
                "must be text",
            ),
            (
                r#"{ "kind": "vireo-profile", "version": 1, "snippets": { "../a.json": "" } }"#,
                "not a name",
            ),
            (
                r#"{ "kind": "vireo-profile", "version": 1, "extensions": [{ "id": "a" }] }"#,
                "\"id\" and a \"version\"",
            ),
        ] {
            let error = Profile::decode(text).expect_err(text);
            assert!(error.contains(wanted), "{text}: {error}");
        }
    }

    #[test]
    fn unknown_sections_and_settings_are_reported_not_fatal() {
        let text = r#"{ "kind": "vireo-profile", "version": 1, "future": 1,
            "settings": { "editor": { "tab_size": 4, "nonsense": 1 }, "nothing": {} } }"#;
        let parsed = Profile::decode(text).expect("readable");
        let settings = parsed.profile.settings.as_ref().expect("settings");
        assert_eq!(
            Value::Object(settings.clone()),
            json!({ "editor": { "tab_size": 4 } }),
            "what the file would refuse is left out"
        );
        let all = parsed.warnings.join("\n");
        assert!(all.contains("\"future\""), "{all}");
        assert!(all.contains("nonsense"), "{all}");
        assert!(all.contains("nothing"), "{all}");
    }

    #[test]
    fn merging_settings_keeps_what_the_profile_does_not_set() {
        let current = Profile {
            settings: Some(object(
                &json!({ "editor": { "tab_size": 8, "word_wrap": "on" } }),
            )),
            ..Profile::default()
        };
        let incoming = Profile {
            settings: Some(object(
                &json!({ "editor": { "tab_size": 2 }, "git": { "autofetch": true } }),
            )),
            ..Profile::default()
        };
        let merged = merge(&current, &incoming, Mode::Merge, &[Section::Settings]);
        assert_eq!(
            Value::Object(merged.settings.expect("settings")),
            json!({ "editor": { "tab_size": 2, "word_wrap": "on" }, "git": { "autofetch": true } })
        );
        let replaced = merge(&current, &incoming, Mode::Replace, &[Section::Settings]);
        assert_eq!(
            Value::Object(replaced.settings.expect("settings")),
            json!({ "editor": { "tab_size": 2 }, "git": { "autofetch": true } })
        );
    }

    #[test]
    fn only_the_chosen_sections_change() {
        let current = Profile::default();
        let merged = merge(&current, &sample(), Mode::Replace, &[Section::Keybindings]);
        assert!(merged.has(Section::Keybindings));
        assert!(!merged.has(Section::Settings));
        assert!(!merged.has(Section::Snippets));
        assert_eq!(
            sections_of(&sample().only(&[Section::Snippets])),
            [Section::Snippets]
        );
    }

    #[test]
    fn merging_key_bindings_adds_the_missing_entries_once() {
        let current = Profile {
            keybindings: Some(vec![
                json!({ "key": "ctrl-b", "command": "-workspace::ToggleSidebar" }),
            ]),
            ..Profile::default()
        };
        let merged = merge(&current, &sample(), Mode::Merge, &[Section::Keybindings]);
        assert_eq!(merged.keybindings.expect("entries").len(), 2);
        let replaced = merge(&current, &sample(), Mode::Replace, &[Section::Keybindings]);
        assert_eq!(replaced.keybindings.expect("entries").len(), 2);
    }

    #[test]
    fn appearance_merges_by_field_and_replaces_whole() {
        let current = Profile {
            appearance: Some(Appearance {
                theme: Some("Mine".into()),
                icon_theme: Some("Old".into()),
            }),
            ..Profile::default()
        };
        let incoming = Profile {
            appearance: Some(Appearance {
                theme: None,
                icon_theme: Some("New".into()),
            }),
            ..Profile::default()
        };
        let merged = merge(&current, &incoming, Mode::Merge, &[Section::Appearance]);
        let appearance = merged.appearance.expect("appearance");
        assert_eq!(appearance.theme.as_deref(), Some("Mine"));
        assert_eq!(appearance.icon_theme.as_deref(), Some("New"));
        let replaced = merge(&current, &incoming, Mode::Replace, &[Section::Appearance]);
        assert_eq!(replaced.appearance.expect("appearance").theme, None);
    }

    #[test]
    fn the_preview_groups_added_changed_and_removed_settings() {
        let current = Profile {
            settings: Some(object(&json!({
                "editor": { "tab_size": 8, "word_wrap": "on" },
                "local_history": { "enabled": true },
            }))),
            ..Profile::default()
        };
        let incoming = Profile {
            settings: Some(object(&json!({
                "editor": { "tab_size": 2 },
                "git": { "autofetch": true },
            }))),
            ..Profile::default()
        };
        let replace = diff(&current, &incoming, Mode::Replace, &Section::ALL, &[]);
        let settings = replace.of(Section::Settings).expect("settings differ");
        let titles: Vec<_> = settings
            .groups
            .iter()
            .map(|group| group.title.as_str())
            .collect();
        assert_eq!(titles, ["Editor", "Git", "Local history"]);
        let editor = &settings.groups[0].items;
        assert_eq!(editor[0].kind, Kind::Changed);
        assert_eq!(editor[0].before.as_deref(), Some("8"));
        assert_eq!(editor[0].after.as_deref(), Some("2"));
        assert_eq!(editor[1].kind, Kind::Removed);
        assert_eq!(settings.groups[1].items[0].kind, Kind::Added);
        assert_eq!(replace.totals(), [1, 1, 2]);
        let merge = diff(&current, &incoming, Mode::Merge, &Section::ALL, &[]);
        assert_eq!(merge.totals(), [1, 1, 0]);
    }

    #[test]
    fn nothing_to_change_is_an_empty_preview() {
        let same = sample();
        let preview = diff(&same, &same, Mode::Replace, &Section::ALL, &[]);
        assert!(preview.is_empty(), "{preview:?}");
        assert_eq!(preview.totals(), [0, 0, 0]);
    }

    #[test]
    fn key_bindings_snippets_and_appearance_show_in_the_preview() {
        let current = Profile {
            keybindings: Some(vec![json!({ "key": "f1", "command": "editor::Undo" })]),
            snippets: Some(BTreeMap::from([
                ("rust.json".to_owned(), "old".to_owned()),
                ("go.json".to_owned(), "{}".to_owned()),
            ])),
            appearance: Some(Appearance {
                theme: Some("Mine".into()),
                icon_theme: None,
            }),
            ..Profile::default()
        };
        let preview = diff(&current, &sample(), Mode::Replace, &Section::ALL, &[]);
        let keys = preview.of(Section::Keybindings).expect("keys differ");
        assert_eq!(keys.count(), 3);
        assert!(
            keys.groups[0].items[0]
                .label
                .contains("-workspace::ToggleSidebar")
        );
        assert!(keys.groups[0].items[1].label.contains("(Editor)"));
        let snippets = preview.of(Section::Snippets).expect("snippets differ");
        let kinds: Vec<_> = snippets.groups[0]
            .items
            .iter()
            .map(|item| item.kind)
            .collect();
        assert_eq!(kinds, [Kind::Changed, Kind::Removed]);
        let appearance = preview.of(Section::Appearance).expect("appearance differs");
        assert_eq!(appearance.groups[0].items[0].kind, Kind::Changed);
        assert_eq!(appearance.groups[0].items[1].kind, Kind::Added);
    }

    #[test]
    fn extensions_are_noted_when_missing_and_never_applied() {
        let installed = [ExtensionRef {
            id: "other".into(),
            version: "1.0.0".into(),
        }];
        let preview = diff(
            &Profile::default(),
            &sample(),
            Mode::Merge,
            &[Section::Extensions],
            &installed,
        );
        assert!(preview.sections.is_empty(), "{preview:?}");
        assert_eq!(preview.notes.len(), 1);
        assert!(preview.notes[0].contains("acme.tools 1.2.0"));
        let installed = [ExtensionRef {
            id: "acme.tools".into(),
            version: "0.1.0".into(),
        }];
        let preview = diff(
            &Profile::default(),
            &sample(),
            Mode::Merge,
            &[Section::Extensions],
            &installed,
        );
        assert!(preview.notes.is_empty(), "{preview:?}");
        assert!(!Section::Extensions.applies());
    }

    #[test]
    fn the_icon_theme_moves_between_settings_and_appearance() {
        let mut settings =
            object(&json!({ "workbench": { "icon_theme": "Material", "x": 1 }, "a": 1 }));
        assert_eq!(split_icon_theme(&mut settings).as_deref(), Some("Material"));
        assert_eq!(
            Value::Object(settings.clone()),
            json!({ "workbench": { "x": 1 }, "a": 1 })
        );
        join_icon_theme(&mut settings, Some("Seti"));
        assert_eq!(settings["workbench"]["icon_theme"], "Seti");
        let mut bare = object(&json!({ "workbench": { "icon_theme": "" } }));
        assert_eq!(split_icon_theme(&mut bare), None);
        assert!(bare.is_empty());
        join_icon_theme(&mut bare, None);
        assert!(bare.is_empty());
    }

    #[test]
    fn defaults_reset_every_applicable_section() {
        let reset = merge(
            &sample(),
            &Profile::defaults(),
            Mode::Replace,
            &Section::ALL,
        );
        assert_eq!(reset.settings, Some(Map::new()));
        assert_eq!(reset.keybindings, Some(Vec::new()));
        assert_eq!(reset.snippets, Some(BTreeMap::new()));
        assert_eq!(reset.appearance, Some(Appearance::default()));
        assert_eq!(reset.extensions, sample().extensions);
        assert_eq!(reset.ui_state, sample().ui_state);
    }
}
