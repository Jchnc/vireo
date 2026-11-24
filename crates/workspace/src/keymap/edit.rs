//! Changes to the text of the key bindings file that leave its comments, and
//! the entries they do not concern, as they were.
//!
//! The shortcuts editor asks for [`Change`]s; [`apply`] turns the text of the
//! file into the text with them made. Nothing is written here.

use std::ops::Range;

use super::{
    Entry, Op, blank_comments, blank_trailing_commas, code_indices, entry, insertion, parse_keys,
};

/// What the shortcuts editor asks of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Change {
    /// Binds `keys` to `command`, where `context` says; the command's own
    /// context when absent.
    Bind {
        command: String,
        keys: String,
        context: Option<String>,
    },
    /// Takes `keys` from `command`: the user's own entry is dropped, and a
    /// key of the defaults is removed by an entry of its own.
    Unbind {
        command: String,
        keys: String,
        context: Option<String>,
        /// Whether the keys come from the user's file rather than the defaults.
        user: bool,
    },
    /// Drops every entry of the file about `command`, which brings its
    /// default keys back.
    Reset { command: String },
}

/// An entry of the file and where its text is.
struct Located {
    span: Range<usize>,
    entry: Entry,
}

/// The text of `text` with `changes` made, in order.
pub(crate) fn apply(text: &str, changes: &[Change]) -> Result<String, String> {
    let mut text = text.to_owned();
    for change in changes {
        match change {
            Change::Bind {
                command,
                keys,
                context,
            } => bind(&mut text, command, keys, context.as_deref())?,
            Change::Unbind {
                command,
                keys,
                context,
                user,
            } => unbind(&mut text, command, keys, context.as_deref(), *user)?,
            Change::Reset { command } => {
                while let Some(found) = locate(&text)
                    .into_iter()
                    .find(|found| is_about(&found.entry, command))
                {
                    cut(&mut text, &found.span);
                }
            }
        }
    }
    Ok(text)
}

/// Whether the entry binds or removes keys of `command`.
fn is_about(entry: &Entry, command: &str) -> bool {
    matches!(&entry.op, Op::Bind(name) | Op::Remove(name) if name == command)
}

fn bind(text: &mut String, command: &str, keys: &str, context: Option<&str>) -> Result<(), String> {
    let wanted = parse_keys(keys)?;
    // Binding keys that an entry removed only needs the removal gone.
    let removal = locate(text).into_iter().find(|found| {
        found.entry.keys.is_some()
            && found.entry.removes(command, &wanted.strokes, context)
            && found.entry.context.as_deref() == context
    });
    if let Some(found) = removal {
        cut(text, &found.span);
        return Ok(());
    }
    let already = locate(text).into_iter().any(|found| {
        matches!(&found.entry.op, Op::Bind(name) if name == command)
            && found.entry.keys.as_ref().map(|keys| &keys.strokes) == Some(&wanted.strokes)
            && found.entry.context.as_deref() == context
    });
    if already {
        return Ok(());
    }
    append(text, &object(&wanted.text, command, context))
}

fn unbind(
    text: &mut String,
    command: &str,
    keys: &str,
    context: Option<&str>,
    user: bool,
) -> Result<(), String> {
    let wanted = parse_keys(keys)?;
    if user {
        while let Some(found) = locate(text).into_iter().find(|found| {
            matches!(&found.entry.op, Op::Bind(name) if name == command)
                && found.entry.keys.as_ref().map(|keys| &keys.strokes) == Some(&wanted.strokes)
                && (context.is_none() || found.entry.context.as_deref() == context)
        }) {
            cut(text, &found.span);
        }
        return Ok(());
    }
    let removed = locate(text).into_iter().any(|found| {
        found.entry.keys.is_some()
            && found.entry.removes(command, &wanted.strokes, context)
            && found.entry.context.as_deref() == context
    });
    if removed {
        return Ok(());
    }
    append(text, &object(&wanted.text, &format!("-{command}"), context))
}

/// The entry as written to the file.
fn object(keys: &str, command: &str, context: Option<&str>) -> String {
    let quote = |text: &str| serde_json::to_string(text).unwrap_or_default();
    let context = context.map_or_else(String::new, |context| {
        format!(", \"context\": {}", quote(context))
    });
    format!(
        "{{ \"key\": {}, \"command\": {}{context} }}",
        quote(keys),
        quote(command)
    )
}

/// Adds `object` after the last entry.
fn append(text: &mut String, object: &str) -> Result<(), String> {
    let place = insertion(text).ok_or_else(|| {
        "The file has no list of entries to add to. Put the entries between [ and ].".to_owned()
    })?;
    let mut piece = format!("{}    {object}", place.separator);
    if place.newline {
        piece.push('\n');
    }
    text.insert_str(place.at, &piece);
    Ok(())
}

/// The entries of the list that can be read, with where each is.
fn locate(text: &str) -> Vec<Located> {
    let clean = blank_trailing_commas(&blank_comments(
        text.strip_prefix('\u{feff}').unwrap_or(text),
    ));
    // A byte order mark would shift every offset.
    let shift = text.len() - text.strip_prefix('\u{feff}').unwrap_or(text).len();
    object_spans(&clean)
        .into_iter()
        .filter_map(|span| {
            let value = serde_json::from_str(&clean[span.clone()]).ok()?;
            let entry = entry(value, &|_| true).ok()?;
            Some(Located {
                span: span.start + shift..span.end + shift,
                entry,
            })
        })
        .collect()
}

/// Where the objects directly in the top-level list are.
fn object_spans(clean: &str) -> Vec<Range<usize>> {
    let bytes = clean.as_bytes();
    let mut spans = Vec::new();
    let mut depth = 0_usize;
    let mut start = None;
    for index in code_indices(bytes) {
        match bytes[index] {
            b'[' => depth += 1,
            b'{' => {
                depth += 1;
                if depth == 2 {
                    start = Some(index);
                }
            }
            b']' => depth = depth.saturating_sub(1),
            b'}' => {
                if depth == 2
                    && let Some(start) = start.take()
                {
                    spans.push(start..index + 1);
                }
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    spans
}

/// Removes the entry at `span` with the comma that separates it from its
/// neighbour, and the line it was alone on.
fn cut(text: &mut String, span: &Range<usize>) {
    let blanked = blank_comments(text);
    let bytes = blanked.as_bytes();
    let line_start = text[..span.start].rfind('\n').map_or(0, |at| at + 1);
    let indented = text[line_start..span.start].trim().is_empty();
    let line_end = |from: usize| text[from..].find('\n').map_or(text.len(), |at| from + at);
    let next = (span.end..bytes.len()).find(|&at| !bytes[at].is_ascii_whitespace());
    let range = match next {
        Some(comma) if bytes[comma] == b',' => {
            let end = comma + 1;
            let rest = line_end(end);
            if indented && text[end..rest].trim().is_empty() {
                line_start..(rest + 1).min(text.len())
            } else {
                span.start..end
            }
        }
        _ => {
            let previous = (0..span.start)
                .rev()
                .find(|&at| !bytes[at].is_ascii_whitespace());
            match previous {
                Some(comma) if bytes[comma] == b',' => comma..span.end,
                _ => {
                    let rest = line_end(span.end);
                    if indented && text[span.end..rest].trim().is_empty() {
                        line_start..(rest + 1).min(text.len())
                    } else {
                        span.clone()
                    }
                }
            }
        }
    };
    text.replace_range(range, "");
}

/// The entries of `text`, for callers that only need to read them.
#[cfg(test)]
fn entries(text: &str) -> super::Parsed {
    super::parse(text, |_| true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bind_change(command: &str, keys: &str) -> Change {
        Change::Bind {
            command: command.into(),
            keys: keys.into(),
            context: None,
        }
    }

    fn unbind_change(command: &str, keys: &str, user: bool) -> Change {
        Change::Unbind {
            command: command.into(),
            keys: keys.into(),
            context: None,
            user,
        }
    }

    const FILE: &str = "// my keys\n[\n    { \"key\": \"ctrl-a\", \"command\": \"editor::Undo\" }, // first\n    { \"key\": \"ctrl-b\", \"command\": \"editor::Redo\" },\n    { \"key\": \"ctrl-c\", \"command\": \"workspace::Save\" }\n]\n";

    #[test]
    fn binding_extends_the_list_and_keeps_comments() {
        let edited = apply(FILE, &[bind_change("editor::Find", "Ctrl+F")]).expect("edited");
        assert!(edited.starts_with("// my keys\n"));
        assert!(edited.contains("// first"));
        assert!(edited.contains(r#"{ "key": "ctrl-f", "command": "editor::Find" }"#));
        let parsed = entries(&edited);
        assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
        assert_eq!(parsed.entries.len(), 4);
    }

    #[test]
    fn binding_starts_a_list_in_the_template() {
        let edited = apply(
            super::super::TEMPLATE,
            &[bind_change("editor::Undo", "ctrl-z")],
        )
        .expect("edited");
        assert_eq!(entries(&edited).entries.len(), 1);
        assert!(edited.contains("// Add key bindings here"));
    }

    #[test]
    fn a_context_is_written_when_given() {
        let change = Change::Bind {
            command: "editor::Undo".into(),
            keys: "ctrl-z".into(),
            context: Some("Editor".into()),
        };
        let edited = apply("[]", &[change]).expect("edited");
        let parsed = entries(&edited);
        assert_eq!(parsed.entries[0].context.as_deref(), Some("Editor"));
    }

    #[test]
    fn binding_the_same_keys_twice_adds_one_entry() {
        let once = apply("[]", &[bind_change("editor::Undo", "ctrl-z")]).expect("edited");
        let twice = apply(&once, &[bind_change("editor::Undo", "Ctrl+Z")]).expect("edited");
        assert_eq!(once, twice);
    }

    #[test]
    fn a_text_without_a_list_is_refused() {
        assert!(apply("{}", &[bind_change("editor::Undo", "ctrl-z")]).is_err());
        assert!(apply("[]", &[bind_change("editor::Undo", "")]).is_err());
    }

    #[test]
    fn unbinding_drops_the_users_entry_wherever_it_is() {
        for (keys, left) in [("ctrl-a", 2), ("ctrl-b", 2), ("ctrl-c", 2)] {
            let edited =
                apply(FILE, &[unbind_change(command_of(keys), keys, true)]).expect("edited");
            let parsed = entries(&edited);
            assert!(parsed.problems.is_empty(), "{keys}: {edited}");
            assert_eq!(parsed.entries.len(), left, "{keys}: {edited}");
            assert!(!edited.contains(&format!("\"{keys}\"")), "{edited}");
        }
        let edited = apply(FILE, &[unbind_change("editor::Undo", "ctrl-a", true)]).expect("edited");
        assert!(edited.contains("// my keys"));
        assert!(!edited.contains("// first\n    //"));
    }

    fn command_of(keys: &str) -> &'static str {
        match keys {
            "ctrl-a" => "editor::Undo",
            "ctrl-b" => "editor::Redo",
            _ => "workspace::Save",
        }
    }

    #[test]
    fn the_only_entry_can_go() {
        let text = "[\n    { \"key\": \"ctrl-a\", \"command\": \"editor::Undo\" }\n]\n";
        let edited = apply(text, &[unbind_change("editor::Undo", "ctrl-a", true)]).expect("edited");
        assert_eq!(edited, "[\n]\n");
    }

    #[test]
    fn a_default_key_is_removed_by_an_entry() {
        let edited =
            apply("[]", &[unbind_change("workspace::Save", "ctrl-s", false)]).expect("edited");
        let parsed = entries(&edited);
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.entries[0].op, Op::Remove("workspace::Save".into()));
        let again = apply(
            &edited,
            &[unbind_change("workspace::Save", "Ctrl+S", false)],
        )
        .expect("edited");
        assert_eq!(edited, again);
    }

    #[test]
    fn binding_a_removed_default_key_drops_the_removal() {
        let removed =
            apply("[]", &[unbind_change("workspace::Save", "ctrl-s", false)]).expect("edited");
        let back = apply(&removed, &[bind_change("workspace::Save", "ctrl-s")]).expect("edited");
        assert_eq!(entries(&back).entries.len(), 0);
    }

    #[test]
    fn a_reset_drops_every_entry_of_the_command() {
        let text = "[\n    { \"key\": \"ctrl-a\", \"command\": \"editor::Undo\" },\n    { \"key\": \"ctrl-b\", \"command\": \"-editor::Undo\" },\n    { \"key\": \"ctrl-c\", \"command\": \"editor::Redo\" }\n]\n";
        let edited = apply(
            text,
            &[Change::Reset {
                command: "editor::Undo".into(),
            }],
        )
        .expect("edited");
        let parsed = entries(&edited);
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.entries[0].op, Op::Bind("editor::Redo".into()));
    }

    #[test]
    fn braces_in_strings_and_comments_do_not_confuse_the_entries() {
        let text = "[\n    // { \"key\": \"x\" }\n    { \"key\": \"ctrl-a\", \"command\": \"editor::Un}do\", \"context\": \"Editor\" }\n]\n";
        let edited = apply(text, &[bind_change("editor::Redo", "ctrl-b")]).expect("edited");
        assert_eq!(entries(&edited).entries.len(), 2, "{edited}");
        assert!(edited.contains("// { \"key\": \"x\" }"));
    }
}
