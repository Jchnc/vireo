use std::ops::Range;

use alacritty_terminal::grid::Row;
use alacritty_terminal::index::Column;
use alacritty_terminal::term::cell::{Cell, Flags};

use crate::snapshot::to_u16;

/// One grid line as text, remembering which cells each character sits on.
///
/// Search and link detection work on the text; the cells tell where to draw
/// the result. Wide characters cover two cells and combining marks none of
/// their own, so the two do not line up one to one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CellLine {
    text: String,
    /// The cells of each `char`; `None` while character `n` is on cell `n`.
    cells: Option<Vec<Range<u16>>>,
}

impl CellLine {
    /// A line of text that takes one cell per character.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            cells: None,
        }
    }

    /// The text, without the blank cells at the end of the line.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The cells covered by the bytes of `range`, which must start and end on
    /// character boundaries.
    pub fn cells_of(&self, range: Range<usize>) -> Range<u16> {
        let first = self.text[..range.start].chars().count();
        let count = self.text[range].chars().count();
        match &self.cells {
            None => to_u16(first)..to_u16(first + count),
            Some(cells) => {
                let last = (first + count).saturating_sub(1).max(first);
                match (cells.get(first), cells.get(last)) {
                    (Some(start), Some(end)) => start.start..end.end,
                    _ => to_u16(first)..to_u16(first + count),
                }
            }
        }
    }

    /// The byte offset of the character drawn on `column`.
    pub fn byte_at(&self, column: u16) -> Option<usize> {
        let index = match &self.cells {
            None => usize::from(column),
            Some(cells) => cells.iter().position(|cells| cells.contains(&column))?,
        };
        self.text.char_indices().nth(index).map(|(byte, _)| byte)
    }

    /// Reads a grid row; hidden text reads as blanks, as it is drawn.
    pub(crate) fn from_row(row: &Row<Cell>, columns: usize) -> Self {
        let mut line = Self::default();
        // Characters pushed so far.
        let mut count = 0;
        for index in 0..columns {
            let cell = &row[Column(index)];
            // The right half of a wide character, and the blank that pads a
            // line when one wrapped, belong to the character itself.
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            let first = to_u16(index);
            let hidden = cell.flags.contains(Flags::HIDDEN);
            let marks = cell.zerowidth().filter(|_| !hidden).unwrap_or_default();
            let base = if hidden { ' ' } else { cell.c };
            for c in std::iter::once(base).chain(marks.iter().copied()) {
                line.push(c, first..first + width, count);
                count += 1;
            }
        }
        line.trim_end();
        line
    }

    /// Appends character number `index`.
    fn push(&mut self, c: char, cells: Range<u16>, index: usize) {
        let regular = usize::from(cells.start) == index && cells.end == cells.start + 1;
        if self.cells.is_none() && !regular {
            // The first character off its own cell: spell out the ones before.
            self.cells = Some((0..to_u16(index)).map(|n| n..n + 1).collect());
        }
        if let Some(all) = self.cells.as_mut() {
            all.push(cells);
        }
        self.text.push(c);
    }

    fn trim_end(&mut self) {
        let kept = self.text.trim_end_matches(' ').len();
        if let Some(cells) = self.cells.as_mut() {
            cells.truncate(self.text[..kept].chars().count());
        }
        self.text.truncate(kept);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Terminal;

    fn line_of(input: &str, columns: u16) -> CellLine {
        let terminal = Terminal::headless(columns, 3);
        terminal.feed(input.as_bytes());
        terminal.cell_lines().remove(0)
    }

    #[test]
    fn plain_lines_map_characters_to_their_own_cells() {
        let line = CellLine::new("a\u{e9}c");

        // The accented letter takes two bytes but one cell.
        assert_eq!(line.cells_of(1..3), 1..2);
        assert_eq!(line.cells_of(0..4), 0..3);
        assert_eq!(line.byte_at(2), Some(3));
        assert_eq!(line.byte_at(3), None);
    }

    #[test]
    fn rows_drop_the_blank_end_and_hidden_text() {
        let line = line_of("ab  \x1b[8msecret\x1b[0m!", 20);

        assert_eq!(line.text(), "ab        !");
        assert_eq!(line_of("", 20).text(), "");
    }

    #[test]
    fn wide_characters_cover_two_cells() {
        let line = line_of("a\u{4f60}b", 20);

        assert_eq!(line.text(), "a\u{4f60}b");
        assert_eq!(line.cells_of(0..1), 0..1);
        assert_eq!(line.cells_of(1..4), 1..3);
        assert_eq!(line.cells_of(4..5), 3..4);
        assert_eq!(line.byte_at(1), Some(1));
        assert_eq!(line.byte_at(2), Some(1));
        assert_eq!(line.byte_at(3), Some(4));
    }

    #[test]
    fn combining_marks_share_their_base_cell() {
        let line = line_of("e\u{301}x", 20);

        assert_eq!(line.text(), "e\u{301}x");
        assert_eq!(line.cells_of(0..3), 0..1);
        assert_eq!(line.cells_of(3..4), 1..2);
        assert_eq!(line.byte_at(1), Some(3));
    }
}
