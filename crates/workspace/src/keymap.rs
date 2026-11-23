//! The user's key bindings, read from `keybindings.json` in the
//! configuration folder.
//!
//! The file is a list of entries in the style of VS Code, and may hold
//! comments and trailing commas:
//!
//! ```json
//! [
//!     { "key": "ctrl-shift-d", "command": "editor::DuplicateLines" },
//!     { "key": "ctrl-b", "command": "-workspace::ToggleSidebar" },
//!     { "key": "ctrl-k ctrl-o", "command": null, "context": "Workspace" }
//! ]
//! ```
//!
//! This module only reads and checks the file; `keybindings` puts the
//! entries into the application's key map.

use serde::{Deserialize, Deserializer};
use vireo_ui::gpui::{KeyBindingContextPredicate, Keystroke, Modifiers, OperatingSystem};

/// Name of the file in the configuration folder.
pub(crate) const KEYBINDINGS_FILE: &str = "keybindings.json";

/// What the file holds when it is created.
pub(crate) const TEMPLATE: &str = "\
// Add key bindings here to override the defaults, then save the file.
// Keys use `ctrl-shift-d` or `ctrl+shift+d`; chords are written `ctrl-k ctrl-o`.
// Prefix a command with `-` to remove its default keys, or use null to free a key.
// Example: { \"key\": \"ctrl-shift-d\", \"command\": \"editor::DuplicateLines\" }
[]
";

/// What an entry does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Op {
    /// Runs the command when the keys are pressed.
    Bind(String),
    /// Frees the keys (`"command": null`).
    Clear,
    /// Drops the default keys of the command (`"-command"`).
    Remove(String),
}

/// Keystrokes in GPUI's spelling, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Keys {
    /// Strokes separated by spaces, such as `ctrl-k ctrl-o`.
    pub text: String,
    pub strokes: Vec<Keystroke>,
}

/// One checked entry of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub op: Op,
    /// Absent only for a removal of every key of a command.
    pub keys: Option<Keys>,
    /// Where the keys apply; the command's own context when absent.
    pub context: Option<String>,
}

impl Entry {
    /// Whether this entry removes a default binding of `command` on
    /// `strokes` in `context`.
    pub(crate) fn removes(
        &self,
        command: &str,
        strokes: &[Keystroke],
        context: Option<&str>,
    ) -> bool {
        matches!(&self.op, Op::Remove(name) if name == command)
            && self
                .keys
                .as_ref()
                .is_none_or(|keys| keys.strokes == strokes)
            && self
                .context
                .as_deref()
                .is_none_or(|wanted| Some(wanted) == context)
    }
}

/// The result of reading the file: what is usable and what is not.
#[derive(Debug, Default)]
pub(crate) struct Parsed {
    pub entries: Vec<Entry>,
    /// One message per mistake, naming the line of the entry.
    pub problems: Vec<String>,
}

/// The entry as written, before it is checked.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    key: Option<String>,
    #[serde(default)]
    command: Command,
    context: Option<String>,
}

/// The `command` of an entry as written.
#[derive(Default)]
enum Command {
    #[default]
    Missing,
    Null,
    Name(String),
}

impl<'de> Deserialize<'de> for Command {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Option::<String>::deserialize(deserializer)?.map_or(Self::Null, Self::Name))
    }
}

pub(crate) fn host_os() -> OperatingSystem {
    if cfg!(target_os = "macos") {
        OperatingSystem::Mac
    } else if cfg!(target_os = "windows") {
        OperatingSystem::Windows
    } else {
        OperatingSystem::Linux
    }
}

/// Reads the file, ignoring a byte order mark. `is_command` says whether a
/// name is a known action.
pub(crate) fn parse(text: &str, is_command: impl Fn(&str) -> bool) -> Parsed {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let blanked = blank_comments(text);
    let clean = blank_trailing_commas(&blanked);
    let values = match serde_json::from_str::<Vec<serde_json::Value>>(&clean) {
        Ok(values) => values,
        Err(err) => {
            return Parsed {
                entries: Vec::new(),
                problems: vec![format!("The file is not a valid list: {err}")],
            };
        }
    };
    let lines = element_lines(&clean);
    let mut parsed = Parsed::default();
    for (index, value) in values.into_iter().enumerate() {
        let line = lines.get(index).copied().unwrap_or(1);
        match entry(value, &is_command) {
            Ok(entry) => parsed.entries.push(entry),
            Err(problem) => parsed.problems.push(format!("Line {line}: {problem}")),
        }
    }
    parsed
}

fn entry(value: serde_json::Value, is_command: &impl Fn(&str) -> bool) -> Result<Entry, String> {
    let raw: Raw = serde_json::from_value(value).map_err(|err| err.to_string())?;
    let command = match raw.command {
        Command::Missing => return Err("the entry has no \"command\"".to_owned()),
        Command::Null => None,
        Command::Name(name) => Some(name),
    };
    let keys = raw.key.as_deref().map(parse_keys).transpose()?;
    let context = raw
        .context
        .as_deref()
        .map(parse_context)
        .transpose()?
        .flatten();
    let known = |name: &str| {
        if is_command(name) {
            Ok(name.to_owned())
        } else {
            Err(format!("\"{name}\" is not a command"))
        }
    };
    let op = match command {
        None if keys.is_some() => Op::Clear,
        None => return Err("a null command needs a \"key\"".to_owned()),
        Some(name) => match name.strip_prefix('-') {
            Some(name) => Op::Remove(known(name)?),
            None if keys.is_some() => Op::Bind(known(&name)?),
            None => return Err(format!("\"{name}\" needs a \"key\"")),
        },
    };
    Ok(Entry { op, keys, context })
}

/// Checks keystrokes written in GPUI's style (`ctrl-shift-d`) or VS
/// Code's (`Ctrl+Shift+D`), chords separated by spaces.
pub(crate) fn parse_keys(text: &str) -> Result<Keys, String> {
    let normalized: Vec<String> = text.split_whitespace().map(normalize_stroke).collect();
    if normalized.is_empty() {
        return Err("the \"key\" is empty".to_owned());
    }
    let strokes = normalized
        .iter()
        .map(|stroke| {
            Keystroke::parse_with_os(stroke, host_os())
                .map_err(|_| format!("\"{stroke}\" is not a key"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Keys {
        text: normalized.join(" "),
        strokes,
    })
}

/// One stroke in GPUI's spelling, always in lower case.
fn normalize_stroke(stroke: &str) -> String {
    let lower = stroke.to_ascii_lowercase();
    // `ctrl-+` already names the plus key the GPUI way.
    if !lower.contains('+') || lower.ends_with("-+") || lower == "+" {
        return lower;
    }
    // `ctrl++` is Ctrl and the plus key.
    let (modifiers, key) = match lower.strip_suffix('+') {
        Some(rest) => (rest.strip_suffix('+').unwrap_or(rest), "+"),
        None => lower.rsplit_once('+').unwrap_or(("", &lower)),
    };
    modifiers
        .split('+')
        .filter(|modifier| !modifier.is_empty())
        .chain(std::iter::once(key))
        .collect::<Vec<_>>()
        .join("-")
}

/// The context in the form it is compared in; `None` for a blank one.
fn parse_context(text: &str) -> Result<Option<String>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    KeyBindingContextPredicate::parse(text)
        .map(|predicate| Some(predicate.to_string()))
        .map_err(|err| format!("the context \"{text}\" is not valid: {err}"))
}

/// The context a command's keys apply in unless the entry says otherwise,
/// for commands without a default key to take it from.
pub(crate) fn default_context(command: &str) -> Option<&'static str> {
    match command.split_once("::")?.0 {
        "workspace" => Some("Workspace"),
        "editor" => Some("Editor"),
        _ => None,
    }
}

/// How a stroke is printed, as `Ctrl+Shift+D`.
pub(crate) fn stroke_label(modifiers: Modifiers, key: &str) -> String {
    let platform = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Win"
    };
    let mut parts: Vec<String> = [
        (modifiers.control, "Ctrl"),
        (modifiers.shift, "Shift"),
        (modifiers.alt, "Alt"),
        (modifiers.platform, platform),
        (modifiers.function, "Fn"),
    ]
    .into_iter()
    .filter(|(held, _)| *held)
    .map(|(_, name)| name.to_owned())
    .collect();
    let mut chars = key.chars();
    parts.push(match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    });
    parts.join("+")
}

/// The edit that adds an entry for a command.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NewEntry {
    /// Offset the text goes to: right after the last entry.
    pub at: usize,
    pub text: String,
    /// Offset in the edited file of the empty key, between its quotes.
    pub cursor: usize,
}

/// An entry for `command` with an empty key, ready to be filled in, added
/// at the end of the list in `text`. `None` when `text` has no list.
pub(crate) fn new_entry(text: &str, command: &str) -> Option<NewEntry> {
    let blanked = blank_comments(text);
    let bytes = blanked.as_bytes();
    let close = code_indices(bytes)
        .into_iter()
        .rev()
        .find(|&index| bytes[index] == b']')?;
    let previous = (0..close)
        .rev()
        .find(|&index| !bytes[index].is_ascii_whitespace())?;
    let at = previous + 1;
    let separator = if matches!(bytes[previous], b'[' | b',') {
        "\n"
    } else {
        ",\n"
    };
    let opening = "    { \"key\": \"";
    let name = serde_json::to_string(command).ok()?;
    let mut text = format!("{separator}{opening}\", \"command\": {name} }}");
    // The closing bracket stays on a line of its own.
    if !blanked[at..close].contains('\n') {
        text.push('\n');
    }
    Some(NewEntry {
        at,
        cursor: at + separator.len() + opening.len(),
        text,
    })
}

/// `text` as plain JSON: comments and trailing commas replaced by spaces.
pub(crate) fn lenient_json(text: &str) -> String {
    blank_trailing_commas(&blank_comments(text))
}

/// `text` with every comment replaced by spaces, so that offsets and
/// lines stay where they were.
fn blank_comments(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    let mut index = 0;
    let mut in_string = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if in_string {
            match byte {
                b'\\' => index += 1,
                b'"' => in_string = false,
                _ => {}
            }
            index += 1;
            continue;
        }
        let end = match (byte, bytes.get(index + 1)) {
            (b'"', _) => {
                in_string = true;
                None
            }
            (b'/', Some(b'/')) => Some(
                bytes[index..]
                    .iter()
                    .position(|&byte| byte == b'\n')
                    .map_or(bytes.len(), |newline| index + newline),
            ),
            (b'/', Some(b'*')) => Some(
                text[index + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |close| index + 2 + close + 2),
            ),
            _ => None,
        };
        if let Some(end) = end {
            for blank in &mut bytes[index..end] {
                if *blank != b'\n' {
                    *blank = b' ';
                }
            }
            index = end;
        } else {
            index += 1;
        }
    }
    // Only whole comments were overwritten, with ASCII.
    String::from_utf8(bytes).unwrap_or_default()
}

/// `text` without the commas before a closing bracket, as JSON has none.
fn blank_trailing_commas(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    for index in code_indices(&bytes) {
        if bytes[index] != b',' {
            continue;
        }
        let next = bytes[index + 1..]
            .iter()
            .find(|byte| !byte.is_ascii_whitespace());
        if matches!(next, Some(b']' | b'}')) {
            bytes[index] = b' ';
        }
    }
    String::from_utf8(bytes).unwrap_or_default()
}

/// Offsets of the bytes outside string literals.
fn code_indices(bytes: &[u8]) -> Vec<usize> {
    let mut indices = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
        } else if byte == b'"' {
            in_string = true;
        } else {
            indices.push(index);
        }
    }
    indices
}

/// The line (from 1) each element of the top-level list starts on.
fn element_lines(text: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut depth = 0_usize;
    let mut expecting = false;
    let mut line = 1;
    let mut previous = 0;
    for index in code_indices(bytes) {
        line += bytes[previous..index].split(|&b| b == b'\n').count() - 1;
        previous = index;
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            continue;
        }
        if depth == 1 && expecting && byte != b',' && byte != b']' {
            lines.push(line);
            expecting = false;
        }
        match byte {
            b'[' | b'{' => {
                depth += 1;
                expecting = depth == 1;
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 1 => expecting = true,
            _ => {}
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(name: &str) -> bool {
        matches!(
            name,
            "editor::Undo"
                | "editor::DuplicateLines"
                | "editor::ToggleComment"
                | "workspace::Save"
                | "workspace::ToggleSidebar"
        )
    }

    fn keys(text: &str) -> String {
        parse_keys(text).expect("valid keys").text
    }

    #[test]
    fn both_key_styles_normalize() {
        assert_eq!(keys("ctrl-shift-d"), "ctrl-shift-d");
        assert_eq!(keys("Ctrl+Shift+D"), "ctrl-shift-d");
        assert_eq!(keys("Ctrl+K  Ctrl+O"), "ctrl-k ctrl-o");
        assert_eq!(keys("ctrl++"), "ctrl-+");
        assert_eq!(keys("ctrl-+"), "ctrl-+");
        assert_eq!(keys("ctrl+-"), "ctrl--");
        assert_eq!(keys("F12"), "f12");
        assert_eq!(keys("alt+up"), "alt-up");
    }

    #[test]
    fn bad_keys_are_refused() {
        assert!(parse_keys("").is_err());
        assert!(parse_keys("   ").is_err());
        assert!(parse_keys("ctrl-a-b").is_err());
    }

    #[test]
    fn entries_of_every_kind_parse() {
        let parsed = parse(
            r#"[
                { "key": "Ctrl+Shift+D", "command": "editor::DuplicateLines", "context": "Editor" },
                { "key": "ctrl-b", "command": "-workspace::ToggleSidebar" },
                { "command": "-workspace::Save" },
                { "key": "ctrl-k ctrl-o", "command": null }
            ]"#,
            known,
        );
        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        let ops: Vec<_> = parsed.entries.iter().map(|entry| &entry.op).collect();
        assert_eq!(
            ops,
            [
                &Op::Bind("editor::DuplicateLines".into()),
                &Op::Remove("workspace::ToggleSidebar".into()),
                &Op::Remove("workspace::Save".into()),
                &Op::Clear,
            ]
        );
        assert_eq!(parsed.entries[0].context.as_deref(), Some("Editor"));
        assert!(parsed.entries[2].keys.is_none());
    }

    #[test]
    fn comments_and_trailing_commas_are_allowed() {
        let text = "// header\n[\n  /* one */ { \"key\": \"ctrl-b\", \"command\": \"workspace::Save\" }, // x\n]\n";
        let parsed = parse(text, known);
        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        assert_eq!(parsed.entries.len(), 1);
        // Slashes inside strings are not comments.
        let parsed = parse(r#"[{ "key": "f1", "command": "http://x" }]"#, known);
        assert!(
            parsed.problems[0].contains("http://x"),
            "{:?}",
            parsed.problems
        );
    }

    #[test]
    fn mistakes_name_the_line_and_valid_entries_survive() {
        let parsed = parse(
            "[\n{ \"key\": \"ctrl-b\", \"command\": \"workspace::Nope\" },\n\n{ \"key\": \"ctrl-q\", \"command\": \"editor::Undo\" },\n{ \"key\": \"ctrl-a-b\", \"command\": \"editor::Undo\" },\n{ \"command\": \"editor::Undo\" },\n{ \"key\": \"f1\", \"command\": \"editor::Undo\", \"when\": \"x\" },\n{ \"key\": \"f2\", \"command\": \"editor::Undo\", \"context\": \"a &&\" }\n]",
            known,
        );
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.problems.len(), 5, "{:?}", parsed.problems);
        assert!(parsed.problems[0].starts_with("Line 2:"));
        assert!(parsed.problems[0].contains("workspace::Nope"));
        assert!(parsed.problems[1].starts_with("Line 5:"));
        assert!(parsed.problems[2].starts_with("Line 6:"));
        assert!(parsed.problems[3].starts_with("Line 7:"));
        assert!(parsed.problems[3].contains("when"));
        assert!(parsed.problems[4].starts_with("Line 8:"));
    }

    #[test]
    fn broken_json_reports_its_position() {
        let parsed = parse("[\n  { \"key\": \n]", known);
        assert_eq!(parsed.entries.len(), 0);
        assert_eq!(parsed.problems.len(), 1);
        assert!(
            parsed.problems[0].contains("line 3"),
            "{:?}",
            parsed.problems
        );
        assert_eq!(parse("{}", known).problems.len(), 1);
        assert_eq!(parse("[]", known).problems.len(), 0);
    }

    #[test]
    fn null_and_missing_commands_differ() {
        let parsed = parse(
            r#"[{ "key": "f1", "command": null }, { "key": "f1" }, { "command": null }]"#,
            known,
        );
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.problems.len(), 2);
    }

    #[test]
    fn removals_match_keys_and_context() {
        let all = |text: &str| parse(text, known).entries.remove(0);
        let ctrl_b = parse_keys("ctrl-b").expect("valid").strokes;
        let ctrl_q = parse_keys("ctrl-q").expect("valid").strokes;
        let every = all(r#"[{ "command": "-workspace::ToggleSidebar" }]"#);
        assert!(every.removes("workspace::ToggleSidebar", &ctrl_b, Some("Workspace")));
        assert!(!every.removes("workspace::Save", &ctrl_b, Some("Workspace")));
        let keyed = all(r#"[{ "key": "ctrl-b", "command": "-workspace::ToggleSidebar" }]"#);
        assert!(keyed.removes("workspace::ToggleSidebar", &ctrl_b, None));
        assert!(!keyed.removes("workspace::ToggleSidebar", &ctrl_q, None));
        let scoped = all(
            r#"[{ "key": "ctrl-b", "command": "-workspace::ToggleSidebar", "context": "Workspace" }]"#,
        );
        assert!(scoped.removes("workspace::ToggleSidebar", &ctrl_b, Some("Workspace")));
        assert!(!scoped.removes("workspace::ToggleSidebar", &ctrl_b, Some("Editor")));
        let bound = all(r#"[{ "key": "ctrl-b", "command": "workspace::ToggleSidebar" }]"#);
        assert!(!bound.removes("workspace::ToggleSidebar", &ctrl_b, None));
    }

    #[test]
    fn commands_get_their_namespaces_context() {
        assert_eq!(default_context("editor::Undo"), Some("Editor"));
        assert_eq!(default_context("workspace::Save"), Some("Workspace"));
        assert_eq!(default_context("menu::Confirm"), None);
        assert_eq!(default_context("plain"), None);
    }

    #[test]
    fn strokes_print_like_menus() {
        let print = |text: &str| {
            let stroke = &parse_keys(text).expect("valid").strokes[0];
            stroke_label(stroke.modifiers, &stroke.key)
        };
        assert_eq!(print("ctrl-shift-d"), "Ctrl+Shift+D");
        assert_eq!(print("shift-alt-f"), "Shift+Alt+F");
        assert_eq!(print("f12"), "F12");
        assert_eq!(print("ctrl-pageup"), "Ctrl+Pageup");
    }

    fn applied(text: &str, entry: &NewEntry) -> String {
        let mut out = text.to_owned();
        out.insert_str(entry.at, &entry.text);
        out
    }

    #[test]
    fn new_entries_extend_the_list() {
        let new = r#"{ "key": "", "command": "editor::Undo" }"#;
        let old = r#"{ "key": "f1", "command": "editor::Redo" }"#;
        for (text, expected) in [
            ("[]\n".to_owned(), format!("[\n    {new}\n]\n")),
            (
                "// c\n[\n]\n".to_owned(),
                format!("// c\n[\n    {new}\n]\n"),
            ),
            (
                format!("[\n    {old}\n]\n"),
                format!("[\n    {old},\n    {new}\n]\n"),
            ),
            (
                format!("[\n    {old},\n]\n"),
                format!("[\n    {old},\n    {new}\n]\n"),
            ),
            (format!("[ {old} ]"), format!("[ {old},\n    {new}\n ]")),
        ] {
            let entry = new_entry(&text, "editor::Undo").expect("a list");
            let edited = applied(&text, &entry);
            assert_eq!(edited, expected);
            assert_eq!(&edited[entry.cursor - 1..=entry.cursor], "\"\"");
            // What is written reads back, with the key still to be typed.
            let parsed = parse(&edited, |_| true);
            assert!(parsed.entries.len() <= 2, "{:?}", parsed.problems);
        }
        assert!(new_entry("{}", "editor::Undo").is_none());
        assert!(new_entry("", "editor::Undo").is_none());
    }

    #[test]
    fn a_closing_bracket_in_a_comment_or_string_is_ignored() {
        let text = "[\n  { \"key\": \"]\", \"command\": \"x\" }\n  // ]\n]\n";
        let entry = new_entry(text, "editor::Undo").expect("a list");
        let edited = applied(text, &entry);
        assert!(edited.contains("\"x\" },\n    { \"key\": \"\""), "{edited}");
        assert!(edited.ends_with("// ]\n]\n"), "{edited}");
    }

    #[test]
    fn the_template_is_an_empty_list() {
        let parsed = parse(TEMPLATE, known);
        assert_eq!(parsed.entries.len(), 0);
        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        assert!(new_entry(TEMPLATE, "editor::Undo").is_some());
    }
}
