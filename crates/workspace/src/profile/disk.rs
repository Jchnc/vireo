//! The configuration folder as a [`Profile`]: reading it into one, writing
//! sections of one back, and the backups an import can be undone from.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::{Appearance, Profile, Section, join_icon_theme, split_icon_theme};
use crate::settings::document::default_of;
use crate::settings::layers::{self, Origin};
use crate::settings::leaves::{self, insert_at};
use crate::{jsonc, keymap};

/// Name of the folder of the configuration that holds the backups.
const BACKUPS: &str = "backups";

/// How many backups are kept; the oldest go first.
const KEEP_BACKUPS: usize = 20;

/// The name of the file the theme choice is saved in.
const THEME_FILE: &str = "theme.json";

/// The name of the file the window layout is saved in.
const STATE_FILE: &str = "state.json";

/// What a settings file that holds nothing is.
const SETTINGS_BLANK: &str = "{}\n";

/// The folder snippets are kept in.
const SNIPPETS: &str = "snippets";

/// Snippet files are small; a larger one is not one.
const MAX_SNIPPET_BYTES: u64 = 2 * 1024 * 1024;

/// A copy of the configuration made before it is changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Backup {
    pub dir: PathBuf,
}

impl Backup {
    /// The name of the backup's folder, which is when it was made.
    pub(crate) fn name(&self) -> String {
        self.dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// The configuration folder.
#[derive(Debug, Clone)]
pub(crate) struct Disk {
    dir: PathBuf,
}

impl Disk {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    fn settings_file(&self) -> PathBuf {
        self.dir.join(layers::FILE_NAME)
    }

    fn keybindings_file(&self) -> PathBuf {
        self.dir.join(keymap::KEYBINDINGS_FILE)
    }

    fn snippets_dir(&self) -> PathBuf {
        self.dir.join(SNIPPETS)
    }

    /// Reads every section a configuration folder has, apart from the
    /// extensions, which are not kept in files of their own.
    pub(crate) fn capture(&self) -> Result<Profile, String> {
        let mut settings = match read(&self.settings_file())? {
            Some(text) => settings_in(&text)?,
            None => Map::new(),
        };
        let icon_theme = split_icon_theme(&mut settings);
        let keybindings = match read(&self.keybindings_file())? {
            Some(text) => lenient_list(&text, keymap::KEYBINDINGS_FILE)?,
            None => Vec::new(),
        };
        let ui_state = match read(&self.dir.join(STATE_FILE))? {
            Some(text) => serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|state| state.get("layout").cloned())
                .filter(Value::is_object),
            None => None,
        };
        Ok(Profile {
            settings: Some(settings),
            keybindings: Some(keybindings),
            snippets: Some(self.read_snippets()?),
            appearance: Some(Appearance {
                theme: vireo_ui::saved_theme(&self.dir),
                icon_theme,
            }),
            extensions: None,
            ui_state,
        })
    }

    fn read_snippets(&self) -> Result<BTreeMap<String, String>, String> {
        let mut files = BTreeMap::new();
        for name in self.snippet_files() {
            let path = self.snippets_dir().join(&name);
            let too_big = fs::metadata(&path).is_ok_and(|meta| meta.len() > MAX_SNIPPET_BYTES);
            if too_big {
                continue;
            }
            if let Some(text) = read(&path)? {
                files.insert(name, text);
            }
        }
        Ok(files)
    }

    /// The names of the snippet files in the snippets folder.
    fn snippet_files(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(self.snippets_dir()) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| is_snippet_name(name))
            .collect();
        names.sort();
        names
    }

    /// Writes `sections` of `profile` over the files of the folder.
    pub(crate) fn write(&self, profile: &Profile, sections: &[Section]) -> Result<(), String> {
        let wants = |section: Section| sections.contains(&section);
        if wants(Section::Settings) || wants(Section::Appearance) {
            let mut settings = profile.settings.clone().unwrap_or_default();
            let icon_theme = profile
                .appearance
                .as_ref()
                .and_then(|appearance| appearance.icon_theme.as_deref());
            join_icon_theme(&mut settings, icon_theme);
            self.write_settings(&settings)?;
        }
        if wants(Section::Keybindings) {
            let entries = profile.keybindings.clone().unwrap_or_default();
            write_file(&self.keybindings_file(), &keybindings_text(&entries))?;
        }
        if wants(Section::Snippets) {
            self.write_snippets(&profile.snippets.clone().unwrap_or_default())?;
        }
        if wants(Section::Appearance) {
            let theme = profile
                .appearance
                .as_ref()
                .and_then(|appearance| appearance.theme.as_deref());
            match theme {
                Some(theme) => vireo_ui::save_theme(&self.dir, theme)
                    .map_err(|err| format!("Cannot save the theme: {err}"))?,
                None => remove(&self.dir.join(THEME_FILE))?,
            }
        }
        if wants(Section::UiState)
            && let Some(layout) = &profile.ui_state
        {
            self.write_layout(layout)?;
        }
        Ok(())
    }

    /// Makes the settings file hold `settings` by changing the text of the file
    /// where it differs, so that its comments, its order and its way of writing
    /// settings stay. The file is made when there is none, and not written when
    /// it holds the settings already.
    fn write_settings(&self, settings: &Map<String, Value>) -> Result<(), String> {
        let path = self.settings_file();
        let old = read(&path)?;
        let text = old.as_deref().unwrap_or_default();
        // What is not JSON is not edited: the person fixes it first.
        settings_in(text)?;
        let mut new = leaves::apply(text, settings);
        if new.trim().is_empty() {
            SETTINGS_BLANK.clone_into(&mut new);
        }
        if old.as_deref() == Some(new.as_str()) {
            return Ok(());
        }
        write_file(&path, &new)
    }

    fn write_snippets(&self, files: &BTreeMap<String, String>) -> Result<(), String> {
        for name in self.snippet_files() {
            if !files.contains_key(&name) {
                remove(&self.snippets_dir().join(name))?;
            }
        }
        for (name, text) in files {
            write_file(&self.snippets_dir().join(name), text)?;
        }
        Ok(())
    }

    fn write_layout(&self, layout: &Value) -> Result<(), String> {
        let path = self.dir.join(STATE_FILE);
        let mut state = read(&path)?
            .and_then(|text| serde_json::from_str::<Map<String, Value>>(&text).ok())
            .unwrap_or_default();
        state
            .entry("version")
            .or_insert_with(|| Value::from(crate::view_state::VERSION));
        state.insert("layout".to_owned(), layout.clone());
        let text = serde_json::to_string(&Value::Object(state)).map_err(|err| err.to_string())?;
        write_file(&path, &text)
    }

    /// Copies the files a profile covers into a new folder of the backups,
    /// named for `now` (seconds since the Unix epoch).
    pub(crate) fn backup(&self, now: u64) -> Result<Backup, String> {
        let root = self.dir.join(BACKUPS);
        let name = backup_name(now);
        let mut dir = root.join(&name);
        let mut tries = 1;
        while dir.exists() {
            tries += 1;
            dir = root.join(format!("{name}-{tries}"));
        }
        fs::create_dir_all(&dir).map_err(|err| format!("Cannot make the backup folder: {err}"))?;
        for file in [
            layers::FILE_NAME,
            keymap::KEYBINDINGS_FILE,
            THEME_FILE,
            STATE_FILE,
        ] {
            copy_if_there(&self.dir.join(file), &dir.join(file))?;
        }
        for name in self.snippet_files() {
            copy_if_there(
                &self.snippets_dir().join(&name),
                &dir.join(SNIPPETS).join(&name),
            )?;
        }
        self.prune_backups();
        Ok(Backup { dir })
    }

    /// Removes the oldest backups beyond the ones kept.
    fn prune_backups(&self) {
        let Ok(entries) = fs::read_dir(self.dir.join(BACKUPS)) else {
            return;
        };
        let mut names: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        names.sort();
        let excess = names.len().saturating_sub(KEEP_BACKUPS);
        for old in names.into_iter().take(excess) {
            let _ = fs::remove_dir_all(old);
        }
    }

    /// Puts the files of `backup` back, and removes those it did not have.
    pub(crate) fn restore(&self, backup: &Backup) -> Result<(), String> {
        for file in [layers::FILE_NAME, keymap::KEYBINDINGS_FILE, THEME_FILE] {
            let saved = backup.dir.join(file);
            if saved.is_file() {
                copy_if_there(&saved, &self.dir.join(file))?;
            } else {
                remove(&self.dir.join(file))?;
            }
        }
        // The layout is only put back; the rest of the state moved on.
        copy_if_there(&backup.dir.join(STATE_FILE), &self.dir.join(STATE_FILE))?;
        for name in self.snippet_files() {
            remove(&self.snippets_dir().join(name))?;
        }
        let saved = Disk::new(backup.dir.clone());
        for name in saved.snippet_files() {
            copy_if_there(
                &saved.snippets_dir().join(&name),
                &self.snippets_dir().join(&name),
            )?;
        }
        Ok(())
    }

    /// The layout the backup saved, for showing it again.
    pub(crate) fn layout_of(backup: &Backup) -> Option<Value> {
        let text = fs::read_to_string(backup.dir.join(STATE_FILE)).ok()?;
        let state: Value = serde_json::from_str(&text).ok()?;
        state.get("layout").cloned().filter(Value::is_object)
    }
}

/// The text of the key bindings file for `entries`, under the comment that
/// tells how the file works.
fn keybindings_text(entries: &[Value]) -> String {
    let header: Vec<&str> = keymap::TEMPLATE
        .lines()
        .take_while(|line| line.starts_with("//"))
        .collect();
    let list = serde_json::to_string_pretty(entries).unwrap_or_else(|_| "[]".to_owned());
    format!("{}\n{list}\n", header.join("\n"))
}

/// Reads a file; `None` when it is not there.
fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("Cannot read {}: {err}", path.display())),
    }
}

/// Writes a file through a neighbour, so that it is never half written.
fn write_file(path: &Path, text: &str) -> Result<(), String> {
    let fail = |err: std::io::Error| format!("Cannot write {}: {err}", path.display());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(fail)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    fs::write(&temporary, text).map_err(fail)?;
    fs::rename(&temporary, path).map_err(fail)
}

fn remove(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("Cannot remove {}: {err}", path.display())),
    }
}

fn copy_if_there(from: &Path, to: &Path) -> Result<(), String> {
    if !from.is_file() {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Cannot make {}: {err}", parent.display()))?;
    }
    fs::copy(from, to)
        .map(|_| ())
        .map_err(|err| format!("Cannot copy {}: {err}", from.display()))
}

/// The settings of a settings file, comments and trailing commas allowed, as
/// one nested object whichever way each is written.
fn settings_in(text: &str) -> Result<Map<String, Value>, String> {
    let name = layers::FILE_NAME;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str(&jsonc::lenient_json(text)) {
        Ok(Value::Object(_)) => Ok(leaves::read(text)),
        Ok(_) => Err(format!("{name} does not hold an object.")),
        Err(err) => Err(format!("{name} is not valid JSON: {err}.")),
    }
}

/// The key bindings file as its list of entries.
fn lenient_list(text: &str, name: &str) -> Result<Vec<Value>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match serde_json::from_str(&jsonc::lenient_json(text)) {
        Ok(Value::Array(entries)) => Ok(entries.into_iter().filter(Value::is_object).collect()),
        Ok(_) => Err(format!("{name} does not hold a list.")),
        Err(err) => Err(format!("{name} is not valid JSON: {err}.")),
    }
}

/// Whether `name` can be the name of a file of the snippets folder.
pub(crate) fn is_snippet_name(name: &str) -> bool {
    let extension = Path::new(name)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or_default();
    !name.is_empty()
        && name.len() <= 128
        && !name.contains(['/', '\\', ':'])
        && !name.starts_with('.')
        && !name.contains("..")
        && (extension.eq_ignore_ascii_case("json")
            || extension.eq_ignore_ascii_case("code-snippets"))
}

/// The settings of a profile that Vireo can use, and a line for each that it
/// cannot: a key it does not know or a value of the wrong kind. The settings
/// file ignores such a key, so it is left out of the profile.
pub(crate) fn vet_settings(settings: &Map<String, Value>) -> (Map<String, Value>, Vec<String>) {
    let mut usable = Map::new();
    let mut left_out = Vec::new();
    vet_object(settings, &mut Vec::new(), &mut usable, &mut left_out);
    (usable, left_out)
}

fn vet_object(
    object: &Map<String, Value>,
    path: &mut Vec<String>,
    usable: &mut Map<String, Value>,
    left_out: &mut Vec<String>,
) {
    for (key, value) in object {
        path.push(key.clone());
        match value {
            Value::Object(inner) if !inner.is_empty() && is_section(path) => {
                vet_object(inner, path, usable, left_out);
            }
            _ => match refusal(path, value) {
                Some(message) => left_out.push(format!("Settings: {message}, so it was left out.")),
                None => insert_at(usable, path, value.clone()),
            },
        }
        path.pop();
    }
}

/// Whether `path` names a group of settings rather than one setting: a
/// language block, or a section the defaults have.
fn is_section(path: &[String]) -> bool {
    let Some(last) = path.last() else {
        return false;
    };
    if last.starts_with('[') {
        return true;
    }
    // Inside a language block the keys are those of the settings.
    let own: Vec<&str> = path
        .iter()
        .filter(|part| !part.starts_with('['))
        .map(String::as_str)
        .collect();
    matches!(default_of(&own.join(".")), Some(Value::Object(_)))
}

/// Why the settings file would ignore the setting at `path`, if it would.
fn refusal(path: &[String], value: &Value) -> Option<String> {
    let nested = path.iter().rev().fold(
        value.clone(),
        |inner, key| serde_json::json!({ key: inner }),
    );
    layers::analyze(&nested.to_string(), Origin::User)
        .problems
        .into_iter()
        .next()
        .map(|problem| problem.message)
}

/// `seconds` since the Unix epoch as `2026-11-24T14:30:05Z`.
pub(crate) fn iso_time(seconds: u64) -> String {
    let (date, time) = parts(seconds);
    format!("{date}T{}:{}:{}Z", time.0, time.1, time.2)
}

/// The name of the folder of a backup made at `seconds`:
/// `2026-11-24T14-30-05`, which also sorts by age.
pub(crate) fn backup_name(seconds: u64) -> String {
    let (date, time) = parts(seconds);
    format!("{date}T{}-{}-{}", time.0, time.1, time.2)
}

/// The date as `2026-11-24` and the time as zero-padded hours, minutes and
/// seconds, in UTC.
fn parts(seconds: u64) -> (String, (String, String, String)) {
    let days = i64::try_from(seconds / 86_400).unwrap_or(0);
    let rest = seconds % 86_400;
    // The civil calendar from a day count, after Howard Hinnant.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (
        format!("{year:04}-{month:02}-{day:02}"),
        (
            format!("{:02}", rest / 3_600),
            format!("{:02}", rest % 3_600 / 60),
            format!("{:02}", rest % 60),
        ),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn disk() -> (tempfile::TempDir, Disk) {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let disk = Disk::new(dir.path().to_path_buf());
        (dir, disk)
    }

    fn put(disk: &Disk, name: &str, text: &str) {
        write_file(&disk.dir().join(name), text).expect("written");
    }

    #[test]
    fn backups_are_named_for_the_moment_they_were_made() {
        assert_eq!(backup_name(0), "1970-01-01T00-00-00");
        assert_eq!(backup_name(1_700_000_000), "2023-11-14T22-13-20");
        // A leap day, and the end of a year.
        assert_eq!(backup_name(1_709_164_800), "2024-02-29T00-00-00");
        assert_eq!(backup_name(1_798_761_599), "2026-12-31T23-59-59");
        assert_eq!(iso_time(1_700_000_000), "2023-11-14T22:13:20Z");
        assert!(
            backup_name(100) < backup_name(100_000_000),
            "names sort by age"
        );
    }

    #[test]
    fn snippet_names_cannot_leave_the_folder() {
        for good in ["rust.json", "global.code-snippets", "My Snippets.JSON"] {
            assert!(is_snippet_name(good), "{good}");
        }
        for bad in [
            "",
            "../x.json",
            "a/b.json",
            "a\\b.json",
            ".hidden.json",
            "x.txt",
            "c:x.json",
        ] {
            assert!(!is_snippet_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_folder_is_read_into_a_profile() {
        let (_dir, disk) = disk();
        put(
            &disk,
            "settings.json",
            "// mine\n{ \"editor\": { \"tab_size\": 2, }, \"workbench\": { \"icon_theme\": \"Seti\" } }",
        );
        put(
            &disk,
            "keybindings.json",
            "[ { \"key\": \"f1\", \"command\": \"editor::Undo\" }, ]",
        );
        put(&disk, "snippets/rust.json", "{}");
        put(&disk, "snippets/notes.txt", "not a snippet file");
        put(&disk, "theme.json", "{ \"theme\": \"Night Owl\" }");
        put(
            &disk,
            "state.json",
            "{ \"version\": 1, \"layout\": { \"sidebar_width\": 300.0 } }",
        );
        let profile = disk.capture().expect("readable");
        assert_eq!(
            profile.settings,
            json!({ "editor": { "tab_size": 2 } }).as_object().cloned()
        );
        assert_eq!(profile.keybindings.expect("entries").len(), 1);
        assert_eq!(
            profile.snippets.expect("files").keys().collect::<Vec<_>>(),
            ["rust.json"]
        );
        let appearance = profile.appearance.expect("appearance");
        assert_eq!(appearance.theme.as_deref(), Some("Night Owl"));
        assert_eq!(appearance.icon_theme.as_deref(), Some("Seti"));
        assert_eq!(profile.ui_state, Some(json!({ "sidebar_width": 300.0 })));
    }

    #[test]
    fn an_empty_folder_is_an_empty_profile() {
        let (_dir, disk) = disk();
        let profile = disk.capture().expect("readable");
        assert_eq!(profile.settings, Some(Map::new()));
        assert_eq!(profile.keybindings, Some(Vec::new()));
        assert_eq!(profile.appearance, Some(Appearance::default()));
        assert_eq!(profile.ui_state, None);
    }

    #[test]
    fn a_broken_settings_file_says_so() {
        let (_dir, disk) = disk();
        put(&disk, "settings.json", "{ nope");
        let error = disk.capture().expect_err("not JSON");
        assert!(error.contains("settings.json is not valid JSON"), "{error}");
    }

    #[test]
    fn writing_puts_the_sections_back_in_their_files() {
        let (_dir, source) = disk();
        put(
            &source,
            "settings.json",
            "{ \"editor\": { \"tab_size\": 2 }, \"workbench\": { \"icon_theme\": \"Seti\" } }",
        );
        put(
            &source,
            "keybindings.json",
            "[ { \"key\": \"f1\", \"command\": \"editor::Undo\" } ]",
        );
        put(&source, "snippets/rust.json", "{ \"a\": 1 }");
        put(&source, "theme.json", "{ \"theme\": \"Night Owl\" }");
        let profile = source.capture().expect("readable");
        let (_other_dir, target) = disk();
        target.write(&profile, &Section::ALL).expect("written");
        assert_eq!(target.capture().expect("readable"), profile);
        let keys = fs::read_to_string(target.dir().join("keybindings.json")).expect("a file");
        assert!(keys.starts_with("// Add key bindings here"), "{keys}");
    }

    #[test]
    fn only_the_chosen_sections_are_written() {
        let (_dir, disk) = disk();
        put(&disk, "keybindings.json", "[]");
        let mut profile = Profile::defaults();
        profile.settings = json!({ "editor": { "tab_size": 4 } }).as_object().cloned();
        disk.write(&profile, &[Section::Settings]).expect("written");
        assert!(disk.dir().join("settings.json").is_file());
        assert!(!disk.dir().join("theme.json").exists());
        assert_eq!(
            fs::read_to_string(disk.dir().join("keybindings.json")).expect("a file"),
            "[]"
        );
    }

    /// What `disk` becomes when `incoming`'s settings are imported the way `mode` says.
    fn import_settings(disk: &Disk, settings: &Value, mode: crate::profile::Mode) -> String {
        let current = disk.capture().expect("readable");
        let mut incoming = Profile::defaults();
        incoming.settings = settings.as_object().cloned();
        let merged = crate::profile::merge(&current, &incoming, mode, &[Section::Settings]);
        disk.write(&merged, &[Section::Settings]).expect("written");
        fs::read_to_string(disk.dir().join("settings.json")).expect("a file")
    }

    #[test]
    fn an_import_keeps_the_comments_and_the_spelling_of_the_file() {
        let (_dir, disk) = disk();
        put(
            &disk,
            "settings.json",
            "// my settings\n{\n  \"editor.tab_size\": 8, // eight\n  \"git\": { \"autofetch\": false },\n}\n",
        );
        let written = import_settings(
            &disk,
            &json!({ "editor": { "tab_size": 2, "minimap": false } }),
            crate::profile::Mode::Merge,
        );
        assert_eq!(
            written,
            "// my settings\n{\n  \"editor.tab_size\": 2, // eight\n  \"git\": { \"autofetch\": false },\n  \"editor.minimap\": false,\n}\n"
        );
        // Nothing is written twice, whichever way it was written before.
        assert_eq!(written.matches("tab_size").count(), 1);
    }

    #[test]
    fn a_replacing_import_removes_what_the_profile_lacks_and_nothing_else() {
        let (_dir, disk) = disk();
        put(
            &disk,
            "settings.json",
            "{\n  // mine\n  \"editor\": {\n    \"tab_size\": 8, // eight\n    \"minimap\": true\n  },\n  \"window\": { \"zoom\": 1.5 }\n}\n",
        );
        let written = import_settings(
            &disk,
            &json!({ "editor": { "minimap": true }, "git": { "autofetch": true } }),
            crate::profile::Mode::Replace,
        );
        assert_eq!(
            written,
            "{\n  // mine\n  \"editor\": {\n    \"minimap\": true\n  },\n  \"git\": {\n    \"autofetch\": true\n  }\n}\n"
        );
    }

    #[test]
    fn an_import_that_changes_nothing_leaves_the_file_alone() {
        let (_dir, disk) = disk();
        let text = "// keep\n{ \"editor.tab_size\": 2 }\n";
        put(&disk, "settings.json", text);
        let written = import_settings(
            &disk,
            &json!({ "editor": { "tab_size": 2 } }),
            crate::profile::Mode::Merge,
        );
        assert_eq!(written, text);
    }

    #[test]
    fn a_settings_file_that_is_not_json_is_not_written_over() {
        let (_dir, disk) = disk();
        put(&disk, "settings.json", "{ nope");
        let mut profile = Profile::defaults();
        profile.settings = json!({ "editor": { "tab_size": 4 } }).as_object().cloned();
        let error = disk
            .write(&profile, &[Section::Settings])
            .expect_err("not JSON");
        assert!(error.contains("not valid JSON"), "{error}");
        assert_eq!(
            fs::read_to_string(disk.dir().join("settings.json")).expect("a file"),
            "{ nope"
        );
    }

    #[test]
    fn a_reset_removes_the_snippets_and_the_theme_choice() {
        let (_dir, disk) = disk();
        put(&disk, "snippets/rust.json", "{}");
        put(&disk, "theme.json", "{ \"theme\": \"X\" }");
        disk.write(&Profile::defaults(), &Section::ALL)
            .expect("written");
        assert!(!disk.dir().join("snippets/rust.json").exists());
        assert!(!disk.dir().join("theme.json").exists());
    }

    #[test]
    fn a_backup_brings_everything_back() {
        let (_dir, disk) = disk();
        put(
            &disk,
            "settings.json",
            "{ \"editor\": { \"tab_size\": 2 } }",
        );
        put(&disk, "snippets/rust.json", "{ \"old\": 1 }");
        put(
            &disk,
            "state.json",
            "{ \"version\": 1, \"layout\": { \"sidebar_width\": 300.0 } }",
        );
        let before = disk.capture().expect("readable");
        let backup = disk.backup(1_700_000_000).expect("backed up");
        assert_eq!(backup.name(), "2023-11-14T22-13-20");
        // The import changes everything, and brings a file the backup lacks.
        let mut after = before.clone();
        after.settings = json!({ "git": { "autofetch": true } }).as_object().cloned();
        after.keybindings = Some(vec![json!({ "key": "f2", "command": "editor::Redo" })]);
        after.snippets = Some(BTreeMap::from([("go.json".to_owned(), "{}".to_owned())]));
        after.appearance = Some(Appearance {
            theme: Some("New".into()),
            icon_theme: None,
        });
        disk.write(&after, &Section::ALL).expect("written");
        assert_ne!(disk.capture().expect("readable"), before);
        disk.restore(&backup).expect("restored");
        let restored = disk.capture().expect("readable");
        assert_eq!(restored.settings, before.settings);
        assert_eq!(restored.snippets, before.snippets);
        assert_eq!(restored.appearance, before.appearance);
        assert_eq!(
            restored.keybindings,
            Some(Vec::new()),
            "a file that was not there is gone"
        );
        assert!(!disk.dir().join("keybindings.json").exists());
        assert_eq!(
            Disk::layout_of(&backup),
            Some(json!({ "sidebar_width": 300.0 }))
        );
    }

    #[test]
    fn backups_made_in_one_second_do_not_overwrite_each_other() {
        let (_dir, disk) = disk();
        put(&disk, "settings.json", "{}");
        let first = disk.backup(1_700_000_000).expect("backed up");
        let second = disk.backup(1_700_000_000).expect("backed up");
        assert_ne!(first.dir, second.dir);
        assert_eq!(second.name(), "2023-11-14T22-13-20-2");
    }

    #[test]
    fn only_the_newest_backups_are_kept() {
        let (_dir, disk) = disk();
        for second in 0..(KEEP_BACKUPS as u64 + 5) {
            disk.backup(1_700_000_000 + second).expect("backed up");
        }
        let left = fs::read_dir(disk.dir().join(BACKUPS))
            .expect("a folder")
            .count();
        assert_eq!(left, KEEP_BACKUPS);
        assert!(
            !disk
                .dir()
                .join(BACKUPS)
                .join(backup_name(1_700_000_000))
                .exists()
        );
    }

    #[test]
    fn settings_the_file_would_refuse_are_left_out_and_named() {
        let settings = json!({
            "editor": { "tab_size": 2, "nonsense": 1, "word_wrap": "sideways" },
            "mystery": { "feature": true },
            "git": { "autofetch": true },
            "[rust]": { "editor": { "tab_size": 4 } },
        });
        let (usable, left_out) = vet_settings(settings.as_object().expect("an object"));
        assert_eq!(
            Value::Object(usable),
            json!({ "editor": { "tab_size": 2 }, "git": { "autofetch": true }, "[rust]": { "editor": { "tab_size": 4 } } })
        );
        let all = left_out.join("\n");
        assert_eq!(left_out.len(), 3, "{all}");
        for word in ["nonsense", "sideways", "mystery"] {
            assert!(all.contains(word), "{word}: {all}");
        }
        let (nothing, none) = vet_settings(&Map::new());
        assert!(nothing.is_empty() && none.is_empty(), "{none:?}");
    }
}
