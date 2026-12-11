//! The commands of a shell with integration, each with its output, as blocks of the screen.
//!
//! The marks the shell prints (see [`marks`](crate::marks)) are placed on the lines they came out
//! at: [`Tap`] runs the emulator on the bytes up to each mark and notes where the cursor is. A line
//! is numbered by how many lines left the history before it plus its place from the oldest one
//! kept, which does not change as output scrolls by or the history is trimmed, so a block stays
//! where it is until its lines are gone. Resizing the columns joins and splits lines, which the
//! numbers do not follow by themselves: see [`Tracker::reflow`].

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use alacritty_terminal::event::EventListener;
use alacritty_terminal::event_loop;
use alacritty_terminal::grid::{Dimensions as _, Grid};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;

use crate::marks::{Mark, Scanner};

/// Most blocks kept; the oldest go first.
const MAX_RECORDS: usize = 5_000;

/// A place on the screen or in the history, as the shell's marks give it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pos {
    /// The line, counted from the first one the terminal ever had.
    pub row: usize,
    pub column: usize,
}

/// How a command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Finish {
    code: Option<i32>,
    took: Duration,
}

/// What is known of a command, from the first mark of its prompt.
#[derive(Debug, Clone)]
pub(crate) struct Record {
    id: u64,
    cwd: Option<String>,
    prompt: Pos,
    input: Option<Pos>,
    output: Option<Pos>,
    command: Option<String>,
    /// The command read from the screen, until the shell says what it was.
    guess: Option<String>,
    started: Option<Instant>,
    finish: Option<Finish>,
    /// The first line after the output that is blank to the end of the block, once known.
    content_end: Option<usize>,
}

/// Where the commands of a shell are.
#[derive(Debug, Default)]
pub(crate) struct Tracker {
    records: VecDeque<Record>,
    next_id: u64,
    cwd: Option<String>,
    /// Whether the shell has printed a prompt mark, which is what tells that it has integration.
    integrated: bool,
}

impl Tracker {
    pub(crate) fn is_integrated(&self) -> bool {
        self.integrated
    }

    /// Forgets everything, as when the screen is cleared or another shell takes its place.
    pub(crate) fn reset(&mut self) {
        self.records.clear();
        self.cwd = None;
        self.integrated = false;
    }

    /// Notes that the shell printed `mark` with the cursor at `at`.
    pub(crate) fn apply(&mut self, mark: Mark, at: Pos, now: Instant) {
        match mark {
            Mark::PromptStart => self.start_prompt(at, now),
            Mark::InputStart => {
                // A prompt that is drawn again moves it.
                if let Some(record) = self.records.back_mut()
                    && record.output.is_none()
                {
                    record.input = Some(at);
                }
            }
            Mark::OutputStart => {
                if let Some(record) = self.records.back_mut()
                    && record.output.is_none()
                {
                    record.output = Some(at);
                    record.started = Some(now);
                }
            }
            Mark::Finished(code) => {
                if let Some(record) = self.records.back_mut() {
                    finish(record, code, now);
                }
            }
            Mark::Command(text) => {
                if let Some(record) = self.records.back_mut()
                    && record.output.is_some()
                    && record.finish.is_none()
                    && !text.is_empty()
                {
                    record.command = Some(text);
                }
            }
            Mark::Cwd(path) => {
                // The folder is printed before the prompt starts, or just after.
                if let Some(record) = self.records.back_mut()
                    && record.output.is_none()
                {
                    record.cwd = Some(path.clone());
                }
                self.cwd = Some(path);
            }
        }
    }

    fn start_prompt(&mut self, at: Pos, now: Instant) {
        self.integrated = true;
        // A prompt that is drawn again, as a shell does when the line it edits needs it, is the same
        // one, and it is typed at where it is now.
        if let Some(record) = self.records.back_mut()
            && record.output.is_none()
            && record.prompt.row == at.row
        {
            record.prompt = at;
            record.input = None;
            return;
        }
        // A command whose end was never reported ended when the next prompt came.
        if let Some(record) = self.records.back_mut() {
            finish(record, None, now);
        }
        let id = self.next_id;
        self.next_id += 1;
        self.records.push_back(Record {
            id,
            cwd: self.cwd.clone(),
            prompt: at,
            input: None,
            output: None,
            command: None,
            guess: None,
            started: None,
            finish: None,
            content_end: None,
        });
        if self.records.len() > MAX_RECORDS {
            self.records.pop_front();
        }
    }

    /// Drops the blocks whose lines are all gone, those before line `dropped`.
    fn forget_before(&mut self, dropped: usize) {
        while self.records.len() > 1 && self.records[1].prompt.row <= dropped {
            self.records.pop_front();
        }
    }

    /// Drops the blocks that are not where they must be, and those before them: each starts below
    /// the one before it and above `end`, the line after the last one in use. What the shell
    /// drew again over lines that had moved, as a pseudoconsole does after a resize, leaves marks
    /// that are not, and a block that is not where it says is worse than none.
    fn forget_misplaced(&mut self, dropped: usize, end: usize) {
        let mut below = end;
        let mut keep_from = 0;
        for (index, record) in self.records.iter().enumerate().rev() {
            let start = record.prompt.row.saturating_sub(dropped);
            if start >= below {
                keep_from = index + 1;
                break;
            }
            below = start;
        }
        self.records.drain(..keep_from);
    }

    /// Drops the blocks above `row`, which the screen was cleared of.
    pub(crate) fn forget_above(&mut self, row: usize) {
        while self.records.len() > 1 && self.records[1].prompt.row <= row {
            self.records.pop_front();
        }
    }

    /// Puts the marks on the lines they are on after the columns changed, which joined and split
    /// lines. Each mark is kept at the same place in the same line, counted from the line the
    /// cursor is on: the grid keeps that one with its text, while blank lines below it are added
    /// or taken away and the oldest ones go when the history is full.
    pub(crate) fn reflow(&mut self, before: &LineStarts, after: &LineStarts) {
        for record in &mut self.records {
            for pos in [
                Some(&mut record.prompt),
                record.input.as_mut(),
                record.output.as_mut(),
            ]
            .into_iter()
            .flatten()
            {
                pos.row = after.moved(before, pos.row);
            }
            record.content_end = None;
        }
    }
}

fn finish(record: &mut Record, code: Option<i32>, now: Instant) {
    if record.finish.is_some() {
        return;
    }
    if let Some(started) = record.started {
        record.finish = Some(Finish {
            code,
            took: now.saturating_duration_since(started),
        });
    }
}

/// The rows at which a line of text starts, which a line of the terminal may not: one that is
/// longer than the screen is wide goes on in the next row.
#[derive(Debug, Default)]
pub(crate) struct LineStarts {
    /// The rows, from the oldest one kept, at which a line starts.
    starts: Vec<usize>,
    /// Which of the lines the cursor is on.
    cursor: usize,
    /// How many lines left the history before the oldest one kept.
    dropped: usize,
}

impl LineStarts {
    pub(crate) fn of<T>(grid: &Grid<T>) -> Self
    where
        T: alacritty_terminal::grid::GridCell + Default + PartialEq,
    {
        let last = Column(grid.columns().saturating_sub(1));
        let history = i32::try_from(grid.history_size()).unwrap_or(i32::MAX);
        let total = grid.history_size() + grid.screen_lines();
        let cursor_row =
            grid.history_size() + usize::try_from(grid.cursor.point.line.0).unwrap_or(0);
        let mut starts = Vec::new();
        let mut cursor = 0;
        let mut continued = false;
        for row in 0..total {
            let line = Line(i32::try_from(row).unwrap_or(i32::MAX) - history);
            if !continued {
                starts.push(row);
            }
            if row == cursor_row {
                cursor = starts.len() - 1;
            }
            continued = grid[line][last].flags().contains(Flags::WRAPLINE);
        }
        Self {
            starts,
            cursor,
            dropped: grid.dropped_lines(),
        }
    }

    /// Where the row `row` of `before`, counted from the first the terminal ever had, is in this,
    /// which has the same lines in other rows: in the line that is as far from the one of the
    /// cursor, at the same distance from its start, or at the start of the oldest line there is
    /// when it is gone.
    fn moved(&self, before: &Self, row: usize) -> usize {
        let Some(line) = row.checked_sub(before.dropped).and_then(|row| {
            before
                .starts
                .partition_point(|start| *start <= row)
                .checked_sub(1)
        }) else {
            return self.dropped;
        };
        let offset = row - before.dropped - before.starts[line];
        // How many lines above the cursor's it is, which is negative below it.
        let above = before.cursor.cast_signed() - line.cast_signed();
        let target = self.cursor.cast_signed() - above;
        let Ok(target) = usize::try_from(target) else {
            return self.dropped;
        };
        let target = target.min(self.starts.len().saturating_sub(1));
        let Some(&start) = self.starts.get(target) else {
            return self.dropped;
        };
        let length = self
            .starts
            .get(target + 1)
            .map_or(usize::MAX, |next| next - start);
        self.dropped + start + offset.min(length.saturating_sub(1))
    }
}

/// How the shell stands at the start of the line `at` the cursor is on.
pub(crate) fn position<U>(term: &Term<U>) -> Option<Pos> {
    if term.mode().contains(TermMode::ALT_SCREEN) {
        return None;
    }
    let grid = term.grid();
    let line = usize::try_from(grid.cursor.point.line.0).ok()?;
    Some(Pos {
        row: grid.dropped_lines() + grid.history_size() + line,
        column: grid.cursor.point.column.0,
    })
}

/// Runs the emulator on what the shell prints and tells the [`Tracker`] where its marks are.
#[derive(Debug)]
pub(crate) struct Tap {
    scanner: Scanner,
    tracker: std::sync::Arc<std::sync::Mutex<Tracker>>,
}

impl Tap {
    pub(crate) fn new(
        tracker: std::sync::Arc<std::sync::Mutex<Tracker>>,
        nonce: Option<String>,
    ) -> Self {
        Self {
            scanner: Scanner::new(nonce),
            tracker,
        }
    }

    pub(crate) fn run<U: EventListener>(
        &mut self,
        parser: &mut Processor,
        term: &mut Term<U>,
        mut bytes: &[u8],
    ) {
        while !bytes.is_empty() {
            let (read, mark) = self.scanner.scan(bytes);
            parser.advance(term, &bytes[..read]);
            bytes = &bytes[read..];
            if let Some(mark) = mark
                && let Some(at) = position(term)
            {
                crate::listener::lock(&self.tracker).apply(mark, at, Instant::now());
            }
        }
    }
}

impl<U: EventListener> event_loop::Tap<U> for Tap {
    fn advance(&mut self, parser: &mut Processor, terminal: &mut Term<U>, bytes: &[u8]) {
        self.run(parser, terminal, bytes);
    }
}

/// How far a block has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockState {
    /// The prompt is shown and a command is being typed, the one at the bottom.
    Prompt,
    /// The command runs.
    Running {
        /// When it started.
        since: Instant,
    },
    /// The command ended.
    Finished {
        /// Its exit code, when the shell said.
        code: Option<i32>,
        /// How long it ran.
        took: Duration,
    },
    /// A prompt that nothing was entered at, which leaves no block to show.
    Empty,
}

/// A line and a column of the terminal's text, the lines counted from the oldest of the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowPoint {
    /// Line, 0 at the oldest line kept.
    pub row: usize,
    /// Column, 0 at the left.
    pub column: usize,
}

/// A command and its output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// Names the block for as long as it exists.
    pub id: u64,
    /// How far it has got.
    pub state: BlockState,
    /// The folder the command was typed in, as the shell said.
    pub cwd: Option<String>,
    /// The command, when it is known.
    pub command: Option<String>,
    /// The first line of the block, which is the one of its prompt. Lines are counted from the
    /// oldest of the history, as in [`SearchMatch::row`](crate::SearchMatch::row).
    pub start: usize,
    /// The first line of the output. The lines from [`start`](Self::start) to here are the
    /// prompt and the command as typed.
    pub output_start: usize,
    /// The line after the last one of the block. The blank lines at the end of a finished
    /// block's output are left out.
    pub end: usize,
    /// Where what is typed starts, after the prompt, while the prompt is shown.
    pub input: Option<RowPoint>,
}

/// The blocks of a terminal, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocks {
    /// The blocks, the one of the prompt being the last.
    pub items: Vec<Block>,
    /// The line after the last that has anything on it.
    pub end: usize,
    /// Whether nothing is typed at the prompt.
    pub input_empty: bool,
}

/// The blocks of `term`, or `None` when its shell has no integration, a program of the whole
/// screen runs, or the places of the blocks cannot be trusted.
pub(crate) fn view<U>(tracker: &mut Tracker, term: &Term<U>) -> Option<Blocks> {
    if !tracker.integrated || term.mode().contains(TermMode::ALT_SCREEN) {
        return None;
    }
    let grid = term.grid();
    let dropped = grid.dropped_lines();
    tracker.forget_before(dropped);
    let history = grid.history_size();
    let screen = grid.screen_lines();
    let cursor_row = history + usize::try_from(grid.cursor.point.line.0).unwrap_or(0);
    let end = content_end(grid, history, screen, cursor_row);
    tracker.forget_misplaced(dropped, end);
    if tracker.records.is_empty() {
        return None;
    }
    let row_of = |abs: usize| abs.saturating_sub(dropped);

    let count = tracker.records.len();
    let mut items = Vec::with_capacity(count);
    let mut input_empty = false;
    for index in 0..count {
        let next = tracker
            .records
            .get(index + 1)
            .map(|next| row_of(next.prompt.row));
        let last = next.is_none();
        let record = &mut tracker.records[index];
        let start = row_of(record.prompt.row);
        let block_end = next.unwrap_or(end);
        let output_start = record.output.map_or(block_end, |pos| {
            within(
                row_of(pos.row) + usize::from(pos.column > 0),
                start,
                block_end,
            )
        });
        let state = match (record.output, record.finish) {
            (None, _) if last => BlockState::Prompt,
            (None, _) => BlockState::Empty,
            (Some(_), Some(finish)) => BlockState::Finished {
                code: finish.code,
                took: finish.took,
            },
            (Some(_), None) => BlockState::Running {
                since: record.started.unwrap_or_else(Instant::now),
            },
        };
        if record.output.is_some() && record.command.is_none() && record.guess.is_none() {
            record.guess = guess_command(term, record, dropped);
        }
        let end_of_block = match state {
            BlockState::Finished { .. } if !last => {
                let abs = *record.content_end.get_or_insert_with(|| {
                    dropped + trimmed_end(grid, history, output_start, block_end)
                });
                within(row_of(abs), output_start, block_end)
            }
            _ => block_end,
        };
        let input = record
            .input
            .map(|pos| RowPoint {
                row: row_of(pos.row),
                column: pos.column,
            })
            .filter(|point| point.row < block_end);
        if last && state == BlockState::Prompt {
            input_empty = match (input, position(term)) {
                (Some(input), Some(at)) => input.row == row_of(at.row) && input.column == at.column,
                _ => false,
            };
        }
        items.push(Block {
            id: record.id,
            state,
            cwd: record.cwd.clone(),
            command: record.command.clone().or_else(|| record.guess.clone()),
            start,
            output_start,
            end: end_of_block,
            input,
        });
    }
    Some(Blocks {
        items,
        end,
        input_empty,
    })
}

/// `row` kept between `low` and `high`, which never panics when `low` is above `high`: `high` wins.
fn within(row: usize, low: usize, high: usize) -> usize {
    row.max(low).min(high)
}

/// The line after the last one that has something on it or the cursor.
fn content_end(grid: &Grid<Cell>, history: usize, screen: usize, cursor_row: usize) -> usize {
    let mut row = history + screen;
    while row > cursor_row + 1 {
        let line = Line(i32::try_from(row - 1 - history).unwrap_or(0));
        if !grid[line].is_clear() {
            break;
        }
        row -= 1;
    }
    row.max(cursor_row + 1)
}

/// The line after the last one in `from..to` that has something on it, or `from`.
fn trimmed_end(grid: &Grid<Cell>, history: usize, from: usize, to: usize) -> usize {
    let mut row = to;
    while row > from {
        let line = Line(i32::try_from(row - 1).unwrap_or(0) - i32::try_from(history).unwrap_or(0));
        if !grid[line].is_clear() {
            break;
        }
        row -= 1;
    }
    row
}

/// What was typed after the prompt, read from the screen.
fn guess_command<U>(term: &Term<U>, record: &Record, dropped: usize) -> Option<String> {
    let (input, output) = (record.input?, record.output?);
    let grid = term.grid();
    let history = i32::try_from(grid.history_size()).ok()?;
    let total = grid.history_size() + grid.screen_lines();
    let last_column = grid.columns().saturating_sub(1);
    let point = |abs: usize, column: usize| {
        let row = abs.checked_sub(dropped).filter(|row| *row < total)?;
        Some(Point::new(
            Line(i32::try_from(row).ok()? - history),
            Column(column.min(last_column)),
        ))
    };
    let start = point(input.row, input.column)?;
    let end = if output.column > 0 {
        point(output.row, output.column - 1)?
    } else {
        point(output.row.checked_sub(1)?, last_column)?
    };
    if end < start {
        return None;
    }
    let text = term.bounds_to_string(start, end);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: fn() -> Instant = Instant::now;

    fn at(row: usize, column: usize) -> Pos {
        Pos { row, column }
    }

    fn tracker_with(marks: &[(Mark, usize, usize)]) -> Tracker {
        let mut tracker = Tracker::default();
        let now = NOW();
        for (mark, row, column) in marks {
            tracker.apply(mark.clone(), at(*row, *column), now);
        }
        tracker
    }

    #[test]
    fn a_command_goes_from_prompt_to_running_to_finished() {
        let mut tracker = Tracker::default();
        let start = NOW();
        tracker.apply(Mark::Cwd("/work".to_owned()), at(0, 0), start);
        tracker.apply(Mark::PromptStart, at(0, 0), start);
        tracker.apply(Mark::InputStart, at(0, 2), start);
        tracker.apply(Mark::OutputStart, at(1, 0), start);
        tracker.apply(Mark::Command("ls".to_owned()), at(1, 0), start);
        tracker.apply(
            Mark::Finished(Some(2)),
            at(4, 0),
            start + Duration::from_millis(40),
        );

        let record = &tracker.records[0];
        assert_eq!(record.cwd.as_deref(), Some("/work"));
        assert_eq!(record.command.as_deref(), Some("ls"));
        assert_eq!(
            record.finish,
            Some(Finish {
                code: Some(2),
                took: Duration::from_millis(40)
            })
        );
        assert!(tracker.is_integrated());
    }

    #[test]
    fn a_prompt_that_nothing_was_entered_at_is_followed_by_the_next() {
        let tracker = tracker_with(&[
            (Mark::PromptStart, 0, 0),
            (Mark::InputStart, 0, 2),
            (Mark::PromptStart, 1, 0),
            (Mark::InputStart, 1, 2),
        ]);

        assert_eq!(tracker.records.len(), 2);
        assert!(tracker.records[0].output.is_none());
    }

    #[test]
    fn a_command_whose_end_never_came_ends_with_the_next_prompt() {
        let mut tracker = Tracker::default();
        let now = NOW();
        tracker.apply(Mark::PromptStart, at(0, 0), now);
        tracker.apply(Mark::OutputStart, at(1, 0), now);
        tracker.apply(Mark::PromptStart, at(3, 0), now + Duration::from_secs(2));

        assert_eq!(
            tracker.records[0].finish,
            Some(Finish {
                code: None,
                took: Duration::from_secs(2)
            })
        );
    }

    #[test]
    fn marks_out_of_order_are_ignored() {
        let mut tracker = tracker_with(&[
            (Mark::OutputStart, 0, 0),
            (Mark::Finished(Some(0)), 0, 0),
            (Mark::Command("x".to_owned()), 0, 0),
        ]);
        assert!(tracker.records.is_empty());

        tracker.apply(Mark::PromptStart, at(0, 0), NOW());
        // The end of a command that did not start is of no block.
        tracker.apply(Mark::Finished(Some(1)), at(1, 0), NOW());
        assert_eq!(tracker.records[0].finish, None);
        // Text arriving after the end does not rewrite what ran.
        tracker.apply(Mark::OutputStart, at(1, 0), NOW());
        tracker.apply(Mark::Finished(Some(0)), at(2, 0), NOW());
        tracker.apply(Mark::Command("late".to_owned()), at(2, 0), NOW());
        assert_eq!(tracker.records[0].command, None);
    }

    #[test]
    fn the_prompt_moves_when_it_is_drawn_again_but_not_after_the_command_started() {
        let mut tracker = tracker_with(&[
            (Mark::PromptStart, 0, 0),
            (Mark::InputStart, 0, 2),
            (Mark::InputStart, 3, 5),
        ]);
        assert_eq!(tracker.records[0].input, Some(at(3, 5)));

        tracker.apply(Mark::OutputStart, at(4, 0), NOW());
        tracker.apply(Mark::InputStart, at(9, 9), NOW());
        assert_eq!(tracker.records[0].input, Some(at(3, 5)));
    }

    #[test]
    fn blocks_that_left_the_history_are_dropped() {
        let mut tracker = tracker_with(&[
            (Mark::PromptStart, 0, 0),
            (Mark::PromptStart, 10, 0),
            (Mark::PromptStart, 20, 0),
        ]);

        tracker.forget_before(5);
        assert_eq!(tracker.records.len(), 3);
        tracker.forget_before(10);
        assert_eq!(tracker.records.len(), 2);
        // The last block is the one at the prompt and stays.
        tracker.forget_before(1_000);
        assert_eq!(tracker.records.len(), 1);
    }

    #[test]
    fn only_so_many_blocks_are_kept() {
        let mut tracker = Tracker::default();
        let now = NOW();
        for row in 0..MAX_RECORDS + 10 {
            tracker.apply(Mark::PromptStart, at(row, 0), now);
        }

        assert_eq!(tracker.records.len(), MAX_RECORDS);
        assert_eq!(tracker.records[0].id, 10);
    }

    fn line_starts(starts: &[usize], cursor: usize, dropped: usize) -> LineStarts {
        LineStarts {
            starts: starts.to_vec(),
            cursor,
            dropped,
        }
    }

    #[test]
    fn marks_follow_their_lines_when_lines_are_joined_and_split() {
        // Before: the line of rows 2 and 3 is one; after joining, it is a row.
        let before = line_starts(&[0, 1, 2, 4, 5], 4, 0);
        let after = line_starts(&[0, 1, 2, 3, 4], 4, 0);
        assert_eq!(after.moved(&before, 0), 0);
        assert_eq!(after.moved(&before, 2), 2);
        // The second row of the line goes where the line is now, a single row.
        assert_eq!(after.moved(&before, 3), 2);
        assert_eq!(after.moved(&before, 4), 3);
        assert_eq!(after.moved(&before, 5), 4);

        // And the other way: a line that was a row becomes two.
        assert_eq!(before.moved(&after, 2), 2);
        assert_eq!(before.moved(&after, 3), 4);
    }

    #[test]
    fn a_mark_whose_line_the_history_lost_goes_to_the_oldest_line() {
        let before = line_starts(&[0, 1, 2, 3], 3, 0);
        let after = line_starts(&[0, 1], 1, 0);

        assert_eq!(after.moved(&before, 3), 1);
        assert_eq!(after.moved(&before, 2), 0);
        assert_eq!(after.moved(&before, 0), 0);
    }

    #[test]
    fn marks_are_counted_from_the_cursor_so_blank_lines_below_it_do_not_move_them() {
        // The cursor is on the third line, and the screen has two blank lines under it that the
        // reflow takes away.
        let before = line_starts(&[0, 1, 2, 3, 4], 2, 0);
        let after = line_starts(&[0, 1, 2], 2, 0);
        assert_eq!(after.moved(&before, 1), 1);
        assert_eq!(after.moved(&before, 2), 2);

        // Or adds a blank one.
        let taller = line_starts(&[0, 1, 2, 3, 4, 5], 2, 0);
        assert_eq!(taller.moved(&before, 1), 1);
        assert_eq!(taller.moved(&before, 2), 2);
    }

    #[test]
    fn marks_are_counted_from_the_first_line_when_lines_leave_the_history() {
        // A line left the history while the lines were split, so the rows now start at the next.
        let before = line_starts(&[0, 1, 2, 3], 3, 3);
        let after = line_starts(&[0, 1, 2], 2, 4);

        assert_eq!(after.moved(&before, 6), 6);
        assert_eq!(after.moved(&before, 5), 5);
        // The mark of the line that is gone goes to the oldest.
        assert_eq!(after.moved(&before, 3), 4);
    }

    #[test]
    fn marks_below_the_cursor_or_past_the_last_line_stay_on_the_lines() {
        let before = line_starts(&[0, 1, 2, 3], 1, 0);
        let after = line_starts(&[0, 1], 1, 0);

        assert_eq!(after.moved(&before, 3), 1);
        assert_eq!(LineStarts::default().moved(&before, 3), 0);
    }

    #[test]
    fn blocks_that_are_not_in_order_or_below_the_last_line_are_forgotten_with_those_before_them() {
        let mut tracker = tracker_with(&[
            (Mark::PromptStart, 0, 0),
            (Mark::PromptStart, 4, 0),
            (Mark::PromptStart, 8, 0),
        ]);

        tracker.forget_misplaced(0, 20);
        assert_eq!(tracker.records.len(), 3);

        // The screen was drawn again with the last prompt above the one before it.
        tracker.records[2].prompt.row = 3;
        tracker.forget_misplaced(0, 20);
        assert_eq!(tracker.records.len(), 1);
        assert_eq!(tracker.records[0].prompt.row, 3);

        // Or a prompt is below the last line there is.
        tracker.forget_misplaced(0, 3);
        assert!(tracker.records.is_empty());
    }
}
