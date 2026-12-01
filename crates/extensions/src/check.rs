//! Checking an extension folder without running it: the manifest, the files
//! it names and the syntax of every Luau script, with the place of each
//! mistake. Used by `vireo ext check`, before packing and before installing.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use mlua::{Lua, LuaOptions, StdLib};
use vireo_language::LanguageRegistry;

use crate::error::ExtensionError;
use crate::extension::Extension;
use crate::manifest::{MANIFEST_FILE, line_of};

/// File name of the extension's long description.
pub const README_FILE: &str = "README.md";

/// Folders that never hold extension files.
const SKIPPED_FOLDERS: [&str; 2] = ["target", "node_modules"];

/// Deepest folder that is searched for scripts.
const MAX_DEPTH: usize = 12;

/// Most files looked at in one folder.
const MAX_FILES: usize = 10_000;

/// How serious a [`Finding`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// The extension cannot be loaded, packed or installed.
    Error,
    /// The extension works, but something is likely a mistake.
    Warning,
}

/// One thing wrong in an extension folder, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// File the finding is about, relative to the extension folder.
    pub file: PathBuf,
    /// 1-based line, when it can be found.
    pub line: Option<usize>,
    /// How serious it is.
    pub severity: Severity,
    /// What is wrong, in a sentence.
    pub message: String,
}

impl fmt::Display for Finding {
    /// `file:line: error: message`, the form editors and terminals link.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        write!(f, "{}", self.file.display().to_string().replace('\\', "/"))?;
        if let Some(line) = self.line {
            write!(f, ":{line}")?;
        }
        write!(f, ": {kind}: {}", self.message)
    }
}

/// The outcome of [`check`].
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// The extension, when its manifest is valid.
    pub extension: Option<Extension>,
    /// Everything found, in file and line order.
    pub findings: Vec<Finding>,
}

impl Report {
    /// Number of findings that make the extension unusable.
    pub fn errors(&self) -> usize {
        self.count(Severity::Error)
    }

    /// Number of findings that are only likely mistakes.
    pub fn warnings(&self) -> usize {
        self.count(Severity::Warning)
    }

    /// Whether the extension has no errors.
    pub fn is_ok(&self) -> bool {
        self.errors() == 0
    }

    fn count(&self, severity: Severity) -> usize {
        self.findings
            .iter()
            .filter(|finding| finding.severity == severity)
            .count()
    }

    fn push(&mut self, file: &Path, line: Option<usize>, severity: Severity, message: String) {
        self.findings.push(Finding {
            file: file.to_owned(),
            line,
            severity,
            message,
        });
    }
}

/// Checks the extension in `dir`: its manifest, the files it names, the
/// syntax of every `.luau` file and that scripts register the commands the
/// manifest declares, and only those.
pub fn check(dir: &Path) -> Report {
    let mut report = Report::default();
    match Extension::load(dir) {
        Ok(extension) => report.extension = Some(extension),
        Err(error) => report.push_error(dir, &error),
    }

    let sources = script_files(dir);
    let mut registered: BTreeSet<String> = BTreeSet::new();
    let mut readable = true;
    for relative in &sources {
        let Ok(source) = fs::read_to_string(dir.join(relative)) else {
            report.push(
                relative,
                None,
                Severity::Error,
                "the file is not valid UTF-8 text".to_owned(),
            );
            readable = false;
            continue;
        };
        if let Some((line, message)) = syntax_error(relative, &source) {
            report.push(relative, line, Severity::Error, message);
            readable = false;
            continue;
        }
        for (line, id) in registered_commands(&source) {
            registered.insert(id.clone());
            let declared = report.extension.as_ref().is_none_or(|extension| {
                extension
                    .manifest
                    .commands
                    .iter()
                    .any(|command| command.id == id)
            });
            if !declared {
                report.push(
                    relative,
                    Some(line),
                    Severity::Error,
                    format!("command `{id}` is registered but not declared in {MANIFEST_FILE}"),
                );
            }
        }
    }

    if let Some(extension) = report.extension.clone() {
        // A script that does not parse may well register what is missing.
        if readable {
            report.check_commands(dir, &extension, &registered);
        }
        report.check_languages(dir, &extension);
        if !dir.join(README_FILE).is_file() {
            report.push(
                Path::new(README_FILE),
                None,
                Severity::Warning,
                "no README.md; it is shown on the extension's page".to_owned(),
            );
        }
    }
    report.findings.sort_by(|a, b| {
        (a.severity as u8, &a.file, a.line).cmp(&(b.severity as u8, &b.file, b.line))
    });
    report
}

impl Report {
    fn push_error(&mut self, dir: &Path, error: &ExtensionError) {
        let relative = |path: &Path| {
            path.strip_prefix(dir)
                .map_or_else(|_| path.to_owned(), Path::to_path_buf)
        };
        match error {
            ExtensionError::Manifest {
                path,
                line,
                message,
            } => self.push(&relative(path), *line, Severity::Error, message.clone()),
            ExtensionError::Io { path, source } => {
                self.push(&relative(path), None, Severity::Error, source.to_string());
            }
            other => self.push(
                Path::new(MANIFEST_FILE),
                None,
                Severity::Error,
                other.to_string(),
            ),
        }
    }

    /// Warns about commands that are declared and never registered.
    fn check_commands(&mut self, dir: &Path, extension: &Extension, registered: &BTreeSet<String>) {
        let manifest_source = fs::read_to_string(dir.join(MANIFEST_FILE)).unwrap_or_default();
        for command in &extension.manifest.commands {
            if !registered.contains(&command.id) {
                self.push(
                    Path::new(MANIFEST_FILE),
                    line_of(&manifest_source, &command.id),
                    Severity::Warning,
                    format!(
                        "command `{}` is declared but no script registers it",
                        command.id
                    ),
                );
            }
        }
    }
}

impl Report {
    /// Loads the grammar of each language and compiles its queries, so that a grammar that does
    /// not load, a node a query names that the grammar lacks and a capture nothing reads are
    /// found here, with the file and line, and not when the first file of the language is opened.
    fn check_languages(&mut self, dir: &Path, extension: &Extension) {
        if extension.manifest.languages.is_empty() {
            return;
        }
        let manifest_source = fs::read_to_string(dir.join(MANIFEST_FILE)).unwrap_or_default();
        let registry = LanguageRegistry::new();
        for language in &extension.manifest.languages {
            for problem in vireo_language::check(&language.spec(dir), &registry) {
                let (file, line) = match &problem.file {
                    Some(file) => (
                        file.strip_prefix(dir).unwrap_or(file).to_owned(),
                        problem.line,
                    ),
                    None => (
                        PathBuf::from(MANIFEST_FILE),
                        line_of(&manifest_source, &language.name),
                    ),
                };
                let severity = match problem.severity {
                    vireo_language::Severity::Error => Severity::Error,
                    vireo_language::Severity::Warning => Severity::Warning,
                };
                self.push(&file, line, severity, problem.message);
            }
        }
    }
}

/// Every `.luau` file under `dir`, relative to it and sorted.
fn script_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    collect_scripts(dir, Path::new(""), 0, &mut found);
    found.sort();
    found
}

fn collect_scripts(root: &Path, relative: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root.join(relative)) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        if found.len() >= MAX_FILES {
            return;
        }
        let name = entry.file_name();
        let name_text = name.to_string_lossy();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = relative.join(&name);
        if kind.is_dir() {
            if depth < MAX_DEPTH
                && !name_text.starts_with('.')
                && !SKIPPED_FOLDERS.contains(&&*name_text)
            {
                collect_scripts(root, &path, depth + 1, found);
            }
        } else if kind.is_file() && name_text.ends_with(".luau") && !name_text.ends_with(".d.luau")
        {
            found.push(path);
        }
    }
}

/// Compiles `source` without running it; the line and message of the first
/// syntax error.
fn syntax_error(file: &Path, source: &str) -> Option<(Option<usize>, String)> {
    let lua = Lua::new_with(StdLib::NONE, LuaOptions::default()).ok()?;
    let name = file.display().to_string().replace('\\', "/");
    let error = lua
        .load(source)
        .set_name(format!("={name}"))
        .into_function()
        .err()?;
    let message = match &error {
        mlua::Error::SyntaxError { message, .. } => message.clone(),
        other => other.to_string(),
    };
    let message = message.trim();
    let (line, text) = split_line(message, &name);
    Some((line, text.to_owned()))
}

/// Splits `name:12: text` into the line and the text; any other message is
/// returned whole.
pub(crate) fn split_line<'a>(message: &'a str, name: &str) -> (Option<usize>, &'a str) {
    let Some(rest) = message.strip_prefix(name).and_then(|r| r.strip_prefix(':')) else {
        return (None, message);
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    match (
        rest[..digits].parse().ok(),
        rest[digits..].strip_prefix(':'),
    ) {
        (Some(line), Some(text)) => (Some(line), text.trim_start()),
        _ => (None, message),
    }
}

/// The ids passed as a string literal to `vireo.commands.register`, with
/// the line of each.
fn registered_commands(source: &str) -> Vec<(usize, String)> {
    const CALL: &str = "commands.register(";
    let mut found = Vec::new();
    for (offset, _) in source.match_indices(CALL) {
        let rest = source[offset + CALL.len()..].trim_start();
        let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            continue;
        };
        let body = &rest[1..];
        if let Some(end) = body.find(quote) {
            let line = source[..offset].matches('\n').count() + 1;
            found.push((line, body[..end].to_owned()));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("creates");
        fs::write(path, text).expect("writes");
    }

    const MANIFEST: &str = r#"id = "acme.words"
name = "Words"
version = "1.0.0"
main = "init.luau"

[[commands]]
id = "acme.words.count"
title = "Count"
"#;

    fn sample(script: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        write(dir.path(), MANIFEST_FILE, MANIFEST);
        write(dir.path(), "init.luau", script);
        write(dir.path(), README_FILE, "# Words\n");
        dir
    }

    #[test]
    fn a_sound_extension_has_no_findings() {
        let dir = sample("vireo.commands.register(\"acme.words.count\", function(ctx) end)\n");
        let report = check(dir.path());
        assert!(report.extension.is_some());
        assert_eq!(report.findings, []);
    }

    #[test]
    fn a_syntax_error_names_the_file_and_line() {
        let dir = sample("local ok = 1\nlocal broken = = 2\n");
        let report = check(dir.path());
        let [finding] = &report.findings[..] else {
            panic!("expected one finding, got {:?}", report.findings);
        };
        assert_eq!(finding.file, Path::new("init.luau"));
        assert_eq!(finding.line, Some(2));
        assert_eq!(finding.severity, Severity::Error);
        assert!(finding.to_string().starts_with("init.luau:2: error: "));
    }

    #[test]
    fn modules_are_checked_too() {
        let dir = sample("vireo.commands.register(\"acme.words.count\", function() end)\n");
        write(dir.path(), "lib/util.luau", "return {\n");
        let report = check(dir.path());
        assert!(!report.is_ok());
        assert_eq!(report.findings[0].file, Path::new("lib/util.luau"));
    }

    #[test]
    fn a_broken_manifest_is_reported_with_its_line() {
        let dir = sample("");
        write(dir.path(), MANIFEST_FILE, "id = \"acme.words\"\nname = 3\n");
        let report = check(dir.path());
        assert!(report.extension.is_none());
        assert_eq!(report.findings[0].file, Path::new(MANIFEST_FILE));
        assert_eq!(report.findings[0].line, Some(2));
    }

    #[test]
    fn commands_must_match_between_manifest_and_script() {
        let dir = sample("vireo.commands.register('acme.words.other', function() end)\n");
        let report = check(dir.path());
        let messages: Vec<String> = report.findings.iter().map(ToString::to_string).collect();
        assert_eq!(report.errors(), 1);
        assert_eq!(report.warnings(), 1);
        assert!(messages[0].contains("init.luau:1: error: command `acme.words.other`"));
        assert!(messages[1].contains("extension.toml:7: warning: command `acme.words.count`"));
    }

    #[test]
    fn a_missing_readme_is_only_a_warning() {
        let dir = sample("vireo.commands.register(\"acme.words.count\", function() end)\n");
        fs::remove_file(dir.path().join(README_FILE)).expect("removes");
        let report = check(dir.path());
        assert!(report.is_ok());
        assert_eq!(report.warnings(), 1);
    }

    #[test]
    fn hidden_and_build_folders_are_not_searched() {
        let dir = sample("vireo.commands.register(\"acme.words.count\", function() end)\n");
        write(dir.path(), ".git/hook.luau", "= =");
        write(dir.path(), "node_modules/x/y.luau", "= =");
        assert!(check(dir.path()).is_ok());
    }

    #[test]
    fn lines_are_split_from_messages() {
        assert_eq!(split_line("a.luau:7: oops", "a.luau"), (Some(7), "oops"));
        assert_eq!(split_line("oops", "a.luau"), (None, "oops"));
        assert_eq!(
            split_line("a.luau:x: oops", "a.luau"),
            (None, "a.luau:x: oops")
        );
    }
}
