//! Column (box) selection geometry: the rectangle of display cells between
//! two corners, turned into one selection per line.

use ropey::Rope;

use crate::movement::{display_column, line_end, offset_at_display_column};
use crate::selection::Selection;

/// A cell of the text grid: a line and a display column.
///
/// The column is measured like the cursor's goal column: tabs advance to the
/// next tab stop and wide characters take two cells. It may lie past the end
/// of the line, which is what lets a box reach beyond short lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoxCorner {
    /// 0-based line.
    pub row: usize,
    /// 0-based display column.
    pub column: usize,
}

impl BoxCorner {
    /// The corner at byte `offset` of the text.
    pub fn at(rope: &Rope, offset: usize, tab_width: usize) -> Self {
        Self {
            row: rope.byte_to_line(offset),
            column: display_column(rope, offset, tab_width),
        }
    }
}

/// A rectangle of cells, from the corner where it was started to the one that
/// follows the pointer or the arrow keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnBox {
    /// The fixed corner.
    pub anchor: BoxCorner,
    /// The moving corner; its line holds the newest selection.
    pub head: BoxCorner,
}

impl ColumnBox {
    /// One selection per line the box crosses, with the newest last.
    ///
    /// Each selection covers the characters between the box's columns, with
    /// the head on the side of the moving corner. A character that straddles
    /// the left edge is included and one that straddles the right edge is
    /// not, so the selection never cuts a tab or a wide character in two.
    ///
    /// On a line that ends inside the box the selection runs to the line end.
    /// A line that ends before the box is skipped, except when the box is a
    /// single column wide: then it keeps a cursor at its end, which is what
    /// lets Alt+Shift+Click and the arrow keys line cursors up along a ragged
    /// edge. The result is never empty.
    pub fn selections(&self, rope: &Rope, tab_width: usize) -> Vec<Selection> {
        let end = rope.len_lines() - 1;
        let first = self.anchor.row.min(self.head.row).min(end);
        let last = self.anchor.row.max(self.head.row).min(end);
        let (left, right) = (
            self.anchor.column.min(self.head.column),
            self.anchor.column.max(self.head.column),
        );
        let reversed = self.head.column < self.anchor.column;
        let goal = Some(self.head.column);
        let mut items: Vec<(usize, Selection)> = (first..=last)
            .filter_map(|row| {
                let width = display_column(rope, line_end(rope, rope.line_to_byte(row)), tab_width);
                if left > width && left != right {
                    return None;
                }
                let start = offset_at_display_column(rope, row, left, tab_width);
                let end = offset_at_display_column(rope, row, right, tab_width);
                let (anchor, head) = if reversed { (end, start) } else { (start, end) };
                Some((row, Selection { anchor, head, goal }))
            })
            .collect();
        if items.is_empty() {
            let row = self.head.row.min(end);
            let offset = offset_at_display_column(rope, row, self.head.column, tab_width);
            return vec![Selection::cursor(offset)];
        }
        // The newest is the line nearest the moving corner.
        let newest = if self.head.row >= self.anchor.row {
            items.len() - 1
        } else {
            0
        };
        let (_, newest) = items.remove(newest);
        let mut selections: Vec<Selection> = items.into_iter().map(|(_, s)| s).collect();
        selections.push(newest);
        selections
    }

    /// The box with its moving corner shifted by `rows` and `columns`, kept
    /// inside the text.
    #[must_use]
    pub fn moved(&self, rope: &Rope, rows: isize, columns: isize) -> Self {
        let last = rope.len_lines() - 1;
        Self {
            anchor: self.anchor,
            head: BoxCorner {
                row: self.head.row.saturating_add_signed(rows).min(last),
                column: self.head.column.saturating_add_signed(columns),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corner(row: usize, column: usize) -> BoxCorner {
        BoxCorner { row, column }
    }

    /// The selected text of every selection, newest last.
    fn texts(text: &str, anchor: BoxCorner, head: BoxCorner, tab_width: usize) -> Vec<String> {
        let rope = Rope::from_str(text);
        ColumnBox { anchor, head }
            .selections(&rope, tab_width)
            .iter()
            .map(|s| rope.byte_slice(s.range()).to_string())
            .collect()
    }

    #[test]
    fn box_covers_the_same_columns_on_every_line() {
        let got = texts("abcdef\nghijkl\nmnopqr", corner(0, 1), corner(2, 4), 4);
        assert_eq!(got, ["bcd", "hij", "nop"]);
    }

    #[test]
    fn corners_may_be_given_in_any_order() {
        let up_left = texts("abcdef\nghijkl\nmnopqr", corner(2, 4), corner(0, 1), 4);
        assert_eq!(up_left, ["hij", "nop", "bcd"]);
        let rope = Rope::from_str("abcdef\nghijkl");
        let selections = ColumnBox {
            anchor: corner(1, 4),
            head: corner(0, 1),
        }
        .selections(&rope, 4);
        // The head sits on the left edge, and the newest is on the head's line.
        assert!(selections.iter().all(Selection::is_reversed));
        assert_eq!(selections.last().map(|s| s.head), Some(1));
    }

    #[test]
    fn lines_ending_inside_the_box_are_cut_at_their_end() {
        let got = texts("abcdef\nab\nabcdef", corner(0, 1), corner(2, 5), 4);
        assert_eq!(got, ["bcde", "b", "bcde"]);
    }

    #[test]
    fn lines_ending_before_the_box_are_skipped() {
        let got = texts("abcdef\nab\nabcdef", corner(0, 3), corner(2, 5), 4);
        assert_eq!(got, ["de", "de"]);
    }

    #[test]
    fn a_line_ending_exactly_at_the_box_gets_a_cursor() {
        let got = texts("abcdef\nabc\nabcdef", corner(0, 3), corner(2, 5), 4);
        assert_eq!(got, ["de", "", "de"]);
    }

    #[test]
    fn a_single_column_box_keeps_cursors_on_short_lines() {
        let rope = Rope::from_str("abcdef\nab\n\nabcdef");
        let selections = ColumnBox {
            anchor: corner(0, 4),
            head: corner(3, 4),
        }
        .selections(&rope, 4);
        let offsets: Vec<usize> = selections.iter().map(|s| s.head).collect();
        // Line ends of the short lines, and column four of the long ones.
        assert_eq!(offsets, [4, 9, 10, 15]);
        assert!(selections.iter().all(Selection::is_empty));
    }

    #[test]
    fn columns_are_measured_in_display_cells_not_characters() {
        // The tab covers columns 0 to 4, so `bc` lines up with the spaces.
        let got = texts("\tbc\n    bc", corner(0, 4), corner(1, 6), 4);
        assert_eq!(got, ["bc", "bc"]);
    }

    #[test]
    fn a_tab_on_the_left_edge_is_included_and_one_on_the_right_edge_is_not() {
        // Columns 2 to 5 start inside the tab and end after the `a`.
        let got = texts("\tab\n123456", corner(0, 2), corner(1, 5), 4);
        assert_eq!(got, ["\ta", "345"]);
        // Columns 0 to 2 end inside the tab, which therefore stays out.
        let got = texts("\tab\n123456", corner(0, 0), corner(1, 2), 4);
        assert_eq!(got, ["", "12"]);
    }

    #[test]
    fn wide_characters_take_two_cells() {
        // "日本" fills columns 0 to 4; the box from 2 to 5 is the second
        // character and the `a`.
        let got = texts("日本a\nabcde", corner(0, 2), corner(1, 5), 4);
        assert_eq!(got, ["本a", "cde"]);
        // A wide character cut by the right edge stays out.
        let got = texts("日本a\nabcde", corner(0, 0), corner(1, 3), 4);
        assert_eq!(got, ["日", "abc"]);
    }

    #[test]
    fn a_box_past_every_line_still_yields_a_cursor() {
        let rope = Rope::from_str("ab\ncd");
        let selections = ColumnBox {
            anchor: corner(0, 5),
            head: corner(1, 9),
        }
        .selections(&rope, 4);
        assert_eq!(selections, [Selection::cursor(5)]);
    }

    #[test]
    fn moving_the_head_stays_inside_the_text() {
        let rope = Rope::from_str("ab\ncd\nef");
        let start = ColumnBox {
            anchor: corner(1, 1),
            head: corner(1, 1),
        };
        assert_eq!(start.moved(&rope, 5, 0).head, corner(2, 1));
        assert_eq!(start.moved(&rope, -5, 0).head, corner(0, 1));
        assert_eq!(start.moved(&rope, 0, -9).head, corner(1, 0));
        assert_eq!(start.moved(&rope, 0, 3).head, corner(1, 4));
        assert_eq!(start.moved(&rope, 1, 1).anchor, corner(1, 1));
    }

    #[test]
    fn corner_measures_tabs() {
        let rope = Rope::from_str("a\tb");
        assert_eq!(BoxCorner::at(&rope, 2, 4), corner(0, 4));
    }
}
