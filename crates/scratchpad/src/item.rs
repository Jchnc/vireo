//! What an item is and where it is kept.

use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

/// The name of the folder of a scope, inside the configuration folder or a project's `.vireo`.
pub(crate) const FOLDER: &str = "scratchpad";

/// Who an item belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// The user's: every window sees it, whatever folder it has open.
    Global,
    /// The open project's, kept in the project.
    Project,
}

impl Scope {
    /// How the scope is named in the interface.
    pub fn label(self) -> &'static str {
        match self {
            Self::Global => "Everywhere",
            Self::Project => "This project",
        }
    }
}

/// What an item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A Markdown note.
    Note,
    /// A checklist.
    Todo,
    /// A drawing.
    Drawing,
    /// A line or two jotted down, a Markdown file like a note.
    Idea,
}

impl Kind {
    /// Every kind, in the order the interface offers them.
    pub const ALL: [Self; 4] = [Self::Note, Self::Todo, Self::Drawing, Self::Idea];

    /// The folder of the kind in a scope's folder.
    pub fn dir(self) -> &'static str {
        match self {
            Self::Note => "notes",
            Self::Todo => "todos",
            Self::Drawing => "drawings",
            Self::Idea => "ideas",
        }
    }

    /// The extension of the files of the kind, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Note | Self::Idea => "md",
            Self::Todo | Self::Drawing => "json",
        }
    }

    /// Whether the kind's files are Markdown, which the editor opens.
    pub fn is_text(self) -> bool {
        matches!(self, Self::Note | Self::Idea)
    }

    /// What an item of the kind is called in the interface.
    pub fn label(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Todo => "Todo list",
            Self::Drawing => "Drawing",
            Self::Idea => "Idea",
        }
    }

    /// The name given to an item of the kind that has no title yet.
    pub(crate) fn untitled(self) -> &'static str {
        match self {
            Self::Note => "untitled",
            Self::Todo => "todo-list",
            Self::Drawing => "drawing",
            Self::Idea => "idea",
        }
    }
}

/// One item: where it lives, what it is and the name of its file.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ItemRef {
    /// Whose it is.
    pub scope: Scope,
    /// What it is.
    pub kind: Kind,
    /// The name of its file, inside the folder of its kind.
    pub file: String,
}

impl ItemRef {
    /// The name the scope's index keeps its data under.
    pub fn key(&self) -> String {
        format!("{}/{}", self.kind.dir(), self.file)
    }
}

/// `text` as a file name: lowercase letters and digits, with single hyphens between words,
/// at most 40 characters, and never one that Windows keeps for a device.
pub fn slug(text: &str, kind: Kind) -> String {
    const LONGEST: usize = 40;
    const DEVICES: [&str; 8] = ["con", "prn", "aux", "nul", "com1", "com2", "lpt1", "lpt2"];
    let mut out = String::new();
    let mut pending = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending && !out.is_empty() {
                out.push('-');
            }
            pending = false;
            out.push(ch.to_ascii_lowercase());
        } else {
            pending = true;
        }
        if out.len() >= LONGEST {
            break;
        }
    }
    if out.is_empty() {
        kind.untitled().clone_into(&mut out);
    }
    if DEVICES.contains(&out.as_str()) {
        out.push_str("-item");
    }
    out
}

/// Whether `path` is a note or idea of the scratchpad, in the user's folder `global` or in a
/// project's: the files the editor keeps saved without being asked.
pub fn is_note_path(path: &Path, global: &Path) -> bool {
    if path.extension().is_none_or(|ext| ext != "md") {
        return false;
    }
    if path.starts_with(global) {
        return true;
    }
    let parts: Vec<_> = path
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    parts
        .windows(2)
        .any(|pair| pair[0] == ".vireo" && pair[1] == FOLDER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_becomes_a_file_name() {
        assert_eq!(slug("Fix the parser!", Kind::Note), "fix-the-parser");
        assert_eq!(slug("  --  ", Kind::Todo), "todo-list");
        assert_eq!(slug("Über café", Kind::Note), "ber-caf");
    }

    #[test]
    fn a_long_title_is_cut_and_a_device_name_avoided() {
        assert!(slug(&"word ".repeat(30), Kind::Note).len() <= 41);
        assert_eq!(slug("NUL", Kind::Note), "nul-item");
    }

    #[test]
    fn only_markdown_of_the_scratchpad_counts_as_a_note() {
        let global = Path::new("/config/scratchpad");
        assert!(is_note_path(
            Path::new("/config/scratchpad/notes/a.md"),
            global
        ));
        assert!(is_note_path(
            Path::new("/proj/.vireo/scratchpad/ideas/b.md"),
            global
        ));
        assert!(!is_note_path(Path::new("/proj/readme.md"), global));
        assert!(!is_note_path(
            Path::new("/config/scratchpad/todos/a.json"),
            global
        ));
    }
}
