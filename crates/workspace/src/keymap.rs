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
//! This module reads and checks the file, and [`edit`] changes its text;
//! `keybindings` puts the entries into the application's key map.

mod edit;

use std::collections::HashSet;

use serde::{Deserialize, Deserializer};
use vireo_ui::gpui::{KeyBindingContextPredicate, Keystroke, Modifiers, OperatingSystem};

pub(crate) use edit::{Change, apply as apply_changes};

use crate::config_problems::{Located, Problem, Severity, read_entry, syntax_error};
use crate::json_tree::{self, Node};
use crate::jsonc::{blank_comments, code_indices, lenient_json};
use crate::suggest;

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
    /// One mistake per entry left out, with its place in the text.
    pub problems: Vec<Problem>,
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

/// The commands an entry may name.
pub(crate) trait Commands {
    /// Whether `name` is a known action.
    fn knows(&self, name: &str) -> bool;

    /// The known action `name` is most likely a mistake for.
    fn nearest(&self, _name: &str) -> Option<String> {
        None
    }
}

/// A test that says whether a name is a known action, with no suggestions.
impl<F: Fn(&str) -> bool> Commands for F {
    fn knows(&self, name: &str) -> bool {
        self(name)
    }
}

/// Every name is a known action: for reading a file that is not checked
/// against the actions there are.
pub(crate) struct AnyCommand;

impl Commands for AnyCommand {
    fn knows(&self, _name: &str) -> bool {
        true
    }
}

/// The names of the actions that are registered.
pub(crate) struct Names<'a>(pub HashSet<&'a str>);

impl Commands for Names<'_> {
    fn knows(&self, name: &str) -> bool {
        self.0.contains(name)
    }

    fn nearest(&self, name: &str) -> Option<String> {
        let mut names: Vec<&str> = self.0.iter().copied().collect();
        // The same answer every time, whatever order the set is in.
        names.sort_unstable();
        suggest::closest(name, names).map(str::to_owned)
    }
}

/// Reads the file, which may have comments, trailing commas and a byte order
/// mark. `commands` says which names are known actions. Each mistake says where
/// it is in `text`.
pub(crate) fn parse(text: &str, commands: &impl Commands) -> Parsed {
    let clean = lenient_json(text);
    if clean.trim().is_empty() {
        return Parsed::default();
    }
    let file = match serde_json::from_str::<serde_json::Value>(&clean) {
        Ok(serde_json::Value::Array(_)) => json_tree::parse(&clean),
        Ok(_) => {
            let start = clean.len() - clean.trim_start().len();
            let range = start..start + 1;
            let message = "the file must hold a list of key bindings".to_owned();
            return Parsed {
                entries: Vec::new(),
                problems: vec![Problem::new(text, range, Severity::Error, message)],
            };
        }
        Err(err) => {
            return Parsed {
                entries: Vec::new(),
                problems: vec![syntax_error(text, &clean, &err)],
            };
        }
    };
    let mut parsed = Parsed::default();
    for node in file.items() {
        match entry(&clean, node, commands) {
            Ok(entry) => parsed.entries.push(entry),
            Err(mistake) => parsed.problems.push(mistake.warning(text)),
        }
    }
    parsed
}

/// The entry `node` of the file `clean`, or what is wrong with it.
fn entry(clean: &str, node: &Node, commands: &impl Commands) -> Result<Entry, Located> {
    let raw: Raw = read_entry(clean, node)?;
    let about = |field: &str| {
        let range = node.place(field);
        move |message: String| Located::new(range, message)
    };
    let command = match raw.command {
        Command::Missing => {
            return Err(Located::new(node.anchor(), "the entry has no \"command\""));
        }
        Command::Null => None,
        Command::Name(name) => Some(name),
    };
    let keys = raw
        .key
        .as_deref()
        .map(parse_keys)
        .transpose()
        .map_err(about("key"))?;
    let context = raw
        .context
        .as_deref()
        .map(parse_context)
        .transpose()
        .map_err(about("context"))?
        .flatten();
    let known = |name: &str| {
        if commands.knows(name) {
            Ok(name.to_owned())
        } else {
            let hint = commands
                .nearest(name)
                .map_or_else(String::new, |near| format!(" (did you mean \"{near}\"?)"));
            Err(about("command")(format!(
                "\"{name}\" is not a command{hint}"
            )))
        }
    };
    let op = match command {
        None if keys.is_some() => Op::Clear,
        None => {
            return Err(about("command")(
                "a null command needs a \"key\"".to_owned(),
            ));
        }
        Some(name) => match name.strip_prefix('-') {
            Some(name) => Op::Remove(known(name)?),
            None if keys.is_some() => Op::Bind(known(&name)?),
            None => return Err(about("command")(format!("\"{name}\" needs a \"key\""))),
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
pub(crate) fn parse_context(text: &str) -> Result<Option<String>, String> {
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

/// Where a new entry goes in the text of the file.
#[derive(Debug, PartialEq, Eq)]
struct Insertion {
    /// Offset the entry goes to: right after the last one.
    at: usize,
    /// What separates the entry from the one before it.
    separator: &'static str,
    /// Whether the closing bracket needs a line of its own after the entry.
    newline: bool,
}

/// Where an entry goes at the end of the list in `text`. `None` when `text`
/// has no list.
fn insertion(text: &str) -> Option<Insertion> {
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
    Some(Insertion {
        at,
        separator,
        // The closing bracket stays on a line of its own.
        newline: !blanked[at..close].contains('\n'),
    })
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
    fn an_unknown_command_suggests_the_nearest_action() {
        let names = || {
            Names(
                ["editor::DuplicateLines", "workspace::Save"]
                    .into_iter()
                    .collect(),
            )
        };
        let text = "[\n  { \"key\": \"ctrl-d\", \"command\": \"editor::DuplicateLine\" },\n  { \"key\": \"ctrl-e\", \"command\": \"nothing::Alike\" },\n  { \"key\": \"ctrl-s\", \"command\": \"workspace::Save\" }\n]";
        let parsed = parse(text, &names());
        assert_eq!(parsed.entries.len(), 1);
        // Each mistake is pointed at the name of the command, where a squiggle
        // goes.
        let found: Vec<(&str, usize, &str)> = parsed
            .problems
            .iter()
            .map(|problem| {
                (
                    &text[problem.range.clone()],
                    problem.line,
                    problem.message.as_str(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                (
                    "\"editor::DuplicateLine\"",
                    2,
                    "\"editor::DuplicateLine\" is not a command (did you mean \"editor::DuplicateLines\"?)"
                ),
                (
                    "\"nothing::Alike\"",
                    3,
                    "\"nothing::Alike\" is not a command"
                ),
            ]
        );
        assert_eq!(
            parsed.problems[1].located(),
            "\"nothing::Alike\" is not a command at line 3 column 33"
        );
    }

    #[test]
    fn a_byte_order_mark_does_not_shift_the_places() {
        let text = "\u{feff}[{ \"key\": \"f1\", \"command\": \"nope\" }]";
        let parsed = parse(text, &known);
        assert_eq!(&text[parsed.problems[0].range.clone()], "\"nope\"");
        assert_eq!(parsed.problems[0].column, 29);
    }

    #[test]
    fn a_wrong_type_is_told_short_at_the_value() {
        let text = r#"[{ "key": 5, "command": "editor::Undo" }, { "key": "f1", "command": "editor::Undo", "when": "x" }]"#;
        let parsed = parse(text, &known);
        let found: Vec<(&str, &str)> = parsed
            .problems
            .iter()
            .map(|problem| (&text[problem.range.clone()], problem.message.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("5", "expected a string, found a number"),
                ("\"when\"", "unknown field `when`"),
            ]
        );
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
            &known,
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
        let parsed = parse(text, &known);
        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        assert_eq!(parsed.entries.len(), 1);
        // Slashes inside strings are not comments.
        let parsed = parse(r#"[{ "key": "f1", "command": "http://x" }]"#, &known);
        assert!(
            parsed.problems[0].message.contains("http://x"),
            "{:?}",
            parsed.problems
        );
    }

    #[test]
    fn mistakes_name_the_line_and_valid_entries_survive() {
        let parsed = parse(
            "[\n{ \"key\": \"ctrl-b\", \"command\": \"workspace::Nope\" },\n\n{ \"key\": \"ctrl-q\", \"command\": \"editor::Undo\" },\n{ \"key\": \"ctrl-a-b\", \"command\": \"editor::Undo\" },\n{ \"command\": \"editor::Undo\" },\n{ \"key\": \"f1\", \"command\": \"editor::Undo\", \"when\": \"x\" },\n{ \"key\": \"f2\", \"command\": \"editor::Undo\", \"context\": \"a &&\" }\n]",
            &known,
        );
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.problems.len(), 5, "{:?}", parsed.problems);
        let lines: Vec<usize> = parsed.problems.iter().map(|problem| problem.line).collect();
        assert_eq!(lines, [2, 5, 6, 7, 8]);
        assert!(parsed.problems[0].message.contains("workspace::Nope"));
        assert!(parsed.problems[3].message.contains("when"));
        assert!(
            parsed
                .problems
                .iter()
                .all(|problem| problem.severity == Severity::Warning)
        );
    }

    #[test]
    fn broken_json_reports_its_position() {
        let parsed = parse("[\n  { \"key\": \n]", &known);
        assert_eq!(parsed.entries.len(), 0);
        assert_eq!(parsed.problems.len(), 1);
        assert_eq!(parsed.problems[0].line, 3);
        assert_eq!(parsed.problems[0].severity, Severity::Error);
        assert_eq!(parsed.problems[0].message, "expected a value");
        assert_eq!(parse("{}", &known).problems.len(), 1);
        assert_eq!(parse("[]", &known).problems.len(), 0);
        // A file with nothing in it binds nothing, and is no mistake.
        assert!(parse("", &known).problems.is_empty(), "an empty file");
        assert!(
            parse("// nothing yet\n", &known).problems.is_empty(),
            "a comment"
        );
    }

    #[test]
    fn null_and_missing_commands_differ() {
        let parsed = parse(
            r#"[{ "key": "f1", "command": null }, { "key": "f1" }, { "command": null }]"#,
            &known,
        );
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.problems.len(), 2);
    }

    #[test]
    fn removals_match_keys_and_context() {
        let all = |text: &str| parse(text, &known).entries.remove(0);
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

    fn placed(text: &str) -> Option<(usize, &'static str, bool)> {
        insertion(text).map(|place| (place.at, place.separator, place.newline))
    }

    #[test]
    fn entries_go_after_the_last_one() {
        assert_eq!(placed("[]\n"), Some((1, "\n", true)));
        assert_eq!(placed("// c\n[\n]\n"), Some((6, "\n", false)));
        let one = "[\n    { \"key\": \"a\" }\n]\n";
        assert_eq!(
            placed(one),
            Some((one.find('}').expect("an end") + 1, ",\n", false))
        );
        let trailing = "[ { \"key\": \"a\" }, ]";
        assert_eq!(
            placed(trailing),
            Some((trailing.find(',').expect("a comma") + 1, "\n", true))
        );
        assert_eq!(placed("{}"), None);
        assert_eq!(placed(""), None);
    }

    #[test]
    fn a_closing_bracket_in_a_comment_or_string_is_ignored() {
        let text = "[\n  { \"key\": \"]\", \"command\": \"x\" }\n  // ]\n]\n";
        let (at, _, _) = placed(text).expect("a list");
        assert_eq!(&text[..at], "[\n  { \"key\": \"]\", \"command\": \"x\" }");
    }

    #[test]
    fn the_template_is_an_empty_list() {
        let parsed = parse(TEMPLATE, &known);
        assert_eq!(parsed.entries.len(), 0);
        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        assert!(insertion(TEMPLATE).is_some());
    }
}
