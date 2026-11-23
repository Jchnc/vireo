//! Changes against the last commit: the hunks the gutter marks, moving between them and putting
//! one back.

use std::ops::Range;
use std::sync::Arc;

use vireo_editor_core::{Buffer, Edit, Point};
use vireo_ui::gpui::{Context, Div, InteractiveElement as _, Stateful, Window};

use crate::actions::{NextChange, PreviousChange, RevertHunk};
use crate::features::LineChangeKind;
use crate::view::EditorView;

/// A run of lines that differ from the last commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// How the lines differ.
    pub kind: LineChangeKind,
    /// The changed rows of the text, 0-based. Empty for removed lines, where `start` is the row
    /// that now follows them.
    pub rows: Range<u32>,
    /// The rows of the committed text the lines replace; empty for added lines.
    pub base_rows: Range<u32>,
}

/// What a view knows about its text compared to the last commit.
#[derive(Default)]
pub(crate) struct Changes {
    /// Buffer version the hunks were worked out for.
    version: u64,
    /// The committed text the hunks refer to.
    pub(crate) base: Arc<str>,
    pub(crate) hunks: Vec<Hunk>,
}

impl EditorView {
    /// Replaces the changes drawn in the gutter. `hunks` compare the text at buffer `version` with
    /// `base`, the committed text. Hunks of a version the text has left are still drawn, but no
    /// command acts on them until the next comparison arrives.
    pub fn set_diff(
        &mut self,
        version: u64,
        base: Arc<str>,
        hunks: Vec<Hunk>,
        cx: &mut Context<Self>,
    ) {
        let changes = &mut self.changes;
        let same = changes.hunks == hunks && Arc::ptr_eq(&changes.base, &base);
        changes.version = version;
        if !same {
            changes.base = base;
            changes.hunks = hunks;
            cx.notify();
        }
    }

    /// The hunks, when they describe the text as it is now.
    pub(crate) fn current_hunks(&self) -> Option<&[Hunk]> {
        (self.changes.version == self.editor().buffer().version())
            .then_some(self.changes.hunks.as_slice())
    }

    /// The row of the newest cursor.
    fn cursor_row(&self) -> u32 {
        let head = self.editor().selections().newest().head;
        u32::try_from(self.editor().buffer().offset_to_point(head).row).unwrap_or(u32::MAX)
    }

    /// Moves the cursor to the start of the next or previous hunk, wrapping around the file.
    fn go_to_change(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.cursor_row();
        let Some(index) = self
            .current_hunks()
            .and_then(|hunks| step(hunks, row, forward))
        else {
            return;
        };
        self.reveal_hunk(index, window, cx);
    }

    /// Puts the cursor on the first line of hunk `index`.
    pub(crate) fn reveal_hunk(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hunk) = self.changes.hunks.get(index) else {
            return;
        };
        let row = hunk.rows.start as usize;
        let buffer = self.editor().buffer();
        let offset = buffer.point_to_offset(Point { row, column: 0 });
        self.select_range(offset..offset, window, cx);
    }

    /// Puts the lines of the hunk at the cursor back to what was committed, as one undo step. The
    /// file on disk is left alone.
    fn revert_hunk(&mut self, _: &RevertHunk, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.cursor_row();
        let Some(hunk) = self
            .current_hunks()
            .and_then(|hunks| hunk_at(hunks, row))
            .cloned()
        else {
            return;
        };
        self.revert(&hunk, window, cx);
    }

    /// Puts the lines of `hunk` back to what was committed.
    pub(crate) fn revert(&mut self, hunk: &Hunk, window: &mut Window, cx: &mut Context<Self>) {
        let edit = revert_edit(self.editor().buffer(), &self.changes.base, hunk);
        self.dismiss_popups(cx);
        self.apply(window, cx, |editor| editor.apply_edits(vec![edit]));
    }
}

/// Registers the commands that move between changes and revert them.
pub(crate) fn change_keys(root: Stateful<Div>, cx: &mut Context<EditorView>) -> Stateful<Div> {
    root.on_action(cx.listener(|this, _: &NextChange, window, cx| {
        this.go_to_change(true, window, cx);
    }))
    .on_action(cx.listener(|this, _: &PreviousChange, window, cx| {
        this.go_to_change(false, window, cx);
    }))
    .on_action(cx.listener(EditorView::revert_hunk))
}

/// The hunk that holds `row`; a removal belongs to the row that follows it.
pub(crate) fn hunk_at(hunks: &[Hunk], row: u32) -> Option<&Hunk> {
    hunks
        .iter()
        .find(|hunk| hunk.rows.contains(&row) || (hunk.rows.is_empty() && hunk.rows.start == row))
}

/// The hunk the next or previous change command goes to from `row`: the first one that starts
/// below it, or the last one that starts above it, wrapping around the ends.
fn step(hunks: &[Hunk], row: u32, forward: bool) -> Option<usize> {
    if forward {
        hunks
            .iter()
            .position(|hunk| hunk.rows.start > row)
            .or_else(|| (!hunks.is_empty()).then_some(0))
    } else {
        hunks
            .iter()
            .rposition(|hunk| hunk.rows.start < row)
            .or_else(|| hunks.len().checked_sub(1))
    }
}

/// The edit that turns the lines of `hunk` in `buffer` back into the lines of `base` they
/// replaced.
fn revert_edit(buffer: &Buffer, base: &str, hunk: &Hunk) -> Edit {
    let line_start = |row: u32| {
        let row = row as usize;
        if row < buffer.line_count() {
            buffer.rope().line_to_byte(row)
        } else {
            buffer.len()
        }
    };
    let skip = hunk.base_rows.start as usize;
    let count = hunk.base_rows.len();
    Edit {
        range: line_start(hunk.rows.start)..line_start(hunk.rows.end),
        text: base.split_inclusive('\n').skip(skip).take(count).collect(),
    }
}

#[cfg(test)]
mod tests {
    use LineChangeKind::{Added, Deleted, Modified};

    use super::*;

    fn hunk(kind: LineChangeKind, rows: Range<u32>, base_rows: Range<u32>) -> Hunk {
        Hunk {
            kind,
            rows,
            base_rows,
        }
    }

    fn reverted(base: &str, current: &str, hunk: &Hunk) -> String {
        let mut buffer = Buffer::new(current);
        let edit = revert_edit(&buffer, base, hunk);
        buffer.edit([edit]).expect("valid edit");
        buffer.rope().to_string()
    }

    #[test]
    fn reverting_puts_the_committed_lines_back() {
        let base = "a\nb\nc\nd\n";
        // Modified, grown, removed and added hunks of the same text.
        assert_eq!(
            reverted(base, "a\nX\nc\nd\n", &hunk(Modified, 1..2, 1..2)),
            base
        );
        assert_eq!(
            reverted(base, "a\nX\nY\nc\nd\n", &hunk(Modified, 1..3, 1..2)),
            base
        );
        assert_eq!(
            reverted(base, "a\nc\nd\n", &hunk(Deleted, 1..1, 1..2)),
            base
        );
        assert_eq!(
            reverted(base, "a\nb\nnew\nc\nd\n", &hunk(Added, 2..3, 2..2)),
            base
        );
    }

    #[test]
    fn reverting_works_at_both_ends_of_the_text() {
        let base = "a\nb\n";
        assert_eq!(reverted(base, "a\nb\nc\n", &hunk(Added, 2..3, 2..2)), base);
        assert_eq!(
            reverted(base, "new\na\nb\n", &hunk(Added, 0..1, 0..0)),
            base
        );
        assert_eq!(reverted(base, "a\n", &hunk(Deleted, 1..1, 1..2)), base);
        assert_eq!(reverted(base, "", &hunk(Deleted, 0..0, 0..2)), base);
        // A last line without a newline is restored as it was.
        assert_eq!(
            reverted("a\nb", "a\nb\n", &hunk(Modified, 1..2, 1..2)),
            "a\nb"
        );
    }

    #[test]
    fn other_hunks_are_left_alone() {
        let base = "a\nb\nc\nd\ne\n";
        let current = "A\nb\nc\nd\nE\n";
        let first = hunk(Modified, 0..1, 0..1);
        assert_eq!(reverted(base, current, &first), "a\nb\nc\nd\nE\n");
    }

    #[test]
    fn the_hunk_at_a_row_includes_a_removal_above_it() {
        let hunks = [hunk(Modified, 1..3, 1..2), hunk(Deleted, 6..6, 5..7)];
        assert_eq!(hunk_at(&hunks, 0), None);
        assert_eq!(hunk_at(&hunks, 2), Some(&hunks[0]));
        assert_eq!(hunk_at(&hunks, 3), None);
        assert_eq!(hunk_at(&hunks, 6), Some(&hunks[1]));
    }

    #[test]
    fn stepping_wraps_around_the_ends() {
        let hunks = [
            hunk(Added, 2..4, 2..2),
            hunk(Modified, 10..11, 8..9),
            hunk(Deleted, 20..20, 17..19),
        ];
        assert_eq!(step(&hunks, 0, true), Some(0));
        assert_eq!(step(&hunks, 2, true), Some(1));
        assert_eq!(step(&hunks, 3, true), Some(1));
        assert_eq!(step(&hunks, 20, true), Some(0));
        assert_eq!(step(&hunks, 25, true), Some(0));

        assert_eq!(step(&hunks, 25, false), Some(2));
        assert_eq!(step(&hunks, 20, false), Some(1));
        assert_eq!(step(&hunks, 3, false), Some(0));
        assert_eq!(step(&hunks, 2, false), Some(2));
        assert_eq!(step(&hunks, 0, false), Some(2));
        assert_eq!(step(&[], 0, true), None);
        assert_eq!(step(&[], 0, false), None);
    }
}
