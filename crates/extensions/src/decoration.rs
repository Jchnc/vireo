//! Marks an extension draws in an editor.

use crate::snapshot::Position;

/// How loud a mark is; the theme decides the color.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tone {
    /// The accent color.
    #[default]
    Accent,
    /// Neutral information.
    Info,
    /// Something went right.
    Success,
    /// Something deserves a look.
    Warning,
    /// Something is wrong.
    Error,
    /// Secondary, low-contrast.
    Muted,
}

impl Tone {
    /// The tone a script names it by.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "accent" => Self::Accent,
            "info" => Self::Info,
            "success" => Self::Success,
            "warning" => Self::Warning,
            "error" => Self::Error,
            "muted" => Self::Muted,
            _ => return None,
        })
    }
}

/// Which side of its line a block of rows sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowsSide {
    /// Between the line above and this one.
    Above,
    /// Between this line and the one below.
    Below,
}

/// A piece of text in a row, which a click may turn into a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// What is written.
    pub text: String,
    /// Its color.
    pub tone: Tone,
    /// The command of the extension a click runs; none leaves the text as it is.
    pub command: Option<String>,
    /// What the command gets as `ctx.args`.
    pub args: Option<serde_json::Value>,
}

/// What a decoration draws.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecorationKind {
    /// Tints the whole line.
    Highlight,
    /// Text drawn after the end of the line.
    After(String),
    /// A Lucide icon, by its name, in the gutter.
    Icon(String),
    /// A line under the text from `start` to `end`.
    Underline,
    /// Rows of text between lines, which are no part of the document: each row is a list of
    /// pieces.
    Rows {
        /// Above the line or below it.
        side: RowsSide,
        /// The rows, top to bottom.
        rows: Vec<Vec<Piece>>,
    },
    /// A view of the extension between lines, drawn like the views it contributes.
    Widget {
        /// Above the line or below it.
        side: RowsSide,
        /// The id of the view, which its updates and events name.
        view: String,
        /// The rows it takes until it has been drawn; none leaves it to the interface.
        rows: usize,
    },
}

/// One mark in a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoration {
    /// What is drawn.
    pub kind: DecorationKind,
    /// The line, for line marks; the start of the range of an underline.
    pub start: Position,
    /// The end of the range of an underline; the same as `start` otherwise.
    pub end: Position,
    /// Its color.
    pub tone: Tone,
}
