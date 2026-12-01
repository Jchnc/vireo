//! A suggestion of text to write at the cursor, shown faint, which Tab accepts and Escape
//! dismisses.
//!
//! Its first line stands after the cursor and the lines after it are block rows below the line
//! of the cursor, so the whole of it can be read before it is written. The view only draws and
//! writes it. Where it comes from belongs to the window around it, which asks once typing pauses
//! and answers with [`EditorView::set_inline_suggestion`]. A suggestion is for the text as it
//! was: any edit or move of the cursor takes it away.

use vireo_ui::gpui::{Context, Window};

use crate::blocks::{Block, BlockRow, BlockSegment, BlockSide, BlockTone, Owner};
use crate::geometry::expand_tabs_from;
use crate::view::EditorView;

/// The most rows of a suggestion shown below the cursor, the last of which says how many more
/// there are when the suggestion is longer.
const MAX_ROWS: usize = 12;

/// The rows of `text` after its first line, which stands after the cursor: one for each line,
/// with its tabs widened, and a last one that counts the lines left out.
fn rows_below(text: &str, tab_width: usize) -> Vec<BlockRow> {
    let lines: Vec<&str> = text.trim_end().lines().skip(1).collect();
    let shown = if lines.len() > MAX_ROWS {
        MAX_ROWS - 1
    } else {
        lines.len()
    };
    let mut rows: Vec<BlockRow> = lines[..shown]
        .iter()
        .map(|line| BlockRow {
            segments: vec![BlockSegment::text(
                expand_tabs_from(line, tab_width, 0).0,
                BlockTone::Suggestion,
            )],
            indented: false,
        })
        .collect();
    if shown < lines.len() {
        let more = lines.len() - shown;
        let noun = if more == 1 { "line" } else { "lines" };
        rows.push(BlockRow {
            segments: vec![BlockSegment::text(
                format!("\u{2026} {more} more {noun}"),
                BlockTone::Faint,
            )],
            indented: false,
        });
    }
    rows
}

impl EditorView {
    /// Shows `text` after the cursor as what Tab would write, or takes the suggestion away with
    /// `None`. Nothing is shown with several cursors or a selection.
    pub fn set_inline_suggestion(&mut self, text: Option<String>, cx: &mut Context<Self>) {
        let selections = self.editor().selections();
        let single = selections.len() == 1 && selections.newest().is_empty();
        let head = selections.newest().head;
        let text = text.filter(|_| single);
        let (line, version) = {
            let buffer = self.editor.buffer();
            (buffer.offset_to_point(head).row, buffer.version())
        };
        let rows = text
            .as_deref()
            .map(|text| rows_below(text, self.editor().settings().tab_width))
            .unwrap_or_default();
        let mut changed = self.inlays.set_ghost(&self.editor.buffer(), head, text);
        let below = (!rows.is_empty()).then_some(Block {
            id: 0,
            line,
            side: BlockSide::Below,
            rows,
        });
        changed |= self.put_blocks(Owner::Ghost, version, below.into_iter().collect());
        if changed {
            cx.notify();
        }
    }

    /// Whether a suggestion is on show.
    #[must_use]
    pub fn has_inline_suggestion(&self) -> bool {
        self.inlays.ghost().is_some()
    }

    /// Takes the suggestion away, without telling the view to draw again: for what is about to
    /// change the text or the cursor.
    pub(crate) fn drop_suggestion(&mut self) {
        if self.inlays.ghost().is_some() {
            self.inlays.set_ghost(&self.editor.buffer(), 0, None);
            let version = self.editor.buffer().version();
            self.put_blocks(Owner::Ghost, version, Vec::new());
        }
    }

    /// Writes the suggestion at the cursor, as one undo step. Whether there was one.
    pub(crate) fn accept_suggestion(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let head = self.editor().selections().newest().head;
        let Some(text) = self
            .inlays
            .ghost()
            .filter(|(offset, _)| *offset == head)
            .map(|(_, text)| text.to_owned())
        else {
            return false;
        };
        self.insert_text(&text, window, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::edit_map::testing::numbered_lines;

    use super::*;

    fn texts(rows: &[BlockRow]) -> Vec<&str> {
        rows.iter()
            .map(|row| row.segments[0].text.as_ref())
            .collect()
    }

    #[test]
    fn the_lines_after_the_first_are_rows_below() {
        let rows = rows_below("one\n  two\n\tthree\n", 4);
        assert_eq!(texts(&rows), ["  two", "    three"]);
        assert_eq!(rows_below("one\n", 4), Vec::new());
        assert_eq!(rows_below("one", 4), Vec::new());
    }

    #[test]
    fn a_suggestion_that_starts_on_a_new_line_shows_all_its_lines_below() {
        let rows = rows_below("\n    body\n", 4);
        assert_eq!(texts(&rows), ["    body"]);
    }

    #[test]
    fn a_long_suggestion_is_cut_and_says_how_many_lines_are_left_out() {
        let text = numbered_lines(20);
        let rows = rows_below(&text, 4);
        assert_eq!(rows.len(), MAX_ROWS);
        assert_eq!(texts(&rows)[MAX_ROWS - 2], "line 11");
        assert_eq!(texts(&rows)[MAX_ROWS - 1], "\u{2026} 8 more lines");
        let one_over = numbered_lines(MAX_ROWS + 2);
        let rows = rows_below(&one_over, 4);
        assert_eq!(texts(&rows).last(), Some(&"\u{2026} 2 more lines"));
    }
}
