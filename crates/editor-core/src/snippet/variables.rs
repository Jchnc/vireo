//! The variables a snippet can write, such as `$TM_FILENAME` or
//! `$CURRENT_YEAR`, and what they are worth where the snippet goes.

use std::fmt::Write as _;
use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::path::{Path, PathBuf};

use super::clock::Clock;

/// Every variable a snippet may name. One of these that has no value where
/// the snippet goes is written as nothing; any other name is written as
/// itself, as a place to type.
const KNOWN: &[&str] = &[
    "TM_SELECTED_TEXT",
    "TM_CURRENT_LINE",
    "TM_CURRENT_WORD",
    "TM_LINE_INDEX",
    "TM_LINE_NUMBER",
    "TM_FILENAME",
    "TM_FILENAME_BASE",
    "TM_DIRECTORY",
    "TM_FILEPATH",
    "RELATIVE_FILEPATH",
    "CLIPBOARD",
    "WORKSPACE_NAME",
    "WORKSPACE_FOLDER",
    "CURSOR_INDEX",
    "CURSOR_NUMBER",
    "CURRENT_YEAR",
    "CURRENT_YEAR_SHORT",
    "CURRENT_MONTH",
    "CURRENT_MONTH_NAME",
    "CURRENT_MONTH_NAME_SHORT",
    "CURRENT_DATE",
    "CURRENT_DAY_NAME",
    "CURRENT_DAY_NAME_SHORT",
    "CURRENT_HOUR",
    "CURRENT_MINUTE",
    "CURRENT_SECOND",
    "CURRENT_SECONDS_UNIX",
    "CURRENT_TIMEZONE_OFFSET",
    "RANDOM",
    "RANDOM_HEX",
    "UUID",
    "BLOCK_COMMENT_START",
    "BLOCK_COMMENT_END",
    "LINE_COMMENT",
];

/// Whether `name` is one of the variables snippets know.
pub fn is_known(name: &str) -> bool {
    KNOWN.contains(&name)
}

/// What the place a snippet goes into tells: the file, the cursor, the
/// clipboard. Values nobody supplied are left out when asked for.
#[derive(Clone, Debug, Default)]
pub struct Variables {
    /// The file being edited.
    pub file: Option<PathBuf>,
    /// The folder the file is shown under.
    pub workspace: Option<PathBuf>,
    /// The text selected where the snippet goes.
    pub selected_text: String,
    /// The line of the cursor, without its line break.
    pub current_line: String,
    /// The word at the cursor.
    pub current_word: String,
    /// The line of the cursor, counted from 0.
    pub line_index: usize,
    /// The cursor among several, counted from 0.
    pub cursor_index: usize,
    /// The text on the clipboard.
    pub clipboard: Option<String>,
    /// What starts a comment that runs to the end of the line.
    pub line_comment: Option<String>,
    /// What starts and ends a comment that may span lines.
    pub block_comment: Option<(String, String)>,
    /// The moment to write; the present when not given.
    pub clock: Option<Clock>,
}

impl Variables {
    /// The value of `name`, or `None` when it has none here.
    pub fn resolve(&self, name: &str) -> Option<String> {
        let value = match name {
            "TM_SELECTED_TEXT" => self.selected_text.clone(),
            "TM_CURRENT_LINE" => self.current_line.clone(),
            "TM_CURRENT_WORD" => self.current_word.clone(),
            "TM_LINE_INDEX" => self.line_index.to_string(),
            "TM_LINE_NUMBER" => (self.line_index + 1).to_string(),
            "CURSOR_INDEX" => self.cursor_index.to_string(),
            "CURSOR_NUMBER" => (self.cursor_index + 1).to_string(),
            "CLIPBOARD" => self.clipboard.clone()?,
            "LINE_COMMENT" => self.line_comment.clone()?,
            "BLOCK_COMMENT_START" => self.block_comment.as_ref()?.0.clone(),
            "BLOCK_COMMENT_END" => self.block_comment.as_ref()?.1.clone(),
            "RANDOM" => format!("{:06}", random() % 1_000_000),
            "RANDOM_HEX" => format!("{:06x}", random() % 0x0100_0000),
            "UUID" => uuid(),
            _ => {
                return self
                    .path_variable(name)
                    .or_else(|| self.time_variable(name));
            }
        };
        Some(value)
    }

    fn path_variable(&self, name: &str) -> Option<String> {
        let file = self.file.as_deref()?;
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let workspace = || self.workspace.as_deref();
        Some(match name {
            "TM_FILENAME" => text(Path::new(file.file_name()?)),
            "TM_FILENAME_BASE" => text(Path::new(file.file_stem()?)),
            "TM_DIRECTORY" => text(file.parent()?),
            "TM_FILEPATH" => text(file),
            "RELATIVE_FILEPATH" => text(file.strip_prefix(workspace()?).ok()?),
            "WORKSPACE_NAME" => text(Path::new(workspace()?.file_name()?)),
            "WORKSPACE_FOLDER" => text(workspace()?),
            _ => return None,
        })
    }

    fn time_variable(&self, name: &str) -> Option<String> {
        let rest = name.strip_prefix("CURRENT_")?;
        let clock = self.clock.unwrap_or_else(Clock::now);
        Some(match rest {
            "YEAR" => clock.year.to_string(),
            "YEAR_SHORT" => format!("{:02}", clock.year.rem_euclid(100)),
            "MONTH" => format!("{:02}", clock.month),
            "MONTH_NAME" => clock.month_name().to_owned(),
            "MONTH_NAME_SHORT" => clock.month_name()[..3].to_owned(),
            "DATE" => format!("{:02}", clock.day),
            "DAY_NAME" => clock.day_name().to_owned(),
            "DAY_NAME_SHORT" => clock.day_name()[..3].to_owned(),
            "HOUR" => format!("{:02}", clock.hour),
            "MINUTE" => format!("{:02}", clock.minute),
            "SECOND" => format!("{:02}", clock.second),
            "SECONDS_UNIX" => clock.unix.to_string(),
            // Times are in UTC.
            "TIMEZONE_OFFSET" => "+00:00".to_owned(),
            _ => return None,
        })
    }
}

/// A number nobody could have guessed. The standard library seeds every
/// hasher of its default state from the system's randomness.
fn random() -> u64 {
    RandomState::new().build_hasher().finish()
}

/// A random version 4 UUID in its usual spelling.
fn uuid() -> String {
    let mut bytes = [0_u8; 16];
    for half in bytes.chunks_mut(8) {
        half.copy_from_slice(&random().to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    });
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variables() -> Variables {
        Variables {
            file: Some(PathBuf::from("/work/app/src/main.rs")),
            workspace: Some(PathBuf::from("/work/app")),
            selected_text: "sel".to_owned(),
            current_line: "let x = 1;".to_owned(),
            current_word: "x".to_owned(),
            line_index: 4,
            cursor_index: 1,
            clipboard: Some("clip".to_owned()),
            line_comment: Some("//".to_owned()),
            block_comment: Some(("/*".to_owned(), "*/".to_owned())),
            // 2024-02-29 13:45:09 UTC, a Thursday.
            clock: Some(Clock::at(1_709_214_309)),
        }
    }

    fn value(name: &str) -> Option<String> {
        variables().resolve(name)
    }

    #[test]
    fn the_file_and_the_folder_are_split_into_their_parts() {
        assert_eq!(value("TM_FILENAME").as_deref(), Some("main.rs"));
        assert_eq!(value("TM_FILENAME_BASE").as_deref(), Some("main"));
        let directory = value("TM_DIRECTORY").expect("a directory");
        assert!(directory.replace('\\', "/").ends_with("work/app/src"));
        assert_eq!(value("WORKSPACE_NAME").as_deref(), Some("app"));
        let relative = value("RELATIVE_FILEPATH").expect("inside the folder");
        assert_eq!(relative.replace('\\', "/"), "src/main.rs");
        assert!(value("TM_FILEPATH").is_some() && value("WORKSPACE_FOLDER").is_some());
    }

    #[test]
    fn the_text_around_the_cursor() {
        assert_eq!(value("TM_SELECTED_TEXT").as_deref(), Some("sel"));
        assert_eq!(value("TM_CURRENT_LINE").as_deref(), Some("let x = 1;"));
        assert_eq!(value("TM_CURRENT_WORD").as_deref(), Some("x"));
        assert_eq!(value("TM_LINE_INDEX").as_deref(), Some("4"));
        assert_eq!(value("TM_LINE_NUMBER").as_deref(), Some("5"));
        assert_eq!(value("CURSOR_INDEX").as_deref(), Some("1"));
        assert_eq!(value("CURSOR_NUMBER").as_deref(), Some("2"));
        assert_eq!(value("CLIPBOARD").as_deref(), Some("clip"));
        assert_eq!(value("LINE_COMMENT").as_deref(), Some("//"));
        assert_eq!(value("BLOCK_COMMENT_START").as_deref(), Some("/*"));
        assert_eq!(value("BLOCK_COMMENT_END").as_deref(), Some("*/"));
    }

    #[test]
    fn the_date_and_the_time() {
        let expected = [
            ("CURRENT_YEAR", "2024"),
            ("CURRENT_YEAR_SHORT", "24"),
            ("CURRENT_MONTH", "02"),
            ("CURRENT_MONTH_NAME", "February"),
            ("CURRENT_MONTH_NAME_SHORT", "Feb"),
            ("CURRENT_DATE", "29"),
            ("CURRENT_DAY_NAME", "Thursday"),
            ("CURRENT_DAY_NAME_SHORT", "Thu"),
            ("CURRENT_HOUR", "13"),
            ("CURRENT_MINUTE", "45"),
            ("CURRENT_SECOND", "09"),
            ("CURRENT_SECONDS_UNIX", "1709214309"),
            ("CURRENT_TIMEZONE_OFFSET", "+00:00"),
        ];
        for (name, text) in expected {
            assert_eq!(value(name).as_deref(), Some(text), "{name}");
        }
    }

    #[test]
    fn random_values_have_their_shapes() {
        let random = value("RANDOM").expect("a number");
        assert_eq!(random.len(), 6);
        assert!(random.chars().all(|c| c.is_ascii_digit()));
        let hex = value("RANDOM_HEX").expect("a number");
        assert_eq!(hex.len(), 6);
        assert!(hex.chars().all(|c| c.is_ascii_hexdigit()));
        let id = value("UUID").expect("an id");
        let parts: Vec<usize> = id.split('-').map(str::len).collect();
        assert_eq!(parts, [8, 4, 4, 4, 12]);
        assert!(
            id.split('-')
                .nth(2)
                .is_some_and(|part| part.starts_with('4'))
        );
        assert_ne!(id, value("UUID").expect("another id"));
    }

    #[test]
    fn what_the_place_does_not_tell_is_missing() {
        let nothing = Variables::default();
        for name in [
            "TM_FILENAME",
            "RELATIVE_FILEPATH",
            "WORKSPACE_NAME",
            "CLIPBOARD",
            "LINE_COMMENT",
            "BLOCK_COMMENT_START",
        ] {
            assert_eq!(nothing.resolve(name), None, "{name}");
        }
        // A file outside the folder has no relative path.
        let outside = Variables {
            file: Some(PathBuf::from("/elsewhere/a.rs")),
            workspace: Some(PathBuf::from("/work/app")),
            ..Variables::default()
        };
        assert_eq!(outside.resolve("RELATIVE_FILEPATH"), None);
        assert_eq!(nothing.resolve("NOT_A_VARIABLE"), None);
    }

    #[test]
    fn the_known_names_are_the_ones_that_resolve() {
        assert!(is_known("TM_FILENAME") && is_known("UUID"));
        assert!(!is_known("tm_filename") && !is_known("FOO"));
        for name in KNOWN {
            // Every known name is handled, whatever its value is here.
            let resolved = variables().resolve(name);
            assert!(resolved.is_some(), "{name}");
        }
    }
}
