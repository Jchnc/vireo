//! Reading what a program printed, line by line, as it scrolls by.
//!
//! The screen and the history hold the text already stripped of escape
//! sequences, so a reader only has to remember how far it got. Rows are
//! counted from the oldest line of the history, as in
//! [`SearchMatch::row`](crate::SearchMatch::row).

use alacritty_terminal::grid::{Dimensions as _, Grid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::{Cell, Flags};

/// Rows of the end of what was read that are remembered, to find the place
/// again after the rows above it moved.
const ANCHOR_ROWS: usize = 3;

/// How far a reader has got through a terminal's output.
#[derive(Debug, Clone, Default)]
pub struct OutputReader {
    /// Rows already read.
    consumed: usize,
    /// The text of the last rows read.
    tail: Vec<String>,
}

/// Lines taken from a terminal by [`Terminal::read_output`](crate::Terminal::read_output).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// Whole lines, each once; a line the terminal wrapped is joined again.
    pub lines: Vec<String>,
    /// Whether finished lines are still waiting, beyond the limit asked for.
    pub more: bool,
    /// Set when the reader lost its place, because the terminal was cleared
    /// or resized or dropped history, and went back to the first line: lines
    /// seen before come again.
    pub restarted: bool,
}

/// The rows of a grid, whose lines are numbered from the history on.
struct Rows<'a> {
    grid: &'a Grid<Cell>,
    history: usize,
}

impl Rows<'_> {
    fn line(&self, row: usize) -> Line {
        let row = i32::try_from(row).unwrap_or(i32::MAX);
        Line(row - i32::try_from(self.history).unwrap_or(i32::MAX))
    }

    /// Whether the row goes on in the next one.
    fn wrapped(&self, row: usize) -> bool {
        let last = Column(self.grid.columns().saturating_sub(1));
        self.grid[self.line(row)][last]
            .flags
            .contains(Flags::WRAPLINE)
    }

    /// The text of a row; a wrapped one keeps its blanks at the end.
    fn text(&self, row: usize) -> String {
        let cells = &self.grid[self.line(row)];
        let mut text = String::new();
        for index in 0..self.grid.columns() {
            let cell = &cells[Column(index)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            text.push(if cell.flags.contains(Flags::HIDDEN) {
                ' '
            } else {
                cell.c
            });
        }
        if !self.wrapped(row) {
            text.truncate(text.trim_end_matches(' ').len());
        }
        text
    }

    /// The first row of the line `row` belongs to.
    fn line_start(&self, mut row: usize) -> usize {
        while row > 0 && self.wrapped(row - 1) {
            row -= 1;
        }
        row
    }

    /// One past the last row with text on it.
    fn used(&self, total: usize) -> usize {
        (0..total)
            .rev()
            .find(|&row| !self.text(row).is_empty())
            .map_or(0, |row| row + 1)
    }

    /// The text of the rows before `end`, at most [`ANCHOR_ROWS`] of them.
    fn tail(&self, end: usize) -> Vec<String> {
        (end.saturating_sub(ANCHOR_ROWS)..end)
            .map(|row| self.text(row))
            .collect()
    }

    /// Whether `tail` is what the rows before `end` say.
    fn ends_with(&self, end: usize, tail: &[String]) -> bool {
        end >= tail.len()
            && tail
                .iter()
                .enumerate()
                .all(|(index, text)| self.text(end - tail.len() + index) == *text)
    }
}

impl OutputReader {
    /// Puts the reader back where it was, or where the rows it read went
    /// when the history dropped its oldest lines. `false` when it could not
    /// be found and the reader starts again from the top.
    fn find_place(&mut self, rows: &Rows, total: usize) -> bool {
        if self.tail.is_empty()
            || (self.consumed <= total && rows.ends_with(self.consumed, &self.tail))
        {
            self.consumed = self.consumed.min(total);
            return true;
        }
        let moved = (self.tail.len()..=self.consumed.min(total))
            .rev()
            .find(|&end| rows.ends_with(end, &self.tail));
        if let Some(end) = moved {
            self.consumed = end;
            true
        } else {
            *self = Self::default();
            false
        }
    }
}

/// A reader that starts after what a terminal shows now.
pub(crate) fn reader_at_end<T>(term: &Term<T>) -> OutputReader {
    let grid = term.grid();
    let rows = Rows {
        grid,
        history: grid.history_size(),
    };
    let consumed = rows.line_start(cursor_row(&rows));
    OutputReader {
        consumed,
        tail: rows.tail(consumed),
    }
}

fn cursor_row(rows: &Rows) -> usize {
    rows.history + usize::try_from(rows.grid.cursor.point.line.0).unwrap_or(0)
}

/// Takes the lines `reader` has not seen. Those above the line the cursor
/// is on are final; the cursor's own line waits until it is `finished`.
/// Reads at most `limit` rows, then reports [`Output::more`].
pub(crate) fn read<T>(
    term: &Term<T>,
    reader: &mut OutputReader,
    limit: usize,
    finished: bool,
) -> Output {
    let grid = term.grid();
    let history = grid.history_size();
    let total = history + grid.screen_lines();
    let rows = Rows { grid, history };
    let restarted = !reader.find_place(&rows, total);
    let end = if finished {
        rows.used(total)
    } else {
        rows.line_start(cursor_row(&rows))
    };

    let mut lines = Vec::new();
    let mut line = String::new();
    let mut continued = false;
    let mut row = reader.consumed;
    let mut more = false;
    while row < end {
        if row - reader.consumed >= limit && !continued {
            more = true;
            break;
        }
        line.push_str(&rows.text(row));
        continued = rows.wrapped(row);
        if !continued {
            lines.push(std::mem::take(&mut line));
        }
        row += 1;
    }
    if continued {
        lines.push(line);
    }
    if row > reader.consumed {
        reader.consumed = row;
        reader.tail = rows.tail(row);
    }
    Output {
        lines,
        more,
        restarted,
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::Output;
    use crate::Terminal;

    fn numbered(from: usize, to: usize) -> String {
        (from..to).fold(String::new(), |mut out, n| {
            let _ = write!(out, "line {n}\r\n");
            out
        })
    }

    #[test]
    fn lines_come_once_and_the_one_being_typed_waits() {
        let terminal = Terminal::headless(40, 5);
        let mut reader = terminal.output_reader();

        terminal.feed(b"one\r\ntwo\r\npart");
        let first = terminal.read_output(&mut reader, 100, false);
        assert_eq!(first.lines, ["one", "two"]);
        assert!(!first.more && !first.restarted);

        assert_eq!(
            terminal.read_output(&mut reader, 100, false),
            Output::default()
        );

        terminal.feed(b"ial\r\nlast");
        let second = terminal.read_output(&mut reader, 100, false);
        assert_eq!(second.lines, ["partial"]);

        let rest = terminal.read_output(&mut reader, 100, true);
        assert_eq!(rest.lines, ["last"]);
        assert_eq!(
            terminal.read_output(&mut reader, 100, true),
            Output::default()
        );
    }

    #[test]
    fn lines_scrolled_out_of_the_screen_are_still_read() {
        let terminal = Terminal::headless(40, 3);
        let mut reader = terminal.output_reader();

        terminal.feed(numbered(0, 50).as_bytes());

        let output = terminal.read_output(&mut reader, 1000, false);
        assert_eq!(output.lines.len(), 50);
        assert_eq!(output.lines[0], "line 0");
        assert_eq!(output.lines[49], "line 49");
    }

    #[test]
    fn a_wrapped_line_is_joined_and_escapes_are_gone() {
        let terminal = Terminal::headless(10, 5);
        let mut reader = terminal.output_reader();

        terminal.feed(b"\x1b[31merror\x1b[0m: abcdefghijklmnopqrstuvwxyz \r\nnext\r\n");

        let output = terminal.read_output(&mut reader, 100, false);
        assert_eq!(output.lines, ["error: abcdefghijklmnopqrstuvwxyz", "next"]);
    }

    #[test]
    fn a_line_rewritten_in_place_is_read_as_it_ended_up() {
        let terminal = Terminal::headless(40, 5);
        let mut reader = terminal.output_reader();

        terminal.feed(b"Building 1/3\rBuilding 2/3\rBuilding 3/3\r\ndone\r\n");

        let output = terminal.read_output(&mut reader, 100, false);
        assert_eq!(output.lines, ["Building 3/3", "done"]);
    }

    #[test]
    fn the_limit_splits_a_read_without_cutting_a_line() {
        let terminal = Terminal::headless(40, 3);
        let mut reader = terminal.output_reader();
        terminal.feed(numbered(0, 10).as_bytes());

        let first = terminal.read_output(&mut reader, 4, false);
        assert_eq!(first.lines, ["line 0", "line 1", "line 2", "line 3"]);
        assert!(first.more);

        let rest = terminal.read_output(&mut reader, 100, false);
        assert_eq!(rest.lines.len(), 6);
        assert_eq!(rest.lines[0], "line 4");
        assert!(!rest.more);
    }

    #[test]
    fn a_reader_made_later_skips_what_was_already_there() {
        let terminal = Terminal::headless(40, 5);
        terminal.feed(b"old\r\nolder\r\n");

        let mut reader = terminal.output_reader();
        terminal.feed(b"new\r\n");

        assert_eq!(terminal.read_output(&mut reader, 100, false).lines, ["new"]);
    }

    #[test]
    fn the_place_is_found_again_when_the_history_drops_old_lines() {
        let terminal = Terminal::headless(40, 3);
        let mut reader = terminal.output_reader();
        terminal.feed(numbered(0, 9000).as_bytes());
        assert_eq!(
            terminal
                .read_output(&mut reader, 100_000, false)
                .lines
                .len(),
            9000
        );

        // The history holds 10,000 lines: this pushes 2,000 of the oldest out.
        terminal.feed(numbered(9000, 12_000).as_bytes());

        let output = terminal.read_output(&mut reader, 100_000, false);
        assert!(!output.restarted);
        assert_eq!(output.lines.len(), 3000);
        assert_eq!(output.lines[0], "line 9000");
        assert_eq!(output.lines[2999], "line 11999");
    }

    #[test]
    fn clearing_the_terminal_starts_the_reader_over() {
        let terminal = Terminal::headless(40, 5);
        let mut reader = terminal.output_reader();
        terminal.feed(numbered(0, 20).as_bytes());
        terminal.read_output(&mut reader, 100, false);

        terminal.clear();
        terminal.feed(b"fresh\r\n");

        let output = terminal.read_output(&mut reader, 100, false);
        assert!(output.restarted);
        assert!(output.lines.contains(&"fresh".to_owned()));
    }
}
