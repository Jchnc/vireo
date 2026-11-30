//! Marks from outside the editor that decorate lines: a tint behind a line,
//! text after it, an icon in the gutter, or a line under some words.
//!
//! The view only draws. Each owner (an extension) hands it a sorted set of
//! marks and may replace or clear it at any time. Marks follow the text as it
//! is edited, so they stay on their lines until their owner sets them again.

use std::sync::Arc;

use vireo_ui::gpui::{Context, SharedString};

use crate::rows::Visible;
use crate::runs::map_line;
use crate::view::EditorView;

/// How loud a mark is; the theme gives the color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdornmentTone {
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
    /// Secondary, low contrast.
    Muted,
}

/// What a mark draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdornmentKind {
    /// Tints the whole line.
    Band,
    /// Text after the end of the line.
    After(SharedString),
    /// An icon, by its path, in the gutter.
    Icon(SharedString),
    /// A wavy line under the characters from `column` to `end_column` of the line.
    Underline {
        /// Character after the last one underlined, counted from the line's start.
        end_column: usize,
    },
}

/// One mark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adornment {
    /// The line, from zero.
    pub line: usize,
    /// The first character of an underline, counted from the line's start; 0 for the other kinds.
    pub column: usize,
    /// What it draws.
    pub kind: AdornmentKind,
    /// Its color.
    pub tone: AdornmentTone,
}

/// The marks of one owner, as they were when set.
struct Set {
    owner: SharedString,
    marks: Arc<[Adornment]>,
    /// The version of the text the lines are of.
    version: u64,
}

/// What the view keeps about adornments.
#[derive(Default)]
pub(crate) struct Adorned {
    sets: Vec<Set>,
}

impl EditorView {
    /// Shows `marks`, sorted by line, for `owner` in place of what it showed.
    pub fn set_adornments(
        &mut self,
        owner: SharedString,
        marks: Arc<[Adornment]>,
        cx: &mut Context<Self>,
    ) {
        let version = self.editor.buffer().version();
        self.tell_peers(cx, {
            let (owner, marks) = (owner.clone(), Arc::clone(&marks));
            move |peer, cx| {
                peer.put_adornments(owner.clone(), Arc::clone(&marks), version);
                cx.notify();
            }
        });
        self.put_adornments(owner, marks, version);
        cx.notify();
    }

    fn put_adornments(&mut self, owner: SharedString, marks: Arc<[Adornment]>, version: u64) {
        self.adorned.sets.retain(|set| set.owner != owner);
        if !marks.is_empty() {
            self.adorned.sets.push(Set {
                owner,
                marks,
                version,
            });
        }
    }

    /// Takes away every mark of `owner`.
    pub fn clear_adornments(&mut self, owner: &SharedString, cx: &mut Context<Self>) {
        self.set_adornments(owner.clone(), Arc::from([]), cx);
    }

    /// The marks on the lines `rows` shows, on the lines they are on now.
    pub(crate) fn visible_adornments(&self, rows: &Visible) -> Vec<Adornment> {
        let Some((first, last)) = rows.bounds() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for set in &self.adorned.sets {
            let changes = self
                .editor
                .buffer()
                .changes_since(set.version)
                .unwrap_or_default();
            // Sorted by line, so with the text as it was only the marks of
            // the lines in view need a look.
            let marks = if changes.is_empty() {
                let start = set.marks.partition_point(|mark| mark.line < first);
                let end = set.marks.partition_point(|mark| mark.line <= last);
                &set.marks[start..end]
            } else {
                &set.marks[..]
            };
            for mark in marks {
                let Some(line) = map_line(mark.line, &changes) else {
                    continue;
                };
                if rows.contains(line) {
                    out.push(Adornment {
                        line,
                        ..mark.clone()
                    });
                }
            }
        }
        out
    }

    /// Whether any mark is shown.
    pub(crate) fn has_adornments(&self) -> bool {
        !self.adorned.sets.is_empty()
    }
}
