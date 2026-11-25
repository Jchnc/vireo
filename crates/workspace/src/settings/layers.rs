//! The settings files layered over one another.
//!
//! What an editor uses is built from, weakest first: the defaults, the
//! user's `settings.json`, its `"[language]"` block, the `.editorconfig`
//! files, the folder's `.vireo/settings.json` and its `"[language]"` block.
//! The files are checked key by key, so one mistake does not cost the rest
//! of a file; each mistake comes back as a [`Problem`] with its place in the
//! text, which the editor shows as a squiggle.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value, json};
use vireo_editor_core::LineEnding;
use vireo_ui::gpui::{App, Global};

use super::Settings;
use super::catalogue::{Scope, scope_of};
use super::document::{default_of, defaults};
use super::editorconfig::{self, Charset, EndOfLine, Properties};

/// The folder of a project that holds its own files.
pub const FOLDER_DIR: &str = ".vireo";

/// The name of the settings file, in the configuration folder and in
/// [`FOLDER_DIR`].
pub const FILE_NAME: &str = "settings.json";

/// The settings file of the folder `root`.
pub fn folder_settings_path(root: &Path) -> PathBuf {
    root.join(FOLDER_DIR).join(FILE_NAME)
}

/// Whose file it is, which decides how strict the reading is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The user's own file: a mistake in it means the file is not used.
    User,
    /// A folder's file, which anyone who made the folder wrote: the keys
    /// that are not right are left out, the rest is used.
    Folder,
}

/// How serious a [`Problem`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// The file cannot be used as it is.
    Error,
    /// Something in the file is ignored.
    Warning,
}

/// Something wrong in a settings file, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Byte range of the key or value in the text.
    pub range: Range<usize>,
    /// Whether the file is rejected or the key only left out.
    pub severity: Severity,
    /// What is wrong, in a sentence.
    pub message: String,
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

    fn language(&self, name: Option<&str>) -> Option<&Map<String, Value>> {
        self.languages.get(name?)
    }

    /// Whether the file sets `key` outside or inside the block of `language`.
    fn sets(&self, key: &str, language: Option<&str>) -> bool {
        let sets = |map: &Map<String, Value>| {
            let mut parts = key.split('.');
            let first = parts.next().and_then(|part| map.get(part));
            first
                .and_then(|first| parts.try_fold(first, |value, part| value.get(part)))
                .is_some()
        };
        sets(&self.base) || self.language(language).is_some_and(sets)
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
    /// The mistake that keeps the file from being used, if any, as a
    /// sentence that says where it is in `text`.
    pub fn error(&self, text: &str) -> Option<String> {
        let problem = self
            .problems
            .iter()
            .find(|problem| problem.severity == Severity::Error)?;
        let (line, column) = line_and_column(text, problem.range.start);
        Some(format!(
            "{} at line {line} column {column}",
            problem.message
        ))
    }

    /// How many keys are left out.
    pub fn ignored(&self) -> usize {
        self.problems
            .iter()
            .filter(|problem| problem.severity == Severity::Warning)
            .count()
    }
}

/// The line and column, both counted from 1, of byte `offset` in `text`.
fn line_and_column(text: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &text[..offset];
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count())
        + 1;
    (line, column)
}

/// The byte offset of `line` and `column` (counted from 1) in `text`.
fn offset_of(text: &str, line: usize, column: usize) -> usize {
    let start: usize = text
        .split_inclusive('\n')
        .take(line.saturating_sub(1))
        .map(str::len)
        .sum();
    let rest = &text[start.min(text.len())..];
    let within = rest
        .char_indices()
        .nth(column.saturating_sub(1))
        .map_or(rest.len(), |(at, _)| at);
    (start + within).min(text.len())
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

/// A place in the text where a setting is written: the object keys on the
/// way to it and the byte ranges of its key and value.
struct Member {
    path: Vec<String>,
    key: Range<usize>,
    value: Range<usize>,
}

/// Walks the text of a JSON file, noting where its objects' members are.
struct Scanner<'a> {
    text: &'a str,
    at: usize,
    found: Vec<Member>,
}

impl Scanner<'_> {
    fn bytes(&self) -> &[u8] {
        self.text.as_bytes()
    }

    fn skip_space(&mut self) {
        while self
            .bytes()
            .get(self.at)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.at += 1;
        }
    }

    /// The range of the string that starts at the cursor.
    fn string(&mut self) -> Range<usize> {
        let start = self.at;
        self.at += 1;
        while let Some(&byte) = self.bytes().get(self.at) {
            self.at += 1;
            match byte {
                b'\\' => self.at += 1,
                b'"' => break,
                _ => {}
            }
        }
        start..self.at.min(self.text.len())
    }

    /// Goes over one value; the members of an object are listed when
    /// `path` is given.
    fn value(&mut self, path: Option<&mut Vec<String>>) {
        self.skip_space();
        match self.bytes().get(self.at) {
            Some(b'{') => self.object(path),
            Some(b'[') => self.array(),
            Some(b'"') => {
                self.string();
            }
            _ => {
                while self
                    .bytes()
                    .get(self.at)
                    .is_some_and(|byte| !b",}] \t\r\n".contains(byte))
                {
                    self.at += 1;
                }
            }
        }
    }

    fn array(&mut self) {
        self.at += 1;
        loop {
            self.skip_space();
            match self.bytes().get(self.at) {
                None => return,
                Some(b']') => break,
                Some(b',') => self.at += 1,
                Some(_) => self.value(None),
            }
        }
        self.at += 1;
    }

    fn object(&mut self, mut path: Option<&mut Vec<String>>) {
        self.at += 1;
        loop {
            self.skip_space();
            match self.bytes().get(self.at) {
                None => return,
                Some(b'}') => break,
                Some(b',') => {
                    self.at += 1;
                    continue;
                }
                Some(_) => {}
            }
            let key = self.string();
            let name = serde_json::from_str::<String>(&self.text[key.clone()]).unwrap_or_default();
            self.skip_space();
            // The colon.
            self.at += 1;
            self.skip_space();
            let value_start = self.at;
            match path.as_deref_mut() {
                Some(path) => {
                    path.push(name);
                    let index = self.found.len();
                    self.found.push(Member {
                        path: path.clone(),
                        key,
                        value: value_start..value_start,
                    });
                    self.value(Some(path));
                    self.found[index].value = value_start..self.at;
                    path.pop();
                }
                None => self.value(None),
            }
        }
        self.at += 1;
    }
}

/// Lists every member of every object of `text`, which must be valid JSON.
fn members(text: &str) -> Vec<Member> {
    let mut scanner = Scanner {
        text,
        at: 0,
        found: Vec::new(),
    };
    let mut path = Vec::new();
    scanner.value(Some(&mut path));
    scanner.found
}

/// `value` as the settings it would be at the dotted `key`.
fn nested(key: &str, value: Value) -> Value {
    key.rsplit('.')
        .fold(value, |inner, part| json!({ part: inner }))
}

/// Why a folder may not set `key`, when it may not.
fn folder_refusal(key: &str) -> Option<String> {
    match scope_of(key) {
        Scope::Folder => None,
        Scope::User => Some(format!(
            "`{key}` belongs to the window, so only your own settings file sets it"
        )),
        Scope::Restricted => Some(format!(
            "`{key}` would run a program the folder chooses, so only your own settings file sets it"
        )),
    }
}

/// Whether a language block may hold `key`: the settings that are applied to
/// one editor at a time.
fn applies_per_language(key: &str) -> bool {
    key.starts_with("editor.") || key.starts_with("files.")
}

/// Reads a settings file, checking every key. A file that is not JSON, or
/// not an object, comes back with one [`Severity::Error`] and no keys.
pub fn analyze(text: &str, origin: Origin) -> Analysis {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut analysis = Analysis::default();
    if text.trim().is_empty() {
        return analysis;
    }
    let failure = |range: Range<usize>, message: String| Analysis {
        layer: Layer::default(),
        problems: vec![Problem {
            range,
            severity: Severity::Error,
            message,
        }],
    };
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(_)) => {}
        Ok(_) => {
            return failure(
                0..text.len(),
                "the settings file must hold an object".to_owned(),
            );
        }
        Err(err) => {
            let at = offset_of(text, err.line(), err.column());
            let end = text[at..].chars().next().map_or(at, |c| at + c.len_utf8());
            let message = err.to_string();
            let message = message
                .split(" at line ")
                .next()
                .unwrap_or(&message)
                .to_owned();
            return failure(at..end, message);
        }
    }
    // What is wrong with a key: a mistake in the user's file, a key left out
    // of a folder's.
    let severity = match origin {
        Origin::User => Severity::Error,
        Origin::Folder => Severity::Warning,
    };
    let mut checker = Checker {
        text,
        origin,
        severity,
        analysis: &mut analysis,
    };
    for member in members(text) {
        checker.check(&member);
    }
    analysis
}

/// Checks the members of a file one at a time, in the order they are written.
struct Checker<'a> {
    text: &'a str,
    origin: Origin,
    severity: Severity,
    analysis: &'a mut Analysis,
}

impl Checker<'_> {
    fn report(&mut self, range: Range<usize>, severity: Severity, message: String) {
        self.analysis.problems.push(Problem {
            range,
            severity,
            message,
        });
    }

    fn check(&mut self, member: &Member) {
        let path: Vec<&str> = member.path.iter().map(String::as_str).collect();
        match path.as_slice() {
            [first] => match language_block(first) {
                Some(name) => self.check_language(name, member),
                None => self.check_section(first, member),
            },
            [first, second] => match language_block(first) {
                Some(_) => self.check_section(second, member),
                None => self.check_leaf(&format!("{first}.{second}"), None, member),
            },
            [first, section, leaf] => {
                if let Some(name) = language_block(first) {
                    self.check_leaf(&format!("{section}.{leaf}"), Some(name), member);
                }
            }
            _ => {}
        }
    }

    fn is_object(&self, member: &Member) -> bool {
        self.text[member.value.clone()].starts_with('{')
    }

    fn check_language(&mut self, name: &str, member: &Member) {
        if !self.is_object(member) {
            self.report(
                member.value.clone(),
                self.severity,
                format!("`[{name}]` must hold an object of settings"),
            );
        } else if language_name(name).is_none() {
            self.report(
                member.key.clone(),
                Severity::Warning,
                format!("there is no language called `{name}`, so these settings are ignored"),
            );
        }
    }

    fn check_section(&mut self, name: &str, member: &Member) {
        if default_of(name).is_none_or(|value| !value.is_object()) {
            self.report(
                member.key.clone(),
                self.severity,
                format!("unknown settings section `{name}`"),
            );
        } else if !self.is_object(member) {
            self.report(
                member.value.clone(),
                self.severity,
                format!("`{name}` must hold an object of settings"),
            );
        }
    }

    /// A setting at the dotted `key`, in the block of `language` if given.
    fn check_leaf(&mut self, key: &str, language: Option<&str>, member: &Member) {
        if default_of(key).is_none_or(Value::is_object) {
            // A key of an unknown section is reported with the section.
            if default_of(key.split('.').next().unwrap_or_default()).is_some() {
                self.report(
                    member.key.clone(),
                    self.severity,
                    format!("unknown setting `{key}`"),
                );
            }
            return;
        }
        if language.is_some_and(|name| language_name(name).is_none()) {
            return;
        }
        if self.origin == Origin::Folder
            && let Some(reason) = folder_refusal(key)
        {
            self.report(member.key.clone(), Severity::Warning, reason);
            return;
        }
        if language.is_some() && !applies_per_language(key) {
            self.report(
                member.key.clone(),
                Severity::Warning,
                format!("`{key}` applies to the whole window, not to one language, so it is ignored here"),
            );
            return;
        }
        let Ok(value) = serde_json::from_str::<Value>(&self.text[member.value.clone()]) else {
            return;
        };
        if let Err(err) = serde_json::from_value::<Settings>(nested(key, value.clone())) {
            self.report(
                member.value.clone(),
                self.severity,
                format!("`{key}`: {err}"),
            );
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
}

/// The settings file of one open folder.
#[derive(Debug, Clone, Default)]
struct FolderLayer {
    layer: Layer,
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
        }
    }
}

impl Layers {
    /// Takes in the text of the user's file, `None` when there is no file;
    /// a file with a mistake in it changes nothing but the text.
    fn set_user_file(&mut self, text: Option<&str>) -> Result<Analysis, String> {
        let body = text.unwrap_or_default();
        let analysis = analyze(body, Origin::User);
        let error = analysis.error(body);
        self.user_text = text.map(str::to_owned);
        if error.is_none() {
            self.user = analysis.layer.clone();
        }
        error.map_or(Ok(analysis), Err)
    }

    /// Takes in the text of the settings file of the folder `root`, as
    /// [`Self::set_user_file`] does for the user's. Nothing happens for a
    /// folder no window holds.
    fn set_folder_file(&mut self, root: &Path, text: Option<&str>) -> Result<Analysis, String> {
        let body = text.unwrap_or_default();
        let analysis = analyze(body, Origin::Folder);
        let error = analysis.error(body);
        if let Some(folder) = self.folders.get_mut(root) {
            folder.text = text.map(str::to_owned);
            if error.is_none() {
                folder.layer = analysis.layer.clone();
            }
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
        let error = analysis.error(&text);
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
    let mut result = None;
    update(cx, true, |layers| result = Some(layers.set_user_file(text)));
    result.unwrap_or_else(|| Ok(Analysis::default()))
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
/// problems. Only the windows that have the folder open see it.
pub fn apply_folder_file(
    root: &Path,
    text: Option<&str>,
    cx: &mut App,
) -> Result<Analysis, String> {
    let mut result = None;
    update(cx, false, |layers| {
        result = Some(layers.set_folder_file(root, text));
    });
    result.unwrap_or_else(|| Ok(Analysis::default()))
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
        assert_eq!(analysis.error(text), None, "{:?}", analysis.problems);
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
        assert_eq!(analysis.error(text), None);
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
        assert_eq!(own.error(text), None);
        assert_eq!(own.layer.settings().terminal.shell, "evil.exe");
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
    fn the_user_file_is_rejected_for_a_mistake_and_the_folder_file_only_loses_the_key() {
        let text = "{\n  \"editor\": { \"tab_sise\": 2, \"tab_size\": 2 }\n}";
        let user_file = analyze(text, Origin::User);
        let message = user_file.error(text).expect("a mistake");
        assert!(message.contains("tab_sise"), "{message}");
        assert!(message.ends_with("at line 2 column 15"), "{message}");

        let folder_file = analyze(text, Origin::Folder);
        assert_eq!(folder_file.error(text), None);
        assert_eq!(folder_file.layer.settings().editor.tab_size, 2);
        assert_eq!(&text[folder_file.problems[0].range.clone()], "\"tab_sise\"");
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
    fn broken_json_is_an_error_where_it_breaks() {
        let text = "{\n  \"editor\": { \"tab_size\": }\n}";
        let analysis = analyze(text, Origin::Folder);
        let message = analysis.error(text).expect("an error");
        assert!(message.contains("line 2"), "{message}");
        assert!(analysis.layer.is_empty());
        assert_eq!(analysis.problems.len(), 1);
        let start = analysis.problems[0].range.start;
        assert_eq!(&text[start..=start], "}");
        assert!(analyze("[]", Origin::User).error("[]").is_some());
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
        layers.set_folder_file(&a, Some(text)).expect("applied");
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
        layers.set_folder_file(&a, None).expect("applied");
        let layers = layers.refreshed();
        assert_eq!(layers.window_settings(Some(&a)).editor.tab_size, 3);
        assert_eq!(layers.window_settings(Some(&b)), before);
    }

    #[test]
    fn a_mistake_in_one_folders_file_keeps_that_folders_last_settings() {
        let (mut layers, a, b) = two_folders();
        let error = layers
            .set_folder_file(&a, Some("{ \"editor\": "))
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

    #[test]
    fn locations_are_counted_in_characters_from_one() {
        assert_eq!(line_and_column("ab\ncd", 4), (2, 2));
        assert_eq!(line_and_column("é\nxé", 5), (2, 2));
        assert_eq!(offset_of("ab\ncd", 2, 2), 4);
        assert_eq!(offset_of("é\nxé", 2, 2), 4);
        assert_eq!(offset_of("ab", 9, 9), 2);
    }
}
