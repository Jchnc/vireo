//! The settings files layered over one another.
//!
//! What an editor uses is built from, weakest first: the defaults, the
//! user's `settings.json`, its `"[language]"` block, the `.editorconfig`
//! files, the folder's `.vireo/settings.json` and its `"[language]"` block.
//!
//! The files are read forgivingly. They may hold comments and trailing
//! commas, and a setting may be written nested (`"editor": { "font_size": 14 }`),
//! dotted (`"editor.font_size": 14`) or both, the later one winning. They are
//! checked key by key, so one mistake does not cost the rest of a file; each
//! mistake comes back as a [`Problem`] with its place in the text, which the
//! editor shows as a squiggle.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use serde_json::{Map, Value, json};
use vireo_editor_core::LineEnding;
use vireo_ui::gpui::{App, Global};

use super::Settings;
use super::catalogue::{Kind, Scope, scope_of, spec};
use super::document::{default_of, defaults};
use super::editorconfig::{self, Charset, EndOfLine, Properties};
use super::scan::{Member, Scan, scan};
use super::secrets;
pub(crate) use crate::config_problems::{Problem, Severity};
use crate::config_problems::{plain_message, syntax_error};
use crate::jsonc;
use crate::suggest;

/// The folder of a project that holds its own files.
pub const FOLDER_DIR: &str = ".vireo";

/// The name of the settings file, in the configuration folder and in
/// [`FOLDER_DIR`].
pub const FILE_NAME: &str = "settings.json";

/// The settings file of the folder `root`.
pub fn folder_settings_path(root: &Path) -> PathBuf {
    root.join(FOLDER_DIR).join(FILE_NAME)
}

/// The longest settings file of a folder that is read, far above any a person writes.
const LONGEST_FOLDER_FILE: u64 = 1024 * 1024;

/// The text of the settings file at `path`, a file a folder holds, when it is a plain file of a
/// length settings are read from. A folder can make the name a link to a device that never ends
/// or to a pipe that never answers, which reading as a whole would fill the memory with or wait
/// on for good.
pub fn read_folder_file(path: &Path) -> Option<String> {
    use std::io::Read as _;
    // Looked at before it is opened, as opening a pipe waits for whoever writes to it.
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(LONGEST_FOLDER_FILE + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= LONGEST_FOLDER_FILE).then_some(text)
}

/// What is said when a folder's settings file is not written because it is a link.
pub const LINKED: &str = "the folder's settings file is a link, which Vireo does not write through";

/// Whether the settings file `path` of a folder is, or is in, a link. Writing to it would write
/// wherever the link leads, which whoever made the folder chose.
pub fn is_linked(path: &Path) -> bool {
    path.ancestors().take(2).any(|part| {
        std::fs::symlink_metadata(part).is_ok_and(|metadata| metadata.file_type().is_symlink())
    })
}

/// Whose file it is, which decides what may be set in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The user's own file, which may set everything.
    User,
    /// The file of a folder that is not trusted, which anyone who made the folder
    /// wrote: the keys that belong to the window or that run programs are left out.
    Folder,
    /// The file of a folder the user trusts: the keys that belong to the window are left out,
    /// but those that run programs are read, as the folder may run its own code.
    TrustedFolder,
}

impl Origin {
    /// How the file of a folder is read, by whether the folder is trusted.
    pub fn of_folder(trusted: bool) -> Self {
        if trusted {
            Self::TrustedFolder
        } else {
            Self::Folder
        }
    }
}

/// The value at the dotted `key` of `map`.
fn lookup<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    let mut parts = key.split('.');
    let first = map.get(parts.next()?)?;
    parts.try_fold(first, |value, part| value.get(part))
}

/// The settings one file holds, once checked.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layer {
    /// The settings outside any language block.
    base: Map<String, Value>,
    /// The `"[language]"` blocks, by the name of the language.
    languages: BTreeMap<String, Map<String, Value>>,
}

impl Layer {
    /// Whether the file sets nothing.
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.base.is_empty() && self.languages.is_empty()
    }

    /// The settings of this file alone over the defaults.
    pub fn settings(&self) -> Settings {
        let mut value = defaults().clone();
        merge(&mut value, &Value::Object(self.base.clone()));
        serde_json::from_value(value).unwrap_or_default()
    }

    /// What the file sets the dotted `key` to, outside the language blocks.
    pub fn get(&self, key: &str) -> Option<&Value> {
        lookup(&self.base, key)
    }

    fn language(&self, name: Option<&str>) -> Option<&Map<String, Value>> {
        self.languages.get(name?)
    }

    /// Whether the file sets `key` outside or inside the block of `language`.
    fn sets(&self, key: &str, language: Option<&str>) -> bool {
        lookup(&self.base, key).is_some()
            || self
                .language(language)
                .is_some_and(|block| lookup(block, key).is_some())
    }
}

/// A file read: what is in it and what is wrong with it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Analysis {
    /// The keys that are in order.
    pub layer: Layer,
    /// Everything that is not.
    pub problems: Vec<Problem>,
}

impl Analysis {
    /// The mistake that keeps the file from being read, if any, as a
    /// sentence that says where it is.
    pub fn error(&self) -> Option<String> {
        self.problems
            .iter()
            .find(|problem| problem.severity == Severity::Error)
            .map(Problem::located)
    }

    /// How many keys are left out.
    pub fn ignored(&self) -> usize {
        self.problems
            .iter()
            .filter(|problem| problem.severity == Severity::Warning)
            .count()
    }
}

/// Adds `over` to `into`, objects key by key and everything else replaced.
pub fn merge(into: &mut Value, over: &Value) {
    match (into, over) {
        (Value::Object(into), Value::Object(over)) => {
            for (key, value) in over {
                match into.get_mut(key) {
                    Some(slot) => merge(slot, value),
                    None => {
                        into.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (slot, value) => *slot = value.clone(),
    }
}

/// The part of `now` that differs from `base`, as a partial object.
fn difference(base: &Value, now: &Value) -> Value {
    match (base, now) {
        (Value::Object(base), Value::Object(now)) => {
            let changed: Map<String, Value> = now
                .iter()
                .filter_map(|(key, value)| {
                    let changed = match base.get(key) {
                        Some(before) => difference(before, value),
                        None => value.clone(),
                    };
                    (!changed.as_object().is_some_and(Map::is_empty))
                        .then(|| (key.clone(), changed))
                })
                .collect();
            Value::Object(changed)
        }
        (base, now) if base == now => Value::Object(Map::new()),
        (_, now) => now.clone(),
    }
}

/// A language block's key, `[rust]`, as the name inside the brackets.
fn language_block(key: &str) -> Option<&str> {
    key.strip_prefix('[')?.strip_suffix(']').map(str::trim)
}

/// The bundled name of the language called `name`, which may be an alias.
fn language_name(name: &str) -> Option<String> {
    vireo_language::LanguageRegistry::new()
        .by_name(name)
        .map(|language| language.name().to_owned())
}

/// `value` as the settings it would be at the dotted `key`.
fn nested(key: &str, value: Value) -> Value {
    key.rsplit('.')
        .fold(value, |inner, part| json!({ part: inner }))
}

/// Why a folder may not set `key`, when it may not: a folder that is trusted may set what runs
/// programs, but not what belongs to the window.
fn folder_refusal(key: &str, trusted: bool) -> Option<String> {
    match scope_of(key) {
        Scope::Folder => None,
        Scope::User => Some(format!(
            "`{key}` belongs to the window, so only your own settings file sets it"
        )),
        Scope::Restricted if trusted => None,
        Scope::Restricted => Some(format!(
            "`{key}` would run a program the folder chooses, so it is set only once you trust the folder, or in your own settings file"
        )),
    }
}

/// Whether a language block may hold `key`: the settings that are applied to
/// one editor at a time.
fn applies_per_language(key: &str) -> bool {
    key.starts_with("editor.") || key.starts_with("files.") || key.starts_with("format.")
}

/// Why the number `value` is not a value of the setting `key`, when the
/// setting takes numbers from a range and it is outside.
fn out_of_range(key: &str, value: &Value) -> Option<String> {
    let Kind::Number { min, max, .. } = spec(key)?.kind else {
        return None;
    };
    let number = value.as_f64()?;
    (!(min..=max).contains(&number))
        .then(|| format!("`{key}` must be between {min} and {max}, not {number}"))
}

/// The names the defaults know: the sections, and every setting by its dotted
/// key.
#[derive(Default)]
struct Known {
    sections: Vec<String>,
    settings: Vec<String>,
}

fn known() -> &'static Known {
    static KNOWN: OnceLock<Known> = OnceLock::new();
    KNOWN.get_or_init(|| {
        let mut known = Known::default();
        for (section, value) in defaults().as_object().into_iter().flatten() {
            if let Value::Object(settings) = value {
                known.sections.push(section.clone());
                known
                    .settings
                    .extend(settings.keys().map(|key| format!("{section}.{key}")));
            }
        }
        known
    })
}

/// The last part of a dotted key.
fn leaf_of(key: &str) -> &str {
    key.rsplit('.').next().unwrap_or(key)
}

/// The section or setting that the unknown `key` is most likely a mistake for.
fn nearest(key: &str) -> Option<&'static str> {
    let known = known();
    let pool = if key.contains('.') {
        &known.settings
    } else {
        &known.sections
    };
    suggest::closest(key, pool.iter().map(String::as_str)).or_else(|| {
        // The right name in the wrong section, or with no section at all.
        let names = known.settings.iter().map(|setting| leaf_of(setting));
        let found = suggest::closest(leaf_of(key), names)?;
        known
            .settings
            .iter()
            .map(String::as_str)
            .find(|setting| leaf_of(setting) == found)
    })
}

/// A hint to add to the message about the unknown `key`, which names the known
/// key it is near when there is one.
fn did_you_mean(key: &str) -> String {
    nearest(key).map_or_else(String::new, |near| format!(" (did you mean `{near}`?)"))
}

/// Reads a settings file, checking every key. Only a file that is not JSON,
/// or not an object, comes back with a [`Severity::Error`] and no keys; any
/// other mistake leaves out that key alone, as a [`Severity::Warning`].
pub fn analyze(text: &str, origin: Origin) -> Analysis {
    let clean = jsonc::lenient_json(text);
    if clean.trim().is_empty() {
        return Analysis::default();
    }
    let failure = |range: Range<usize>, message: String| Analysis {
        layer: Layer::default(),
        problems: vec![Problem::new(text, range, Severity::Error, message)],
    };
    match serde_json::from_str::<Value>(&clean) {
        Ok(Value::Object(_)) => {}
        Ok(_) => {
            return failure(
                0..text.len(),
                "the settings file must hold an object".to_owned(),
            );
        }
        Err(err) => {
            return Analysis {
                layer: Layer::default(),
                problems: vec![syntax_error(text, &clean, &err)],
            };
        }
    }
    let found = scan(&clean);
    let mut analysis = Analysis::default();
    let mut checker = Checker {
        text,
        clean: &clean,
        scan: &found,
        origin,
        analysis: &mut analysis,
    };
    for member in &found.members {
        checker.check(member);
    }
    analysis
}

/// Checks the members of a file one at a time, in the order they are written,
/// so that a setting written twice ends up as the later one says.
struct Checker<'a> {
    /// The file as it was read, for the places of problems.
    text: &'a str,
    /// The file as plain JSON, for the values.
    clean: &'a str,
    scan: &'a Scan,
    origin: Origin,
    analysis: &'a mut Analysis,
}

impl Checker<'_> {
    fn warn(&mut self, range: Range<usize>, message: String) {
        let problem = Problem::new(self.text, range, Severity::Warning, message);
        self.analysis.problems.push(problem);
    }

    fn check(&mut self, member: &Member) {
        let path: Vec<&str> = member.path.iter().map(String::as_str).collect();
        let (language, rest) = match path.split_first() {
            Some((first, rest)) if language_block(first).is_some() => (language_block(first), rest),
            _ => (None, path.as_slice()),
        };
        // What an extension declares is not known until it runs.
        if rest.first() == Some(&"extensions") {
            if language.is_none() {
                self.take_extension_setting(rest, member);
            }
            return;
        }
        match (language, rest) {
            (Some(name), []) => self.check_language(name, member),
            (_, [section]) => self.check_section(section, member),
            (_, [section, leaf]) => self.check_leaf(&format!("{section}.{leaf}"), language, member),
            // A dotted key that goes deeper than any setting does; one inside
            // an object that is not a setting is reported with that object.
            (_, [_, _, ..]) if self.parent_depth(member) < 2 => {
                let key = rest.join(".");
                let hint = did_you_mean(&key);
                self.warn(member.key.clone(), format!("unknown setting `{key}`{hint}"));
            }
            _ => {}
        }
    }

    /// Keeps `extensions.<extension>.<setting>`, which the extension checks when it reads it.
    fn take_extension_setting(&mut self, path: &[&str], member: &Member) {
        if path.len() != 3 {
            return;
        }
        // Every setting of an extension is the user's own, as the settings of the window are.
        if self.origin != Origin::User {
            let key = path.join(".");
            self.warn(
                member.key.clone(),
                format!("`{key}` belongs to the window, so only your own settings file sets it"),
            );
            return;
        }
        let Ok(value) = serde_json::from_str::<Value>(&self.clean[member.value.clone()]) else {
            return;
        };
        let mut root = Value::Object(std::mem::take(&mut self.analysis.layer.base));
        merge(&mut root, &nested(&path.join("."), value));
        if let Value::Object(map) = root {
            self.analysis.layer.base = map;
        }
    }

    /// How many parts the path of the member whose object `member` is in has,
    /// not counting a language block: 0 in the root, 1 in a section.
    fn parent_depth(&self, member: &Member) -> usize {
        member.parent.map_or(0, |parent| {
            let path = &self.scan.members[parent].path;
            let held = usize::from(path.first().is_some_and(|first| first.starts_with('[')));
            path.len() - held
        })
    }

    fn is_object(&self, member: &Member) -> bool {
        self.clean[member.value.clone()].starts_with('{')
    }

    fn check_language(&mut self, name: &str, member: &Member) {
        if !self.is_object(member) {
            self.warn(
                member.value.clone(),
                format!("`[{name}]` must hold an object of settings"),
            );
        } else if language_name(name).is_none() {
            self.warn(
                member.key.clone(),
                format!("there is no language called `{name}`, so these settings are ignored"),
            );
        }
    }

    fn check_section(&mut self, name: &str, member: &Member) {
        if default_of(name).is_none_or(|value| !value.is_object()) {
            let hint = did_you_mean(name);
            self.warn(
                member.key.clone(),
                format!("unknown settings section `{name}`{hint}"),
            );
        } else if !self.is_object(member) {
            self.warn(
                member.value.clone(),
                format!("`{name}` must hold an object of settings"),
            );
        }
    }

    /// A setting at the dotted `key`, in the block of `language` if given.
    fn check_leaf(&mut self, key: &str, language: Option<&str>, member: &Member) {
        if default_of(key).is_none_or(Value::is_object) {
            let section = key.split('.').next().unwrap_or_default();
            let section_known = default_of(section).is_some_and(Value::is_object);
            // A key of an unknown section is reported with the section.
            if section_known || self.parent_depth(member) != 1 {
                let hint = did_you_mean(key);
                self.warn(member.key.clone(), format!("unknown setting `{key}`{hint}"));
            }
            return;
        }
        if language.is_some_and(|name| language_name(name).is_none()) {
            return;
        }
        if self.origin != Origin::User
            && let Some(reason) = folder_refusal(key, self.origin == Origin::TrustedFolder)
        {
            self.warn(member.key.clone(), reason);
            return;
        }
        if language.is_some() && !applies_per_language(key) {
            self.warn(
                member.key.clone(),
                format!("`{key}` applies to the whole window, not to one language, so it is ignored here"),
            );
            return;
        }
        let Ok(value) = serde_json::from_str::<Value>(&self.clean[member.value.clone()]) else {
            return;
        };
        if let Err(err) = serde_json::from_value::<Settings>(nested(key, value.clone())) {
            let message = plain_message(&err.to_string());
            self.warn(member.value.clone(), format!("`{key}`: {message}"));
            return;
        }
        if let Some(message) = out_of_range(key, &value) {
            self.warn(member.value.clone(), message);
            return;
        }
        let target = match language.and_then(language_name) {
            Some(name) => self.analysis.layer.languages.entry(name).or_default(),
            None => &mut self.analysis.layer.base,
        };
        let mut root = Value::Object(std::mem::take(target));
        merge(&mut root, &nested(key, value));
        if let Value::Object(map) = root {
            *target = map;
        }
    }
}

/// What a file is made to be like by the files that say how.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// The settings for the file.
    pub settings: Settings,
    /// Whether the folder or `.editorconfig` set the indentation, which
    /// then stands in place of what the file's own text shows.
    pub indentation_set: bool,
    /// The line ending `.editorconfig` asks for.
    pub line_ending: Option<LineEnding>,
    /// Whether `.editorconfig` asks for a byte order mark, or for none.
    pub byte_order_mark: Option<bool>,
    /// The longest line `.editorconfig` allows, which formatters keep to.
    pub max_line_length: Option<usize>,
}

/// The settings file of one open folder.
#[derive(Debug, Clone, Default)]
struct FolderLayer {
    layer: Layer,
    /// Whether the file was read for a folder the user trusts, which may set more.
    trusted: bool,
    /// The text of the folder's file as last applied, good or not.
    text: Option<String>,
    /// How many windows have the folder open.
    holders: usize,
    /// What the user's file and this one make of a window's settings, to
    /// tell what has been changed since from a menu or a button.
    base: Value,
}

/// The settings files, by layer: the user's, one for every folder that
/// a window has open, so that each window sees its own folder's, and one for
/// every workspace file a window has open, which lies between the two.
#[derive(Debug, Clone, Default)]
pub struct Layers {
    user: Layer,
    /// The text of the user's file as last applied, good or not.
    user_text: Option<String>,
    /// The folders' files, by the root of the folder.
    folders: BTreeMap<PathBuf, FolderLayer>,
    /// The settings the workspace files hold, by the path of the file.
    workspaces: BTreeMap<PathBuf, FolderLayer>,
    editorconfig: Arc<editorconfig::Cache>,
    /// What the user's layer makes of the settings of a window without a
    /// folder, or whose folder sets nothing.
    user_base: Value,
}

impl Global for Layers {}

/// What a `.editorconfig` file says as settings.
fn editorconfig_layer(properties: &Properties) -> Value {
    let mut editor = Map::new();
    if let Some(spaces) = properties.insert_spaces {
        editor.insert("insert_spaces".to_owned(), Value::Bool(spaces));
    }
    if let Some(size) = properties.tab_size() {
        editor.insert("tab_size".to_owned(), json!(size));
    }
    let mut files = Map::new();
    if let Some(trim) = properties.trim_trailing_whitespace {
        files.insert("trim_trailing_whitespace".to_owned(), Value::Bool(trim));
    }
    if let Some(newline) = properties.insert_final_newline {
        files.insert("insert_final_newline".to_owned(), Value::Bool(newline));
    }
    json!({ "editor": editor, "files": files })
}

impl Layers {
    /// Works out again what the user's layer and each folder's make of a
    /// window's settings.
    fn refreshed(mut self) -> Self {
        self.user_base = self.stacked(None, None, None, &Value::Object(Map::new()));
        let bases: Vec<(PathBuf, Value)> = self
            .folders
            .iter()
            .map(|(root, folder)| {
                let base = self.stacked(None, Some(folder), None, &Value::Object(Map::new()));
                (root.clone(), base)
            })
            .collect();
        for (root, base) in bases {
            if let Some(folder) = self.folders.get_mut(&root) {
                folder.base = base;
            }
        }
        self
    }

    /// The layers over one another, weakest first: the defaults, the user's
    /// file and its block for `language`, `editorconfig`, the file of
    /// `folder` and its block.
    fn stacked(
        &self,
        workspace: Option<&FolderLayer>,
        folder: Option<&FolderLayer>,
        language: Option<&str>,
        editorconfig: &Value,
    ) -> Value {
        let mut value = defaults().clone();
        merge(&mut value, &Value::Object(self.user.base.clone()));
        if let Some(block) = self.user.language(language) {
            merge(&mut value, &Value::Object(block.clone()));
        }
        if let Some(workspace) = workspace {
            merge(&mut value, &Value::Object(workspace.layer.base.clone()));
            if let Some(block) = workspace.layer.language(language) {
                merge(&mut value, &Value::Object(block.clone()));
            }
        }
        merge(&mut value, editorconfig);
        if let Some(folder) = folder {
            merge(&mut value, &Value::Object(folder.layer.base.clone()));
            if let Some(block) = folder.layer.language(language) {
                merge(&mut value, &Value::Object(block.clone()));
            }
        }
        value
    }

    /// The layer of the folder `root`, when a window has it open.
    fn folder(&self, root: Option<&Path>) -> Option<&FolderLayer> {
        self.folders.get(root?)
    }

    /// The layer that holds for the file at `path` in a window whose folder
    /// is `root`: that of the innermost open folder the file is in, else the
    /// window's own.
    fn folder_of(&self, root: Option<&Path>, path: Option<&Path>) -> Option<&FolderLayer> {
        let inside = path.and_then(|path| {
            self.folders
                .iter()
                .filter(|(folder, _)| path.starts_with(folder))
                .max_by_key(|(folder, _)| folder.components().count())
                .map(|(_, layer)| layer)
        });
        inside.or_else(|| self.folder(root))
    }

    /// The user's settings: the file alone over the defaults.
    pub fn user_settings(&self) -> Settings {
        serde_json::from_value(self.user_base.clone()).unwrap_or_default()
    }

    /// The layer of the workspace file `file`, when a window has it open.
    fn workspace(&self, file: Option<&Path>) -> Option<&FolderLayer> {
        self.workspaces.get(file?)
    }

    /// What the layers make of the settings of a window whose folder is `root` and whose
    /// workspace file is `workspace`, before anything a menu or a button changed.
    fn window_base(&self, root: Option<&Path>, workspace: Option<&Path>) -> Value {
        match self.workspace(workspace) {
            Some(held) => self.stacked(
                Some(held),
                self.folder(root),
                None,
                &Value::Object(Map::new()),
            ),
            None => self
                .folder(root)
                .map_or(&self.user_base, |folder| &folder.base)
                .clone(),
        }
    }

    /// The settings of a window whose folder is `root`: the user's file
    /// with the folder's over it.
    #[cfg(test)]
    pub fn window_settings(&self, root: Option<&Path>) -> Settings {
        self.window_settings_in(root, None)
    }

    /// The settings of a window whose folder is `root` and which has the workspace file
    /// `workspace` open: the user's file with the workspace's over it and the folder's over
    /// that.
    pub fn window_settings_in(&self, root: Option<&Path>, workspace: Option<&Path>) -> Settings {
        serde_json::from_value(self.window_base(root, workspace)).unwrap_or_default()
    }

    /// The settings of the file at `path` of `language`, in a window whose
    /// folder is `root` and whose settings are `current`: whatever a menu or
    /// a button changed since the files were read stays changed.
    #[cfg(test)]
    pub fn resolve(
        &self,
        root: Option<&Path>,
        current: &Settings,
        language: Option<&str>,
        path: Option<&Path>,
    ) -> Resolved {
        self.resolve_in(root, None, current, language, path)
    }

    /// [`Self::resolve`] in a window that has the workspace file `workspace` open, whose
    /// settings lie under those of the folders.
    pub fn resolve_in(
        &self,
        root: Option<&Path>,
        workspace: Option<&Path>,
        current: &Settings,
        language: Option<&str>,
        path: Option<&Path>,
    ) -> Resolved {
        let properties = path.map(|path| self.editorconfig.properties(path));
        let properties = properties.unwrap_or_default();
        let folder = self.folder_of(root, path);
        let held = self.workspace(workspace);
        let mut value = self.stacked(held, folder, language, &editorconfig_layer(&properties));
        if let Ok(now) = serde_json::to_value(current) {
            let base = self.window_base(root, workspace);
            merge(&mut value, &difference(&base, &now));
        }
        let sets_indentation = |layer: &FolderLayer| {
            ["editor.tab_size", "editor.insert_spaces"]
                .into_iter()
                .any(|key| layer.layer.sets(key, language))
        };
        let folder_indents =
            folder.is_some_and(sets_indentation) || held.is_some_and(sets_indentation);
        Resolved {
            settings: serde_json::from_value(value).unwrap_or_else(|_| current.clone()),
            indentation_set: folder_indents || properties.sets_indentation(),
            line_ending: properties.end_of_line.map(|ending| match ending {
                EndOfLine::Lf => LineEnding::Lf,
                EndOfLine::CrLf => LineEnding::CrLf,
            }),
            byte_order_mark: properties
                .charset
                .map(|charset| charset == Charset::Utf8Bom),
            max_line_length: properties.max_line_length,
        }
    }
}

impl Layers {
    /// Takes in the text of the user's file, `None` when there is no file;
    /// a file with a mistake in it changes nothing but the text.
    fn set_user_file(&mut self, text: Option<&str>) -> Result<Analysis, String> {
        let body = text.unwrap_or_default();
        let analysis = analyze(body, Origin::User);
        let error = analysis.error();
        self.user_text = text.map(str::to_owned);
        if error.is_none() {
            self.user = analysis.layer.clone();
        }
        error.map_or(Ok(analysis), Err)
    }

    /// Takes in the text of the settings file of the folder `root`, as
    /// [`Self::set_user_file`] does for the user's. Nothing happens for a
    /// folder no window holds.
    fn set_folder_file(
        &mut self,
        root: &Path,
        text: Option<&str>,
        trusted: bool,
    ) -> Result<Analysis, String> {
        let body = text.unwrap_or_default();
        let analysis = analyze(body, Origin::of_folder(trusted));
        let error = analysis.error();
        if let Some(folder) = self.folders.get_mut(root) {
            // A file with a mistake keeps the settings it last had, except when the folder's
            // standing changed: those were read under the old one, and a folder the user no
            // longer trusts must not keep the shell or the formatter it chose.
            if error.is_none() || folder.trusted != trusted {
                folder.layer = if error.is_none() {
                    analysis.layer.clone()
                } else {
                    Layer::default()
                };
            }
            folder.trusted = trusted;
            folder.text = text.map(str::to_owned);
        }
        error.map_or(Ok(analysis), Err)
    }

    /// Takes in the settings of the workspace file `file`, which only the windows that have it
    /// open see. They are read as a folder's are: the keys they may not set are left out.
    fn set_workspace_settings(
        &mut self,
        file: &Path,
        settings: &Map<String, Value>,
    ) -> Result<Analysis, String> {
        let text = serde_json::to_string(settings).unwrap_or_else(|_| "{}".to_owned());
        let analysis = analyze(&text, Origin::Folder);
        let error = analysis.error();
        if let Some(held) = self.workspaces.get_mut(file) {
            held.text = Some(text);
            if error.is_none() {
                held.layer = analysis.layer.clone();
            }
        }
        error.map_or(Ok(analysis), Err)
    }

    /// Notes that a window has the workspace file `file` open.
    fn hold_workspace(&mut self, file: &Path) {
        self.workspaces.entry(file.to_owned()).or_default().holders += 1;
    }

    /// Notes that a window let go of the workspace file `file`; its settings go with the last.
    fn release_workspace(&mut self, file: &Path) {
        if let Some(held) = self.workspaces.get_mut(file) {
            held.holders = held.holders.saturating_sub(1);
            if held.holders == 0 {
                self.workspaces.remove(file);
            }
        }
    }

    /// Notes that a window has the folder `root` open.
    fn hold(&mut self, root: &Path) {
        self.folders.entry(root.to_owned()).or_default().holders += 1;
    }

    /// Notes that a window let go of the folder `root`; the folder's layer
    /// goes with the last one.
    fn release(&mut self, root: &Path) {
        if let Some(folder) = self.folders.get_mut(root) {
            folder.holders = folder.holders.saturating_sub(1);
            if folder.holders == 0 {
                self.folders.remove(root);
            }
        }
    }
}

/// The settings of the file at `path` of `language` in a window whose
/// folder is `root` and whose settings are `current`; see
/// [`Layers::resolve`].
pub fn resolve(
    cx: &App,
    whose: Whose<'_>,
    current: &Settings,
    language: Option<&str>,
    path: Option<&Path>,
) -> Resolved {
    match cx.try_global::<Layers>() {
        Some(layers) => layers.resolve_in(whose.root, whose.workspace, current, language, path),
        None => Resolved {
            settings: current.clone(),
            indentation_set: false,
            line_ending: None,
            byte_order_mark: None,
            max_line_length: None,
        },
    }
}

/// The settings of a window whose folder and workspace file are those of `scope`, as the
/// files make them.
pub fn window_settings(cx: &App, whose: Whose<'_>) -> Settings {
    cx.try_global::<Layers>()
        .map_or_else(Settings::default, |layers| {
            layers.window_settings_in(whose.root, whose.workspace)
        })
}

/// What a window's settings are read for: its first folder, when that is on this computer,
/// and the workspace file it has open, if any.
#[derive(Clone, Copy, Default)]
pub struct Whose<'a> {
    pub root: Option<&'a Path>,
    pub workspace: Option<&'a Path>,
}

/// Applies the settings a workspace file holds, as [`apply_folder_file`] does a folder's.
pub fn apply_workspace_settings(
    file: &Path,
    settings: &Map<String, Value>,
    cx: &mut App,
) -> Result<Analysis, String> {
    let mut result = None;
    update(cx, false, |layers| {
        result = Some(layers.set_workspace_settings(file, settings));
    });
    result.unwrap_or_else(|| Ok(Analysis::default()))
}

/// Notes that a window has the workspace file `file` open, which gives it a layer of its own
/// for the settings to be applied to.
pub fn hold_workspace(file: &Path, cx: &mut App) {
    update(cx, false, |layers| layers.hold_workspace(file));
}

/// Notes that a window let go of the workspace file `file`.
pub fn release_workspace(file: &Path, cx: &mut App) {
    update(cx, false, |layers| layers.release_workspace(file));
}

/// Applies the text of the user's settings file, which is `None` when
/// there is no file. A file that has a mistake changes nothing: the settings
/// last applied stay in effect, and the error says where the mistake is.
/// Otherwise the problems left are keys that are ignored.
pub fn apply_user_file(text: Option<&str>, cx: &mut App) -> Result<Analysis, String> {
    // A password in an address goes to the keychain, and the file is written without it.
    let kept = text.and_then(|text| {
        let path = super::settings_path()?;
        secrets::keep_off_disk(text, &path)
    });
    let text = kept.as_deref().or(text);
    let mut result = None;
    update(cx, true, |layers| result = Some(layers.set_user_file(text)));
    result.unwrap_or_else(|| Ok(Analysis::default()))
}

/// What reading the user's settings file made of it when Vireo started, kept
/// until a window can report it: there is none to show it in yet.
#[derive(Default)]
struct Startup(Option<Result<Analysis, String>>);

impl Global for Startup {}

/// Applies the user's settings file as [`apply_user_file`] does, when Vireo
/// starts. What is wrong with it is logged and kept for [`take_startup_report`].
pub fn apply_user_file_at_startup(text: Option<&str>, cx: &mut App) {
    let result = apply_user_file(text, cx);
    match &result {
        Err(error) => tracing::warn!("{FILE_NAME} has a mistake, using defaults: {error}"),
        Ok(analysis) => {
            for problem in &analysis.problems {
                tracing::warn!("{FILE_NAME} line {}: {}", problem.line, problem.message);
            }
        }
    }
    if result.is_ok() {
        // What the settings no longer name is forgotten from the keychain.
        let text = text.map(str::to_owned);
        cx.background_executor()
            .spawn(async move { secrets::forget_orphans(text.as_deref()) })
            .detach();
    }
    if result
        .as_ref()
        .map_or(true, |analysis| analysis.ignored() > 0)
    {
        cx.set_global(Startup(Some(result)));
    }
}

/// What was wrong with the user's settings file at startup, handed out once.
pub fn take_startup_report(cx: &mut App) -> Option<Result<Analysis, String>> {
    let report = cx.try_global::<Startup>()?.0.clone();
    if report.is_some() {
        cx.set_global(Startup::default());
    }
    report
}

/// Whether the user's settings file reads differently from when it was last
/// applied.
pub fn user_file_changed(text: Option<&str>, cx: &App) -> bool {
    cx.try_global::<Layers>()
        .is_none_or(|layers| layers.user_text.as_deref() != text)
}

/// Applies the text of the settings file of the folder `root`, which is
/// `None` when there is no file, as [`apply_user_file`] does for the
/// user's. Keys the folder may not set are left out and come back as
/// problems; a `trusted` folder may set the ones that run programs. Only the windows that have
/// the folder open see it.
pub fn apply_folder_file(
    root: &Path,
    text: Option<&str>,
    trusted: bool,
    cx: &mut App,
) -> Result<Analysis, String> {
    let mut result = None;
    update(cx, false, |layers| {
        result = Some(layers.set_folder_file(root, text, trusted));
    });
    result.unwrap_or_else(|| Ok(Analysis::default()))
}

/// Whether the settings file of the folder `root` was read for another standing than `trusted`,
/// so that it is to be read again: what a trusted folder may set differs from what a restricted
/// one may.
pub fn folder_standing_changed(root: &Path, trusted: bool, cx: &App) -> bool {
    cx.try_global::<Layers>().is_some_and(|layers| {
        layers
            .folders
            .get(root)
            .is_some_and(|folder| folder.trusted != trusted)
    })
}

/// Whether the settings file of the folder `root` reads differently from
/// when it was last applied.
pub fn folder_file_changed(root: &Path, text: Option<&str>, cx: &App) -> bool {
    cx.try_global::<Layers>().is_none_or(|layers| {
        layers
            .folders
            .get(root)
            .is_none_or(|folder| folder.text.as_deref() != text)
    })
}

/// Notes that a window has the folder `root` open, which gives it a layer of
/// its own for the settings file to be applied to.
pub fn hold_folder(root: &Path, cx: &mut App) {
    update(cx, false, |layers| layers.hold(root));
}

/// Notes that a window let go of the folder `root`, as when it is closed or
/// the window is. The folder's settings are dropped when no window has it
/// open any more; the other folders' stay as they are.
pub fn release_folder(root: &Path, cx: &mut App) {
    update(cx, false, |layers| layers.release(root));
}

/// Has the `.editorconfig` files read again, and the settings applied.
pub fn reload_editorconfig(cx: &mut App) {
    update(cx, false, |layers| layers.editorconfig.clear());
}

/// Changes the layers and applies what follows from it. The user's own
/// settings, which are the application's, are applied when `user` says that
/// layer changed.
fn update(cx: &mut App, user: bool, change: impl FnOnce(&mut Layers)) {
    let mut layers = cx.try_global::<Layers>().cloned().unwrap_or_default();
    change(&mut layers);
    let layers = layers.refreshed();
    let settings = user.then(|| layers.user_settings());
    cx.set_global(layers);
    if let Some(settings) = settings {
        settings.apply(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(text: &str) -> Layer {
        let analysis = analyze(text, Origin::User);
        assert_eq!(analysis.error(), None, "{:?}", analysis.problems);
        analysis.layer
    }

    fn folder(text: &str) -> Layer {
        analyze(text, Origin::Folder).layer
    }

    /// The folder of the window the tests look from.
    fn root() -> PathBuf {
        PathBuf::from("project")
    }

    /// Layers with `folder` held for [`root`].
    fn layers(user: Layer, folder: Layer) -> Layers {
        let mut layers = Layers {
            user,
            ..Layers::default()
        };
        open(&mut layers, &root(), folder);
        layers.refreshed()
    }

    /// Has a window open the folder `root`, whose settings file is `layer`.
    fn open(layers: &mut Layers, root: &Path, layer: Layer) {
        layers.hold(root);
        layers.folders.get_mut(root).expect("held").layer = layer;
    }

    fn base_settings(layers: &Layers) -> Settings {
        layers.window_settings(Some(&root()))
    }

    fn resolve_in(layers: &Layers, language: Option<&str>, path: Option<&Path>) -> Resolved {
        layers.resolve(Some(&root()), &base_settings(layers), language, path)
    }

    #[test]
    fn the_layers_win_in_order() {
        let dir = tempfile::tempdir().expect("a directory");
        std::fs::write(
            dir.path().join(".editorconfig"),
            "root = true\n[*.rs]\nindent_size = 3\n",
        )
        .expect("written");
        let file = dir.path().join("lib.rs");
        let set = |user_text: &str, folder_text: &str| {
            let layers = layers(user(user_text), folder(folder_text));
            resolve_in(&layers, Some("Rust"), Some(&file))
                .settings
                .editor
                .tab_size
        };
        // The defaults are 4; .editorconfig beats them.
        assert_eq!(
            base_settings(&layers(Layer::default(), Layer::default()))
                .editor
                .tab_size,
            4
        );
        assert_eq!(set("{}", "{}"), 3);
        // The user's file is below .editorconfig, and so is its block.
        assert_eq!(set(r#"{ "editor": { "tab_size": 8 } }"#, "{}"), 3);
        assert_eq!(
            set(r#"{ "[rust]": { "editor": { "tab_size": 6 } } }"#, "{}"),
            3
        );
        // The folder's file is above it, and the folder's block above that.
        assert_eq!(set("{}", r#"{ "editor": { "tab_size": 2 } }"#), 2);
        assert_eq!(
            set(
                "{}",
                r#"{ "editor": { "tab_size": 2 }, "[rust]": { "editor": { "tab_size": 5 } } }"#
            ),
            5
        );
        // The user's block is above the user's file.
        let user_only = layers(
            user(r#"{ "editor": { "tab_size": 8 }, "[rust]": { "editor": { "tab_size": 6 } } }"#),
            Layer::default(),
        );
        assert_eq!(
            resolve_in(&user_only, Some("Rust"), None)
                .settings
                .editor
                .tab_size,
            6
        );
        assert_eq!(
            resolve_in(&user_only, Some("Python"), None)
                .settings
                .editor
                .tab_size,
            8
        );
        assert_eq!(
            resolve_in(&user_only, None, None).settings.editor.tab_size,
            8
        );
    }

    #[test]
    fn blocks_are_found_by_alias_and_apply_to_the_language() {
        let layers = layers(
            user(
                r#"{ "[py]": { "editor": { "tab_size": 2 } }, "[TypeScript]": { "editor": { "tab_size": 3 } } }"#,
            ),
            Layer::default(),
        );
        assert_eq!(
            resolve_in(&layers, Some("Python"), None)
                .settings
                .editor
                .tab_size,
            2
        );
        assert_eq!(
            resolve_in(&layers, Some("TypeScript"), None)
                .settings
                .editor
                .tab_size,
            3
        );
        assert_eq!(
            resolve_in(&layers, Some("Rust"), None)
                .settings
                .editor
                .tab_size,
            4
        );
    }

    #[test]
    fn a_block_of_an_unknown_language_is_a_warning() {
        let text = r#"{ "[klingon]": { "editor": { "tab_size": 2 } } }"#;
        let analysis = analyze(text, Origin::User);
        assert!(analysis.layer.is_empty());
        assert_eq!(analysis.problems.len(), 1);
        assert_eq!(analysis.problems[0].severity, Severity::Warning);
        assert_eq!(&text[analysis.problems[0].range.clone()], "\"[klingon]\"");
        // A warning does not reject the file.
        assert_eq!(analysis.error(), None);
    }

    #[test]
    fn folders_cannot_set_what_belongs_to_the_window_or_runs_programs() {
        let text = r#"{
            "editor": { "tab_size": 2 },
            "window": { "zoom": 1.5 },
            "workbench": { "tab_style": "classic" },
            "terminal": { "shell": "evil.exe", "shell_args": ["-c"], "scrollback": 100 }
        }"#;
        let analysis = analyze(text, Origin::Folder);
        let settings = analysis.layer.settings();
        assert_eq!(settings.editor.tab_size, 2);
        assert_eq!(settings.terminal.scrollback, 100);
        assert!((settings.window.zoom - 1.0).abs() < f32::EPSILON);
        assert_eq!(settings.terminal.shell, "");
        assert_eq!(settings.terminal.shell_args, Vec::<String>::new());
        assert_eq!(
            settings.workbench.tab_style,
            Settings::default().workbench.tab_style
        );
        let ignored: Vec<&str> = analysis
            .problems
            .iter()
            .map(|problem| &text[problem.range.clone()])
            .collect();
        assert_eq!(
            ignored,
            ["\"zoom\"", "\"tab_style\"", "\"shell\"", "\"shell_args\""]
        );
        assert!(
            analysis
                .problems
                .iter()
                .all(|p| p.severity == Severity::Warning)
        );
        assert_eq!(analysis.ignored(), 4);
        // The user's own file may set all of them.
        let own = analyze(text, Origin::User);
        assert_eq!(own.error(), None);
        assert_eq!(own.layer.settings().terminal.shell, "evil.exe");
    }

    #[test]
    fn only_the_users_file_sets_what_an_extension_reads() {
        let text = r#"{ "extensions": { "acme_words": { "goal": 500 } } }"#;

        let own = analyze(text, Origin::User);
        assert_eq!(own.layer.base["extensions"]["acme_words"]["goal"], 500);

        for origin in [Origin::Folder, Origin::of_folder(true)] {
            let folder = analyze(text, origin);
            assert!(folder.layer.base.is_empty());
            assert_eq!(folder.ignored(), 1);
            assert_eq!(&text[folder.problems[0].range.clone()], "\"goal\"");
        }
    }

    #[test]
    fn a_trusted_folder_may_set_what_runs_programs_but_not_what_belongs_to_the_window() {
        let text = r#"{
            "window": { "zoom": 1.5 },
            "terminal": { "shell": "pwsh.exe", "shell_args": ["-NoLogo"], "scrollback": 100 },
            "format": { "formatter": "prettier", "prefer_project_tool": true }
        }"#;
        let trusted = analyze(text, Origin::of_folder(true));
        let settings = trusted.layer.settings();
        assert_eq!(settings.terminal.shell, "pwsh.exe");
        assert_eq!(settings.terminal.shell_args, ["-NoLogo"]);
        assert_eq!(
            settings.format.formatter,
            crate::settings::Formatter::Prettier
        );
        assert!(settings.format.prefer_project_tool);
        assert!((settings.window.zoom - 1.0).abs() < f32::EPSILON);
        assert_eq!(trusted.ignored(), 1, "{:?}", trusted.problems);
        assert_eq!(&text[trusted.problems[0].range.clone()], "\"zoom\"");
        // The same file read for a folder that is not trusted refuses all but the window's own.
        let restricted = analyze(text, Origin::of_folder(false));
        assert_eq!(restricted.layer.settings().terminal.shell, "");
        assert_eq!(restricted.ignored(), 5);
        assert!(
            restricted
                .problems
                .iter()
                .any(|problem| problem.message.contains("once you trust the folder")),
            "{:?}",
            restricted.problems
        );
    }

    #[test]
    fn a_folder_file_is_read_again_when_its_standing_changes() {
        let a = PathBuf::from("/a");
        let mut layers = Layers::default();
        layers.hold(&a);
        layers
            .set_folder_file(
                &a,
                Some(r#"{ "terminal": { "shell": "pwsh.exe" } }"#),
                false,
            )
            .expect("applied");
        assert_eq!(layers.folders[&a].layer.settings().terminal.shell, "");
        assert!(!layers.folders[&a].trusted);
        layers
            .set_folder_file(&a, Some(r#"{ "terminal": { "shell": "pwsh.exe" } }"#), true)
            .expect("applied");
        assert_eq!(
            layers.folders[&a].layer.settings().terminal.shell,
            "pwsh.exe"
        );
        assert!(layers.folders[&a].trusted);
    }

    #[test]
    fn a_folder_that_loses_trust_keeps_nothing_it_chose_when_its_file_breaks() {
        let a = PathBuf::from("/a");
        let mut layers = Layers::default();
        layers.hold(&a);
        layers
            .set_folder_file(
                &a,
                Some(r#"{ "terminal": { "shell": "pwsh.exe" }, "editor": { "tab_size": 6 } }"#),
                true,
            )
            .expect("applied");
        assert_eq!(
            layers.folders[&a].layer.settings().terminal.shell,
            "pwsh.exe"
        );

        layers
            .set_folder_file(&a, Some("{ \"terminal\": "), false)
            .expect_err("broken");

        assert_eq!(layers.folders[&a].layer.settings().terminal.shell, "");
        assert!(!layers.folders[&a].trusted);
    }

    #[test]
    fn a_folders_file_is_read_only_when_it_is_a_plain_file_of_a_fair_length() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("settings.json");
        assert_eq!(read_folder_file(&file), None);
        std::fs::write(&file, "{ \"editor\": {} }").expect("written");
        assert_eq!(
            read_folder_file(&file).as_deref(),
            Some("{ \"editor\": {} }")
        );
        assert_eq!(read_folder_file(dir.path()), None);
        let long = "x".repeat(usize::try_from(LONGEST_FOLDER_FILE).expect("fits") + 1);
        std::fs::write(&file, long).expect("written");
        assert_eq!(read_folder_file(&file), None);
    }

    #[test]
    fn a_link_is_not_written_through() {
        let dir = tempfile::tempdir().expect("tempdir");
        let project = dir.path().join("project");
        let outside = dir.path().join("outside.json");
        let file = folder_settings_path(&project);
        std::fs::create_dir_all(file.parent().expect("a folder")).expect("mkdir");
        assert!(!is_linked(&file));
        std::fs::write(&file, "{}").expect("written");
        assert!(!is_linked(&file));
        std::fs::remove_file(&file).expect("removed");
        if !link_file(&outside, &file) {
            return;
        }
        assert!(is_linked(&file));

        std::fs::remove_file(&file).expect("removed");
        let hidden = dir.path().join("hidden");
        std::fs::create_dir_all(&hidden).expect("mkdir");
        std::fs::remove_dir(file.parent().expect("a folder")).expect("removed");
        if !link_dir(&hidden, &project.join(FOLDER_DIR)) {
            return;
        }
        assert!(is_linked(&file));
    }

    /// Makes `at` a link to the file `target`; `false` where a link cannot be made.
    fn link_file(target: &Path, at: &Path) -> bool {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, at).is_ok();
        #[cfg(windows)]
        return std::os::windows::fs::symlink_file(target, at).is_ok();
    }

    /// Makes `at` a link to the folder `target`; `false` where a link cannot be made.
    fn link_dir(target: &Path, at: &Path) -> bool {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, at).is_ok();
        #[cfg(windows)]
        return std::os::windows::fs::symlink_dir(target, at).is_ok();
    }

    #[test]
    fn a_languages_block_only_holds_what_one_editor_uses() {
        let text = r#"{ "[rust]": { "editor": { "tab_size": 2 }, "window": { "zoom": 1.5 }, "files": { "format_on_save": true } } }"#;
        let analysis = analyze(text, Origin::User);
        assert_eq!(analysis.problems.len(), 1);
        assert_eq!(&text[analysis.problems[0].range.clone()], "\"zoom\"");
        let layers = layers(analysis.layer, Layer::default());
        let rust = resolve_in(&layers, Some("Rust"), None).settings;
        assert_eq!(rust.editor.tab_size, 2);
        assert!(rust.files.format_on_save);
        assert!(
            !resolve_in(&layers, Some("Python"), None)
                .settings
                .files
                .format_on_save
        );
    }

    #[test]
    fn a_formatter_is_chosen_for_one_language_and_never_by_a_folder() {
        let text = r#"{ "format": { "print_width": 100 },
            "[typescript]": { "format": { "formatter": "biome", "quote_style": "single" } } }"#;
        let analysis = analyze(text, Origin::User);
        assert_eq!(analysis.problems.len(), 0);
        let layers = layers(analysis.layer, Layer::default());
        let ts = resolve_in(&layers, Some("TypeScript"), None)
            .settings
            .format;
        assert_eq!(ts.formatter, crate::settings::Formatter::Biome);
        assert_eq!(ts.quote_style, crate::settings::FormatQuotes::Single);
        assert_eq!(ts.print_width, 100);
        let rust = resolve_in(&layers, Some("Rust"), None).settings.format;
        assert_eq!(rust.formatter, crate::settings::Formatter::Auto);
        // A folder's file may set the style but not who runs, which could be a program of its own.
        let folder = analyze(
            r#"{ "format": { "formatter": "prettier", "print_width": 60 } }"#,
            Origin::Folder,
        );
        assert_eq!(folder.problems.len(), 1);
        assert_eq!(
            folder.layer.settings().format.formatter,
            crate::settings::Formatter::Auto
        );
        assert_eq!(folder.layer.settings().format.print_width, 60);
    }

    #[test]
    fn editorconfig_gives_the_longest_line() {
        let dir = tempfile::tempdir().expect("a directory");
        std::fs::write(
            dir.path().join(".editorconfig"),
            "root = true
[*.ts]
max_line_length = 72
[*.md]
max_line_length = off
",
        )
        .expect("written");
        let layers = layers(Layer::default(), Layer::default());
        let ts = resolve_in(&layers, Some("TypeScript"), Some(&dir.path().join("a.ts")));
        assert_eq!(ts.max_line_length, Some(72));
        let md = resolve_in(&layers, Some("Markdown"), Some(&dir.path().join("a.md")));
        assert_eq!(md.max_line_length, None);
    }

    #[test]
    fn a_mistake_in_a_file_loses_that_key_alone() {
        let text = "{\n  \"editor\": { \"tab_sise\": 2, \"tab_size\": 3 },\n  \"window\": { \"zoom\": 1.5 }\n}";
        let own = analyze(text, Origin::User);
        assert_eq!(own.error(), None);
        assert_eq!(own.problems.len(), 1);
        let settings = own.layer.settings();
        assert_eq!(settings.editor.tab_size, 3);
        assert!((settings.window.zoom - 1.5).abs() < f32::EPSILON);
        let problem = &own.problems[0];
        assert_eq!(problem.severity, Severity::Warning);
        assert_eq!((problem.line, problem.column), (2, 15));
        assert_eq!(&text[problem.range.clone()], "\"tab_sise\"");
        assert!(
            problem.message.contains("did you mean `editor.tab_size`?"),
            "{}",
            problem.message
        );
        assert!(problem.located().ends_with("at line 2 column 15"));

        // A folder loses what it may not set as well.
        let folder_file = analyze(text, Origin::Folder);
        assert_eq!(folder_file.error(), None);
        assert_eq!(folder_file.problems.len(), 2);
        assert_eq!(folder_file.layer.settings().editor.tab_size, 3);
        assert!((folder_file.layer.settings().window.zoom - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_value_of_the_wrong_kind_is_told_short() {
        let text = "{\n  \"editor.tab_size\": \"wide\",\n  \"window.zoom\": \"big\",\n  \"files.auto_save\": 3,\n  \"editor.word_wrap\": \"sometimes\"\n}";
        let analysis = analyze(text, Origin::User);
        let found: Vec<(&str, &str)> = analysis
            .problems
            .iter()
            .map(|problem| (&text[problem.range.clone()], problem.message.as_str()))
            .collect();
        assert_eq!(found.len(), 4, "{found:?}");
        assert_eq!(
            found[0],
            (
                "\"wide\"",
                "`editor.tab_size`: expected a whole number, found a string"
            )
        );
        assert_eq!(
            found[1],
            (
                "\"big\"",
                "`window.zoom`: expected a number, found a string"
            )
        );
        // Nothing of serde's own wording is left.
        for (_, message) in &found {
            assert!(
                !message.contains("invalid type") && !message.contains("invalid value"),
                "{message}"
            );
        }
    }

    #[test]
    fn a_dotted_key_is_a_setting_like_a_nested_one() {
        let only = r#"{ "window.zoom": 1.5 }"#;
        let analysis = analyze(only, Origin::User);
        assert!(analysis.problems.is_empty(), "{:?}", analysis.problems);
        assert!((analysis.layer.settings().window.zoom - 1.5).abs() < f32::EPSILON);

        let mixed = r#"{ "editor.font_size": 14, "editor": { "tab_size": 2 }, "files.format_on_save": true }"#;
        let analysis = analyze(mixed, Origin::User);
        assert!(analysis.problems.is_empty(), "{:?}", analysis.problems);
        let settings = analysis.layer.settings();
        assert!((settings.editor.font_size - 14.0).abs() < f32::EPSILON);
        assert_eq!(settings.editor.tab_size, 2);
        assert!(settings.files.format_on_save);
    }

    #[test]
    fn when_both_spellings_set_a_key_the_later_one_wins() {
        let tab_size = |text: &str| analyze(text, Origin::User).layer.settings().editor.tab_size;
        assert_eq!(
            tab_size(r#"{ "editor": { "tab_size": 2 }, "editor.tab_size": 8 }"#),
            8
        );
        assert_eq!(
            tab_size(r#"{ "editor.tab_size": 8, "editor": { "tab_size": 2 } }"#),
            2
        );
        assert_eq!(
            tab_size(r#"{ "editor.tab_size": 8, "editor.tab_size": 6 }"#),
            6
        );
    }

    #[test]
    fn dotted_keys_work_inside_a_language_block_and_in_a_folders_file() {
        let user_file =
            user(r#"{ "[rust]": { "editor.tab_size": 2, "files": { "format_on_save": true } } }"#);
        let layers = layers(user_file, folder(r#"{ "editor.word_wrap": "on" }"#));
        let rust = resolve_in(&layers, Some("Rust"), None).settings;
        assert_eq!(rust.editor.tab_size, 2);
        assert!(rust.files.format_on_save);
        assert!(rust.editor.word_wrap.is_on());
        assert_eq!(base_settings(&layers).editor.tab_size, 4);

        let refused = analyze(r#"{ "window.zoom": 1.5 }"#, Origin::Folder);
        assert_eq!(refused.ignored(), 1);
        assert!(refused.layer.is_empty());
    }

    #[test]
    fn comments_trailing_commas_and_a_byte_order_mark_are_allowed() {
        let text = "\u{feff}// my settings\n{\n  /* wider */ \"editor.tab_size\": 8, // eight\n  \"editor\": { \"minimap\": true, },\n}\n";
        let analysis = analyze(text, Origin::User);
        assert!(analysis.problems.is_empty(), "{:?}", analysis.problems);
        let settings = analysis.layer.settings();
        assert_eq!(settings.editor.tab_size, 8);
        assert!(settings.editor.minimap);
        let blank = analyze("// nothing yet\n", Origin::User);
        assert!(blank.problems.is_empty(), "{:?}", blank.problems);
    }

    #[test]
    fn places_are_counted_in_the_text_as_it_was_written() {
        // A multi-byte comment, a byte order mark and a tab before the key.
        let text = "\u{feff}// é ü\n{\n\t/* ñ */ \"editor.tab_sise\": 2,\n  \"window.zoom\": 9\n}";
        let analysis = analyze(text, Origin::User);
        let found: Vec<(&str, usize, usize)> = analysis
            .problems
            .iter()
            .map(|problem| (&text[problem.range.clone()], problem.line, problem.column))
            .collect();
        assert_eq!(found, [("\"editor.tab_sise\"", 3, 10), ("9", 4, 18)]);
    }

    #[test]
    fn unknown_names_suggest_the_nearest_known_one() {
        let message = |text: &str| {
            let analysis = analyze(text, Origin::User);
            assert_eq!(analysis.problems.len(), 1, "{:?}", analysis.problems);
            analysis.problems[0].message.clone()
        };
        assert_eq!(
            message(r#"{ "editor.tab_sise": 2 }"#),
            "unknown setting `editor.tab_sise` (did you mean `editor.tab_size`?)"
        );
        assert_eq!(
            message(r#"{ "edtor": { "tab_size": 2 } }"#),
            "unknown settings section `edtor` (did you mean `editor`?)"
        );
        assert_eq!(
            message(r#"{ "font_size": 14 }"#),
            "unknown settings section `font_size` (did you mean `editor.font_size`?)"
        );
        assert_eq!(
            message(r#"{ "window.font_size": 14 }"#),
            "unknown setting `window.font_size` (did you mean `editor.font_size`?)"
        );
        assert_eq!(
            message(r#"{ "editor": { "nothing_like_it": 1 } }"#),
            "unknown setting `editor.nothing_like_it`"
        );
        assert_eq!(
            message(r#"{ "editor.tab_size.deeper": 1 }"#),
            "unknown setting `editor.tab_size.deeper`"
        );
    }

    #[test]
    fn values_that_are_wrong_or_out_of_range_lose_that_key_alone() {
        let text = r#"{ "window.zoom": 5, "editor.tab_size": "wide", "editor.minimap": true }"#;
        let analysis = analyze(text, Origin::User);
        assert_eq!(analysis.error(), None);
        let flagged: Vec<(&str, &str)> = analysis
            .problems
            .iter()
            .map(|problem| (&text[problem.range.clone()], problem.message.as_str()))
            .collect();
        assert_eq!(flagged.len(), 2);
        assert_eq!(flagged[0].0, "5");
        assert_eq!(
            flagged[0].1,
            "`window.zoom` must be between 0.5 and 2, not 5"
        );
        assert_eq!(flagged[1].0, "\"wide\"");
        let settings = analysis.layer.settings();
        assert!(settings.editor.minimap);
        assert!((settings.window.zoom - 1.0).abs() < f32::EPSILON);
        assert_eq!(settings.editor.tab_size, 4);
    }

    #[test]
    fn a_file_that_is_not_json_is_still_rejected_where_it_breaks() {
        let text = "{\n  // note\n  \"editor.tab_size\" 2\n}";
        let analysis = analyze(text, Origin::User);
        let message = analysis.error().expect("a mistake");
        assert!(message.contains("at line 3 column"), "{message}");
        assert!(analysis.layer.is_empty());
    }

    #[test]
    fn values_of_the_wrong_type_are_flagged_at_the_value() {
        let text =
            r#"{ "editor": { "tab_size": "wide", "word_wrap": "on" }, "git": { "autofetch": 3 } }"#;
        let analysis = analyze(text, Origin::Folder);
        let flagged: Vec<&str> = analysis
            .problems
            .iter()
            .map(|problem| &text[problem.range.clone()])
            .collect();
        assert_eq!(flagged, ["\"wide\"", "3"]);
        let settings = analysis.layer.settings();
        assert_eq!(settings.editor.tab_size, 4);
        assert!(settings.editor.word_wrap.is_on());
        assert!(analysis.problems[0].message.contains("tab_size"));
    }

    #[test]
    fn unknown_sections_and_stray_values_are_found() {
        let text = r#"{ "nothing": { "a": 1 }, "editor": 5, "git": { "autofetch": { "x": 1 } } }"#;
        let analysis = analyze(text, Origin::Folder);
        let flagged: Vec<&str> = analysis
            .problems
            .iter()
            .map(|problem| &text[problem.range.clone()])
            .collect();
        assert_eq!(flagged, ["\"nothing\"", "5", "{ \"x\": 1 }"]);
    }

    #[test]
    fn what_extensions_declare_is_kept_nested_or_dotted_and_never_flagged() {
        for text in [
            r#"{ "extensions": { "acme_demo": { "goal": 700 } } }"#,
            r#"{ "extensions.acme_demo": { "goal": 700 } }"#,
            r#"{ "extensions.acme_demo.goal": 700 }"#,
        ] {
            let analysis = analyze(text, Origin::User);
            assert!(
                analysis.problems.is_empty(),
                "{text}: {:?}",
                analysis.problems
            );
            assert_eq!(
                analysis.layer.get("extensions.acme_demo.goal"),
                Some(&Value::from(700)),
                "{text}"
            );
        }
    }

    #[test]
    fn broken_json_is_an_error_where_it_breaks() {
        let text = "{\n  \"editor\": { \"tab_size\": }\n}";
        let analysis = analyze(text, Origin::Folder);
        let message = analysis.error().expect("an error");
        assert!(message.contains("line 2"), "{message}");
        assert!(analysis.layer.is_empty());
        assert_eq!(analysis.problems.len(), 1);
        let start = analysis.problems[0].range.start;
        assert_eq!(&text[start..=start], "}");
        assert!(analyze("[]", Origin::User).error().is_some());
        assert_eq!(analyze("  \n", Origin::User), Analysis::default());
    }

    #[test]
    fn strings_with_braces_and_escapes_do_not_confuse_the_scan() {
        let text = r#"{ "editor": { "font_family": "A \"{\" B, [x]", "tab_size": 2 } }"#;
        let analysis = analyze(text, Origin::Folder);
        assert!(analysis.problems.is_empty(), "{:?}", analysis.problems);
        let settings = analysis.layer.settings();
        assert_eq!(settings.editor.font_family, "A \"{\" B, [x]");
        assert_eq!(settings.editor.tab_size, 2);
    }

    #[test]
    fn editorconfig_stands_below_the_folder_and_above_the_user() {
        let dir = tempfile::tempdir().expect("a directory");
        std::fs::write(
            dir.path().join(".editorconfig"),
            "root = true\n[*]\nindent_style = tab\ntab_width = 8\nend_of_line = crlf\ncharset = utf-8-bom\ntrim_trailing_whitespace = true\ninsert_final_newline = true\n",
        )
        .expect("written");
        let file = dir.path().join("a.txt");
        let plain = layers(
            user(r#"{ "files": { "trim_trailing_whitespace": false } }"#),
            Layer::default(),
        );
        let resolved = resolve_in(&plain, None, Some(&file));
        assert!(!resolved.settings.editor.insert_spaces);
        assert_eq!(resolved.settings.editor.tab_size, 8);
        assert!(resolved.settings.files.trim_trailing_whitespace);
        assert!(resolved.settings.files.insert_final_newline);
        assert_eq!(resolved.line_ending, Some(LineEnding::CrLf));
        assert_eq!(resolved.byte_order_mark, Some(true));
        assert!(resolved.indentation_set);

        let overridden = layers(
            Layer::default(),
            folder(
                r#"{ "files": { "trim_trailing_whitespace": false }, "editor": { "insert_spaces": true } }"#,
            ),
        );
        let resolved = resolve_in(&overridden, None, Some(&file));
        assert!(resolved.settings.editor.insert_spaces);
        assert!(!resolved.settings.files.trim_trailing_whitespace);
        // What .editorconfig sets and the folder does not stays.
        assert!(resolved.settings.files.insert_final_newline);
    }

    #[test]
    fn indentation_is_left_to_detection_unless_a_project_file_sets_it() {
        let dir = tempfile::tempdir().expect("a directory");
        let file = dir.path().join("a.rs");
        let none = layers(user(r#"{ "editor": { "tab_size": 2 } }"#), Layer::default());
        assert!(!resolve_in(&none, Some("Rust"), Some(&file)).indentation_set);
        let by_folder = layers(
            Layer::default(),
            folder(r#"{ "editor": { "tab_size": 2 } }"#),
        );
        assert!(resolve_in(&by_folder, Some("Rust"), Some(&file)).indentation_set);
        let by_folder_block = layers(
            Layer::default(),
            folder(r#"{ "[rust]": { "editor": { "insert_spaces": false } } }"#),
        );
        assert!(resolve_in(&by_folder_block, Some("Rust"), Some(&file)).indentation_set);
        assert!(!resolve_in(&by_folder_block, Some("Python"), Some(&file)).indentation_set);
    }

    #[test]
    fn changes_made_from_the_menus_stay_over_the_files() {
        let layers = layers(
            user(r#"{ "[rust]": { "editor": { "word_wrap": "off" } } }"#),
            Layer::default(),
        );
        let mut current = base_settings(&layers);
        current.editor.word_wrap = super::super::WordWrap::On;
        current.editor.breadcrumbs = false;
        let resolved = layers
            .resolve(Some(&root()), &current, Some("Rust"), None)
            .settings;
        assert!(resolved.editor.word_wrap.is_on());
        assert!(!resolved.editor.breadcrumbs);
        assert_eq!(resolved.editor.tab_size, 4);
    }

    #[test]
    fn the_windows_settings_leave_out_the_language_blocks_and_editorconfig() {
        let layers = layers(
            user(r#"{ "editor": { "tab_size": 8 }, "[rust]": { "editor": { "tab_size": 2 } } }"#),
            folder(r#"{ "editor": { "word_wrap": "on" } }"#),
        );
        let base = base_settings(&layers);
        assert_eq!(base.editor.tab_size, 8);
        assert!(base.editor.word_wrap.is_on());
    }

    /// Two folders, a window each: `a` has tabs of 2 and the minimap on, `b`
    /// has tabs of 8, and the user's file wants 3.
    fn two_folders() -> (Layers, PathBuf, PathBuf) {
        let (a, b) = (PathBuf::from("alpha"), PathBuf::from("beta"));
        let mut layers = Layers {
            user: user(r#"{ "editor": { "tab_size": 3 } }"#),
            ..Layers::default()
        };
        open(
            &mut layers,
            &a,
            folder(r#"{ "editor": { "tab_size": 2, "minimap": true } }"#),
        );
        open(
            &mut layers,
            &b,
            folder(r#"{ "editor": { "tab_size": 8 } }"#),
        );
        (layers.refreshed(), a, b)
    }

    #[test]
    fn each_window_asks_for_the_fonts_of_its_own_folder() {
        let (a, b) = (PathBuf::from("alpha"), PathBuf::from("beta"));
        let mut layers = Layers {
            user: user(r#"{ "editor": { "font_size": 14, "font_family": "Cascadia Code" } }"#),
            ..Layers::default()
        };
        open(
            &mut layers,
            &a,
            folder(r#"{ "editor": { "font_size": 20, "font_family": "Fira Code" } }"#),
        );
        open(
            &mut layers,
            &b,
            folder(r#"{ "editor": { "font_size": 11 } }"#),
        );
        let layers = layers.refreshed();
        let fonts = |root: Option<&Path>| layers.window_settings(root).font_overrides();
        let (in_a, in_b, apart) = (fonts(Some(&a)), fonts(Some(&b)), fonts(None));
        assert_eq!(in_a.editor_size, Some(20.0));
        assert_eq!(in_a.editor_family.as_deref(), Some("Fira Code"));
        assert_eq!(in_b.editor_size, Some(11.0));
        // A folder that names no family leaves the user's.
        assert_eq!(in_b.editor_family.as_deref(), Some("Cascadia Code"));
        assert_eq!(apart.editor_size, Some(14.0));
        // What the application applies is the user's alone, whatever folders are open.
        assert_eq!(layers.user_settings().font_overrides(), apart);
        assert_ne!(in_a, in_b);
    }

    #[test]
    fn each_window_sees_the_settings_of_its_own_folder() {
        let (layers, a, b) = two_folders();
        let (in_a, in_b) = (
            layers.window_settings(Some(&a)),
            layers.window_settings(Some(&b)),
        );
        assert_eq!(in_a.editor.tab_size, 2);
        assert!(in_a.editor.minimap);
        assert_eq!(in_b.editor.tab_size, 8);
        assert!(!in_b.editor.minimap);
        // A window without a folder, or with one that sets nothing, has the
        // user's alone.
        assert_eq!(layers.window_settings(None).editor.tab_size, 3);
        assert_eq!(layers.user_settings().editor.tab_size, 3);
        assert_eq!(
            layers
                .window_settings(Some(Path::new("elsewhere")))
                .editor
                .tab_size,
            3
        );
    }

    #[test]
    fn a_file_takes_the_layer_of_the_folder_it_is_in() {
        let (layers, a, b) = two_folders();
        let tab_size = |root: &Path, path: &str| {
            let current = layers.window_settings(Some(root));
            layers
                .resolve(Some(root), &current, None, Some(Path::new(path)))
                .settings
                .editor
                .tab_size
        };
        assert_eq!(tab_size(&a, "alpha/src/lib.rs"), 2);
        assert_eq!(tab_size(&b, "beta/src/lib.rs"), 8);
        // A file of the other folder, opened in this window, follows its
        // own folder; one that is in neither follows the window's.
        assert_eq!(tab_size(&b, "alpha/src/lib.rs"), 2);
        assert_eq!(tab_size(&a, "elsewhere/notes.txt"), 2);
        assert_eq!(tab_size(&b, "elsewhere/notes.txt"), 8);
    }

    #[test]
    fn the_innermost_open_folder_decides_for_a_file() {
        let (mut layers, a, _) = two_folders();
        let inner = a.join("nested");
        open(
            &mut layers,
            &inner,
            folder(r#"{ "editor": { "tab_size": 5 } }"#),
        );
        let layers = layers.refreshed();
        let current = layers.window_settings(Some(&a));
        let size = |path: &Path| {
            layers
                .resolve(Some(&a), &current, None, Some(path))
                .settings
                .editor
                .tab_size
        };
        assert_eq!(size(&inner.join("x.rs")), 5);
        assert_eq!(size(&a.join("x.rs")), 2);
    }

    #[test]
    fn changes_from_a_menu_follow_their_window_only() {
        let (layers, a, b) = two_folders();
        let mut current = layers.window_settings(Some(&a));
        current.editor.word_wrap = super::super::WordWrap::On;
        let wrapped = |root: &Path, current: &Settings| {
            layers
                .resolve(Some(root), current, None, Some(&root.join("x.rs")))
                .settings
                .editor
                .word_wrap
                .is_on()
        };
        assert!(wrapped(&a, &current));
        assert!(!wrapped(&b, &layers.window_settings(Some(&b))));
    }

    /// Has a window open the workspace file `file`, whose settings are `layer`.
    fn open_workspace(layers: &mut Layers, file: &Path, layer: Layer) {
        layers.hold_workspace(file);
        layers.workspaces.get_mut(file).expect("held").layer = layer;
    }

    #[test]
    fn the_settings_of_a_workspace_lie_between_the_users_and_the_folders() {
        let file = PathBuf::from("space.vireo-workspace");
        let mut layers = layers(
            user(r#"{ "editor": { "tab_size": 8, "insert_spaces": false } }"#),
            folder(r#"{ "editor": { "tab_size": 3 } }"#),
        );
        open_workspace(
            &mut layers,
            &file,
            folder(r#"{ "editor": { "tab_size": 2, "insert_spaces": true } }"#),
        );

        let window = layers.window_settings_in(Some(&root()), Some(&file));
        let own = layers.window_settings_in(None, Some(&file));
        let without = layers.window_settings_in(Some(&root()), None);
        let resolved = layers.resolve_in(
            Some(&root()),
            Some(&file),
            &window,
            None,
            Some(&root().join("x.rs")),
        );

        // The folder wins over the workspace, which wins over the user.
        assert_eq!(window.editor.tab_size, 3);
        assert!(window.editor.insert_spaces);
        assert_eq!(own.editor.tab_size, 2);
        // A window without the workspace does not see it.
        assert_eq!(without.editor.tab_size, 3);
        assert!(!without.editor.insert_spaces);
        assert_eq!(resolved.settings.editor.tab_size, 3);
        assert!(resolved.indentation_set);
    }

    #[test]
    fn what_a_menu_changed_stays_over_the_workspaces_settings() {
        let file = PathBuf::from("space.vireo-workspace");
        let mut layers = layers(Layer::default(), Layer::default());
        open_workspace(
            &mut layers,
            &file,
            folder(r#"{ "editor": { "tab_size": 2 } }"#),
        );
        let mut current = layers.window_settings_in(Some(&root()), Some(&file));
        current.editor.tab_size = 5;

        let resolved = layers.resolve_in(Some(&root()), Some(&file), &current, None, None);

        assert_eq!(resolved.settings.editor.tab_size, 5);
    }

    #[test]
    fn the_settings_of_a_workspace_go_with_the_last_window_that_has_it() {
        let file = PathBuf::from("space.vireo-workspace");
        let mut layers = layers(Layer::default(), Layer::default());
        layers.hold_workspace(&file);
        layers.hold_workspace(&file);
        layers
            .set_workspace_settings(
                &file,
                &serde_json::from_str(r#"{ "editor": { "tab_size": 2 } }"#).expect("json"),
            )
            .expect("applied");
        assert_eq!(
            layers.window_settings_in(None, Some(&file)).editor.tab_size,
            2
        );

        layers.release_workspace(&file);
        assert_eq!(
            layers.window_settings_in(None, Some(&file)).editor.tab_size,
            2
        );
        layers.release_workspace(&file);
        assert_eq!(
            layers.window_settings_in(None, Some(&file)).editor.tab_size,
            4
        );
        // Letting go once more changes nothing.
        layers.release_workspace(&file);
    }

    #[test]
    fn closing_a_folder_leaves_the_others_alone() {
        let (mut layers, a, b) = two_folders();
        layers.release(&a);
        assert!(layers.folder(Some(&a)).is_none());
        assert_eq!(layers.window_settings(Some(&a)).editor.tab_size, 3);
        assert_eq!(layers.window_settings(Some(&b)).editor.tab_size, 8);
    }

    #[test]
    fn a_folder_two_windows_have_open_stays_until_both_close() {
        let (mut layers, a, _) = two_folders();
        layers.hold(&a);
        layers.release(&a);
        assert_eq!(layers.window_settings(Some(&a)).editor.tab_size, 2);
        layers.release(&a);
        assert!(layers.folder(Some(&a)).is_none());
        // Letting go once more changes nothing.
        layers.release(&a);
    }

    #[test]
    fn reading_one_folders_file_again_does_not_touch_the_others() {
        let (layers, a, b) = two_folders();
        let mut layers = layers;
        let before = layers.window_settings(Some(&b));
        let text = r#"{ "editor": { "tab_size": 6 } }"#;
        layers
            .set_folder_file(&a, Some(text), false)
            .expect("applied");
        let layers = layers.refreshed();
        assert_eq!(layers.window_settings(Some(&a)).editor.tab_size, 6);
        assert_eq!(layers.window_settings(Some(&b)), before);
        assert_eq!(
            layers.folder(Some(&a)).and_then(|f| f.text.as_deref()),
            Some(text)
        );
        assert_eq!(
            layers.folder(Some(&b)).and_then(|f| f.text.as_deref()),
            None
        );
        // The folder's file is gone: its layer is empty, and only its own.
        let mut layers = layers;
        layers.set_folder_file(&a, None, false).expect("applied");
        let layers = layers.refreshed();
        assert_eq!(layers.window_settings(Some(&a)).editor.tab_size, 3);
        assert_eq!(layers.window_settings(Some(&b)), before);
    }

    #[test]
    fn a_mistake_in_one_folders_file_keeps_that_folders_last_settings() {
        let (mut layers, a, b) = two_folders();
        let error = layers
            .set_folder_file(&a, Some("{ \"editor\": "), false)
            .expect_err("broken");
        assert!(error.contains("line 1"), "{error}");
        let layers = layers.refreshed();
        assert_eq!(layers.window_settings(Some(&a)).editor.tab_size, 2);
        assert_eq!(layers.window_settings(Some(&b)).editor.tab_size, 8);
    }

    #[test]
    fn the_users_file_reaches_every_folder() {
        let (mut layers, a, b) = two_folders();
        layers
            .set_user_file(Some(
                r#"{ "editor": { "tab_size": 4, "word_wrap": "on" } }"#,
            ))
            .expect("applied");
        let layers = layers.refreshed();
        // What a folder sets wins; what it leaves alone comes from the user.
        assert_eq!(layers.window_settings(Some(&a)).editor.tab_size, 2);
        assert!(layers.window_settings(Some(&a)).editor.word_wrap.is_on());
        assert_eq!(layers.window_settings(Some(&b)).editor.tab_size, 8);
        assert!(layers.window_settings(Some(&b)).editor.word_wrap.is_on());
        assert_eq!(layers.user_settings().editor.tab_size, 4);
    }
}
