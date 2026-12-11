use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg, State};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{CursorStyle, Processor, Rgb, StdSyncHandler};

use crate::blocks::{self, Blocks, RowPoint, Tap, Tracker};
use crate::error::TerminalError;
use crate::integration;
use crate::keys::{self, Key, KeyMode, Modifiers};
use crate::listener::{Callback, Proxy, Shared, TerminalEvent, lock};
use crate::options::{self, TerminalOptions};
use crate::output::{self, Output, OutputReader};
use crate::program::{self, Feeder, Program, Stream};
use crate::search::{self, SearchError, SearchMatch, SearchQuery};
use crate::snapshot::{self, CursorShape, Snapshot};
use crate::text::CellLine;

/// Cell size assumed until the UI reports the real one with
/// [`Terminal::resize`]; programs that ask for the pixel size get a sane answer.
const INITIAL_CELL_WIDTH: u16 = 8;
const INITIAL_CELL_HEIGHT: u16 = 16;

/// Bounds that keep the grid and the pseudo-console API (which takes signed
/// 16-bit sizes) happy.
const MIN_COLUMNS: u16 = 2;
const MIN_ROWS: u16 = 1;
const MAX_CELLS_PER_AXIS: u16 = 4096;

/// The nonce a headless terminal reads the marks that carry text with, so that tests and previews
/// can show the marks of a shell; a terminal with a shell makes one for each start.
pub const HEADLESS_MARK_NONCE: &str = "headless";
/// Most steps of the wheel handed to a program at once.
const MAX_WHEEL_STEPS: u32 = 30;

/// Most lines of history a terminal keeps, whatever it was asked for.
const MAX_SCROLLBACK: usize = 100_000;

/// A cell position relative to the top left of the viewport.
///
/// Out-of-range values are clamped when used, so a mouse position that is
/// dragged past an edge selects up to that edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewportPoint {
    /// Line, 0 at the top of the viewport.
    pub line: i32,
    /// Column, 0 at the left.
    pub column: i32,
}

impl ViewportPoint {
    /// A point at `line` and `column`.
    pub fn new(line: i32, column: i32) -> Self {
        Self { line, column }
    }
}

/// How a selection grows as it is updated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionKind {
    /// Character by character.
    Simple,
    /// Whole words.
    Word,
    /// Whole lines.
    Line,
}

struct Size {
    columns: usize,
    lines: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

type LoopThread = JoinHandle<(EventLoop<tty::Pty, Proxy>, State)>;

enum Backend {
    Pty {
        sender: EventLoopSender,
        thread: Option<LoopThread>,
    },
    Headless {
        stream: Arc<Mutex<Stream>>,
    },
    /// The program runs elsewhere and is reached through `program`.
    Linked {
        program: Arc<dyn Program>,
    },
}

/// A terminal emulator, normally attached to a shell through a pseudo-terminal.
///
/// The emulator state lives behind a lock shared with the I/O thread that
/// reads the shell's output. The UI thread calls [`snapshot`](Self::snapshot)
/// once per frame it draws and every other method in response to input; none of
/// them block for long. Dropping the terminal ends the shell.
pub struct Terminal {
    term: Arc<FairMutex<Term<Proxy>>>,
    shared: Arc<Shared>,
    backend: Backend,
    /// Lines of history, kept to rebuild the configuration when it changes.
    scrollback: usize,
    /// Whether growing the screen brings lines of the history back into it; see
    /// [`Config::pull_history_on_grow`].
    pulls_history: bool,
    /// Where the commands of the shell are, when it has integration.
    tracker: Arc<Mutex<Tracker>>,
}

impl Terminal {
    /// Starts a shell in a pseudo-terminal (`ConPTY` on Windows).
    ///
    /// `on_event` runs on the I/O thread (or on the thread calling a method
    /// that triggers the event); see [`TerminalEvent`].
    pub fn spawn(
        options: &TerminalOptions,
        on_event: impl Fn(TerminalEvent) + Send + 'static,
    ) -> Result<Self, TerminalError> {
        let columns = options.columns.clamp(MIN_COLUMNS, MAX_CELLS_PER_AXIS);
        let rows = options.rows.clamp(MIN_ROWS, MAX_CELLS_PER_AXIS);
        let window_size = WindowSize {
            num_lines: rows,
            num_cols: columns,
            cell_width: INITIAL_CELL_WIDTH,
            cell_height: INITIAL_CELL_HEIGHT,
        };

        let shared = Arc::new(Shared::new(Box::new(on_event), window_size));
        let scrollback = options.scrollback;
        // The pseudoconsole of Windows repaints the screen from the top whenever it is resized,
        // over the lines that would have come back from the history.
        let pulls_history = !cfg!(windows);
        let term = new_term(
            scrollback,
            options.cursor,
            pulls_history,
            columns,
            rows,
            &shared,
        );
        let tracker = Arc::<Mutex<Tracker>>::default();
        let (sender, thread) = start_shell(options, window_size, &term, &shared, &tracker)?;

        Ok(Self {
            term,
            shared,
            backend: Backend::Pty {
                sender,
                thread: Some(thread),
            },
            scrollback,
            pulls_history,
            tracker,
        })
    }

    /// Ends the shell, if it still runs, and starts another with `options`
    /// in the same terminal, which keeps its size, its event handler and,
    /// unless `clear` is set, what it shows. The events that follow are
    /// those of the new shell. Nothing happens to a headless terminal.
    pub fn respawn(&mut self, options: &TerminalOptions, clear: bool) -> Result<(), TerminalError> {
        if matches!(
            self.backend,
            Backend::Headless { .. } | Backend::Linked { .. }
        ) {
            return Ok(());
        }
        self.stop_loop();
        self.shared.reset_for_new_shell();
        lock(&self.tracker).reset();
        {
            let mut term = self.term.lock();
            term.selection = None;
            // A full reset drops the history too. Otherwise what was shown
            // moves into the history, where a new pseudo-console would put
            // it by clearing the screen itself, so the new shell starts on
            // an empty screen either way.
            let reset: &[u8] = if clear { b"\x1bc" } else { b"\x1b[2J\x1b[H" };
            Processor::<StdSyncHandler>::default().advance(&mut *term, reset);
        }
        self.scroll_to_bottom();
        let window_size = self.shared.window_size();
        let (sender, thread) = start_shell(
            options,
            window_size,
            &self.term,
            &self.shared,
            &self.tracker,
        )?;
        self.backend = Backend::Pty {
            sender,
            thread: Some(thread),
        };
        Ok(())
    }

    /// A terminal with no shell, fed with [`feed`](Self::feed). For tests and
    /// previews.
    pub fn headless(columns: u16, rows: u16) -> Self {
        Self::headless_with_events(columns, rows, |_| {})
    }

    pub(crate) fn headless_with_events(
        columns: u16,
        rows: u16,
        on_event: impl Fn(TerminalEvent) + Send + 'static,
    ) -> Self {
        let columns = columns.clamp(MIN_COLUMNS, MAX_CELLS_PER_AXIS);
        let rows = rows.clamp(MIN_ROWS, MAX_CELLS_PER_AXIS);
        let window_size = WindowSize {
            num_lines: rows,
            num_cols: columns,
            cell_width: INITIAL_CELL_WIDTH,
            cell_height: INITIAL_CELL_HEIGHT,
        };
        let callback: Callback = Box::new(on_event);
        let shared = Arc::new(Shared::new(callback, window_size));
        let scrollback = TerminalOptions::default().scrollback;
        let term = new_term(scrollback, CursorShape::Block, true, columns, rows, &shared);
        let tracker = Arc::<Mutex<Tracker>>::default();
        Self {
            term,
            shared,
            backend: Backend::Headless {
                stream: Stream::new(Arc::clone(&tracker), Some(HEADLESS_MARK_NONCE.to_owned())),
            },
            scrollback,
            pulls_history: true,
            tracker,
        }
    }

    /// A terminal for a program that runs elsewhere, such as on another machine: what is typed
    /// goes to `program`, and what the program prints is given to the [`Feeder`]. `on_event`
    /// runs as for [`spawn`](Self::spawn); [`TerminalEvent::Exited`] comes when the feeder is
    /// told the program ended, or from [`kill`](Self::kill).
    pub fn linked(
        options: &TerminalOptions,
        program: Arc<dyn Program>,
        on_event: impl Fn(TerminalEvent) + Send + 'static,
    ) -> (Self, Feeder) {
        let columns = options.columns.clamp(MIN_COLUMNS, MAX_CELLS_PER_AXIS);
        let rows = options.rows.clamp(MIN_ROWS, MAX_CELLS_PER_AXIS);
        let window_size = WindowSize {
            num_lines: rows,
            num_cols: columns,
            cell_width: INITIAL_CELL_WIDTH,
            cell_height: INITIAL_CELL_HEIGHT,
        };
        let shared = Arc::new(Shared::new(Box::new(on_event), window_size));
        shared.set_link(Arc::clone(&program));
        let scrollback = options.scrollback;
        let term = new_term(scrollback, options.cursor, true, columns, rows, &shared);
        let tracker = Arc::<Mutex<Tracker>>::default();
        let feeder = Feeder {
            term: Arc::clone(&term),
            shared: Arc::clone(&shared),
            stream: Stream::new(Arc::clone(&tracker), None),
        };
        let terminal = Self {
            term,
            shared,
            backend: Backend::Linked { program },
            scrollback,
            pulls_history: true,
            tracker,
        };
        (terminal, feeder)
    }

    /// Whether the program runs elsewhere, reached through a [`Program`]. Such a terminal is
    /// not restarted by [`respawn`](Self::respawn); a new one is made.
    pub fn is_linked(&self) -> bool {
        matches!(self.backend, Backend::Linked { .. })
    }

    /// Processes `bytes` as if the shell had printed them. Only headless
    /// terminals take this; on a shell-backed terminal it does nothing, since
    /// the I/O thread owns the parser, and a linked one is fed through its
    /// [`Feeder`].
    pub fn feed(&self, bytes: &[u8]) {
        if let Backend::Headless { stream } = &self.backend {
            program::feed(&self.term, stream, bytes);
        }
    }

    /// Bytes the terminal would have sent to the shell since the last call:
    /// input and its own replies (cursor position reports, color queries).
    /// Headless terminals only; a shell-backed terminal returns nothing.
    pub fn take_output(&self) -> Vec<u8> {
        self.shared.take_captured()
    }

    /// Sends bytes to the shell, as typed input. Scrolls back to the live
    /// output first, so what is typed is visible.
    pub fn write(&self, bytes: &[u8]) {
        self.scroll_to_bottom();
        self.shared.write(bytes.to_vec());
    }

    /// Pastes `text`: bracketed when the program enabled it (so editors can
    /// tell a paste from typing), with line breaks turned into the Enter a
    /// terminal sends.
    pub fn paste(&self, text: &str) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        self.write(&paste_bytes(text, bracketed));
    }

    /// Encodes a key press for the shell given the terminal's current modes
    /// (see [`encode_key`](crate::encode_key)). `None` when the combination
    /// has no encoding.
    pub fn encode_key(&self, key: Key, mods: Modifiers) -> Option<Vec<u8>> {
        keys::encode_key(key, mods, self.key_mode())
    }

    /// The modes that change how keys are encoded right now.
    pub fn key_mode(&self) -> KeyMode {
        KeyMode {
            application_cursor: self.term.lock().mode().contains(TermMode::APP_CURSOR),
        }
    }

    /// Resizes the grid and the pseudo-terminal. `cell_width` and `cell_height`
    /// are in pixels and only reported to programs that ask.
    pub fn resize(&self, columns: u16, rows: u16, cell_width: u16, cell_height: u16) {
        let columns = columns.clamp(MIN_COLUMNS, MAX_CELLS_PER_AXIS);
        let rows = rows.clamp(MIN_ROWS, MAX_CELLS_PER_AXIS);
        let size = WindowSize {
            num_lines: rows,
            num_cols: columns,
            cell_width: cell_width.max(1),
            cell_height: cell_height.max(1),
        };
        let unchanged = {
            let old = self.shared.window_size();
            old.num_cols == size.num_cols
                && old.num_lines == size.num_lines
                && old.cell_width == size.cell_width
                && old.cell_height == size.cell_height
        };
        if unchanged {
            return;
        }
        self.shared.set_window_size(size);
        match &self.backend {
            Backend::Pty { sender, .. } => {
                // A gone loop means the shell ended; the grid still resizes below.
                let _ = sender.send(Msg::Resize(size));
            }
            Backend::Linked { program, .. } => program.resize(columns, rows),
            Backend::Headless { .. } => {}
        }
        self.resize_grid(Size {
            columns: usize::from(columns),
            lines: usize::from(rows),
        });
    }

    /// Resizes the emulated screen, keeping the blocks on their lines when the columns change
    /// and lines are joined or split.
    fn resize_grid(&self, size: Size) {
        let mut term = self.term.lock();
        let mut tracker = lock(&self.tracker);
        let reflows = tracker.is_integrated() && size.columns != term.columns();
        if reflows && term.mode().contains(TermMode::ALT_SCREEN) {
            // The lines of the shell are not in reach while a program has the whole screen.
            tracker.reset();
        }
        if reflows && tracker.is_integrated() && size.lines != term.screen_lines() {
            // The height alone moves no line, so the marks stay where they are; the lines are
            // matched from the bottom, which needs the same number of them before and after.
            let columns = term.columns();
            term.resize(Size {
                columns,
                lines: size.lines,
            });
        }
        let before =
            (reflows && tracker.is_integrated()).then(|| blocks::LineStarts::of(term.grid()));
        term.resize(size);
        if let Some(before) = before {
            let grid = term.grid();
            tracker.reflow(&before, &blocks::LineStarts::of(grid));
        }
    }

    /// Scrolls the view through the history: positive `lines` go back in time
    /// (up), negative ones return towards the live output. Clamped to the history.
    pub fn scroll(&self, lines: i32) {
        self.term.lock().scroll_display(Scroll::Delta(lines));
    }

    /// Returns the view to the live output.
    pub fn scroll_to_bottom(&self) {
        let mut term = self.term.lock();
        if term.grid().display_offset() > 0 {
            term.scroll_display(Scroll::Bottom);
        }
    }

    /// Ends the shell and stops the I/O thread, then reports
    /// [`TerminalEvent::Exited`] unless the shell had already ended. Does
    /// nothing on a headless terminal or when called twice.
    pub fn kill(&mut self) {
        let ended = match &self.backend {
            Backend::Linked { program, .. } => {
                program.close();
                true
            }
            _ => self.stop_loop(),
        };
        if ended && self.shared.mark_exited(None) {
            self.shared.emit(TerminalEvent::Exited(None));
        }
    }

    /// Returns whether a loop thread was running.
    fn stop_loop(&mut self) -> bool {
        let Backend::Pty { sender, thread } = &mut self.backend else {
            return false;
        };
        let Some(thread) = thread.take() else {
            return false;
        };
        // An error means the loop already ended on its own.
        let _ = sender.send(Msg::Shutdown);
        // Joining returns the loop, whose drop closes the pseudo-terminal and
        // with it the shell.
        if thread.join().is_err() {
            tracing::warn!("terminal I/O thread panicked");
        }
        true
    }

    /// Captures what to draw. Call once per frame, from the UI thread, in
    /// response to [`TerminalEvent::Wakeup`] or an input the UI handled; it
    /// takes the emulator lock briefly and allocates the runs.
    pub fn snapshot(&self) -> Snapshot {
        // Re-arm the wakeup before reading, so output that lands while the
        // snapshot is built still produces an event.
        self.shared.acknowledge_wakeup();
        snapshot::build(&*self.term.lock())
    }

    /// Whether the shell has printed the marks of the integration, which stays so while a
    /// program of the whole screen runs and [`blocks`](Self::blocks) has nothing to show.
    pub fn integrated(&self) -> bool {
        lock(&self.tracker).is_integrated()
    }

    /// The commands run in the shell and their output, when the shell prints the marks that tell
    /// where they are (see [`TerminalOptions::prompt`]) and no program has the whole screen;
    /// `None` otherwise, and the screen is the one thing to draw.
    pub fn blocks(&self) -> Option<Blocks> {
        // Like a snapshot, this is how the UI reads the terminal, so output that lands from here
        // on has to produce an event.
        self.shared.acknowledge_wakeup();
        let term = self.term.lock();
        blocks::view(&mut lock(&self.tracker), &term)
    }

    /// `rows` lines of the history and the screen from line `first` on, counted from the oldest
    /// line as in [`SearchMatch::row`], as [`snapshot`](Self::snapshot) takes the lines in view.
    /// The selection and the cursor are those that fall in the lines.
    pub fn window(&self, first: usize, rows: usize) -> Snapshot {
        self.shared.acknowledge_wakeup();
        let term = self.term.lock();
        let history = i32::try_from(term.grid().history_size()).unwrap_or(i32::MAX);
        let top = i32::try_from(first)
            .unwrap_or(i32::MAX)
            .saturating_sub(history);
        snapshot::window(&term, top, rows)
    }

    /// The text of line `row`, counted from the oldest, or `None` past the last.
    pub fn row_text(&self, row: usize) -> Option<CellLine> {
        let term = self.term.lock();
        let grid = term.grid();
        let total = grid.history_size() + grid.screen_lines();
        if row >= total {
            return None;
        }
        let line = Line(i32::try_from(row).ok()? - i32::try_from(grid.history_size()).ok()?);
        Some(CellLine::from_row(&grid[line], grid.columns()))
    }

    /// The text of the lines `from` to `to` (not included), counted from the oldest, as it is
    /// copied: without the blanks at the end of a line or the blank lines at the end.
    pub fn text_of_rows(&self, from: usize, to: usize) -> String {
        let term = self.term.lock();
        let grid = term.grid();
        let total = grid.history_size() + grid.screen_lines();
        let to = to.min(total);
        if from >= to {
            return String::new();
        }
        let start = row_point(
            &term,
            RowPoint {
                row: from,
                column: 0,
            },
        );
        let end = row_point(
            &term,
            RowPoint {
                row: to - 1,
                column: usize::MAX,
            },
        );
        let text = term.bounds_to_string(start, end);
        text.trim_end_matches(['\n', ' ']).to_owned()
    }

    /// Starts a selection at `point`, as [`start_selection`](Self::start_selection) does for a
    /// point of the view.
    pub fn start_selection_at(&self, point: RowPoint, kind: SelectionKind) {
        let mut term = self.term.lock();
        let point = row_point(&term, point);
        term.selection = Some(Selection::new(selection_type(kind), point, Side::Left));
    }

    /// Extends the selection to `point`, as [`update_selection`](Self::update_selection) does for
    /// a point of the view.
    pub fn update_selection_at(&self, point: RowPoint) {
        let mut term = self.term.lock();
        let point = row_point(&term, point);
        if let Some(selection) = term.selection.as_mut() {
            selection.update(point, Side::Right);
            selection.include_all();
        }
    }

    /// The text of every line, the history first: entry `n` is line `n` of
    /// the scrollback followed by the screen.
    pub fn cell_lines(&self) -> Vec<CellLine> {
        let term = self.term.lock();
        let grid = term.grid();
        let columns = grid.columns();
        let history = i32::try_from(grid.history_size()).unwrap_or(i32::MAX);
        let screen = i32::try_from(grid.screen_lines()).unwrap_or(i32::MAX);
        (-history..screen)
            .map(|line| CellLine::from_row(&grid[Line(line)], columns))
            .collect()
    }

    /// The text of the viewport line `line`, 0 at the top of the view, or
    /// `None` below the last one.
    pub fn viewport_line(&self, line: usize) -> Option<CellLine> {
        let term = self.term.lock();
        let grid = term.grid();
        if line >= grid.screen_lines() {
            return None;
        }
        let line = i32::try_from(line).ok()? - i32::try_from(grid.display_offset()).ok()?;
        Some(CellLine::from_row(&grid[Line(line)], grid.columns()))
    }

    /// A reader of the output that starts after what is shown now.
    pub fn output_reader(&self) -> OutputReader {
        output::reader_at_end(&*self.term.lock())
    }

    /// The lines printed since `reader` last looked, read once each and
    /// without escape sequences; see [`Output`]. Lines above the one the
    /// cursor is on are final; that one is taken too when `finished`. Reads
    /// at most `limit` rows at a time, so a flood of output can be taken in
    /// steps. Like [`snapshot`](Self::snapshot) it re-arms
    /// [`TerminalEvent::Wakeup`], so a terminal nobody draws still reports
    /// new output.
    pub fn read_output(&self, reader: &mut OutputReader, limit: usize, finished: bool) -> Output {
        self.shared.acknowledge_wakeup();
        output::read(&*self.term.lock(), reader, limit, finished)
    }

    /// Every match of `query` in the history and on the screen.
    ///
    /// Reads all the text, so call it when the query or the output changed,
    /// not every frame.
    pub fn search(&self, query: &SearchQuery) -> Result<Vec<SearchMatch>, SearchError> {
        search::search(&self.cell_lines(), query)
    }

    /// The row at the top of the view, counted as in [`SearchMatch::row`].
    pub fn top_row(&self) -> usize {
        let term = self.term.lock();
        let grid = term.grid();
        grid.history_size().saturating_sub(grid.display_offset())
    }

    /// Scrolls so that `row` (counted from the oldest line of the history, as
    /// in [`SearchMatch::row`]) is in view, centered when it was not.
    pub fn reveal_row(&self, row: usize) {
        let mut term = self.term.lock();
        let grid = term.grid();
        let (history, screen, offset) = (
            grid.history_size(),
            grid.screen_lines(),
            grid.display_offset(),
        );
        let top = history.saturating_sub(offset);
        if (top..top + screen).contains(&row) {
            return;
        }
        let wanted_top = row.saturating_sub(screen / 2).min(history);
        let wanted = i32::try_from(history - wanted_top).unwrap_or(i32::MAX);
        let current = i32::try_from(offset).unwrap_or(i32::MAX);
        term.scroll_display(Scroll::Delta(wanted - current));
    }

    /// The window title the program set, if any.
    pub fn title(&self) -> Option<String> {
        self.shared.title()
    }

    /// The shell's exit code once it has ended (`-1` when it is unknown, for
    /// example after [`kill`](Self::kill)); `None` while it runs.
    pub fn process_exited(&self) -> Option<i32> {
        self.shared.exit_code()
    }

    /// Whether the program wants mouse reports. When true the UI should send
    /// clicks and wheel events to the program instead of selecting text.
    pub fn mouse_mode(&self) -> bool {
        self.term.lock().mode().intersects(TermMode::MOUSE_MODE)
    }

    /// Whether a program has the whole screen, which then has no history of its own.
    pub fn alternate_screen(&self) -> bool {
        self.term.lock().mode().contains(TermMode::ALT_SCREEN)
    }

    /// Gives a turn of the wheel to the program when it wants it, as terminals do: `lines` steps
    /// (positive upwards) at the cell `at` as reports of the mouse to a program that asked for
    /// them, or as the arrow keys to one that has the whole screen and did not. Whether the
    /// program took it; when it did not, the view is what scrolls, through the history.
    pub fn wheel(&self, lines: i32, at: ViewportPoint) -> bool {
        let mode = *self.term.lock().mode();
        let bytes = if mode.intersects(TermMode::MOUSE_MODE) {
            wheel_reports(lines, at, mode.contains(TermMode::SGR_MOUSE))
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            wheel_arrows(lines, mode.contains(TermMode::APP_CURSOR))
        } else {
            return false;
        };
        if !bytes.is_empty() {
            self.shared.write(bytes);
        }
        true
    }

    /// Sets the colors reported to programs that query the default foreground
    /// and background (OSC 10 and 11), which tools like `vim` use to choose a
    /// light or dark scheme.
    pub fn set_default_colors(&self, foreground: [u8; 3], background: [u8; 3]) {
        let rgb = |[r, g, b]: [u8; 3]| Rgb { r, g, b };
        self.shared
            .set_default_colors(rgb(foreground), rgb(background));
    }

    /// Starts a selection at `point`, replacing any existing one. Nothing is
    /// highlighted until [`update_selection`](Self::update_selection).
    pub fn start_selection(&self, point: ViewportPoint, kind: SelectionKind) {
        let mut term = self.term.lock();
        let point = to_grid_point(&term, point);
        term.selection = Some(Selection::new(selection_type(kind), point, Side::Left));
    }

    /// Extends the selection to `point`, including the cell it is on.
    pub fn update_selection(&self, point: ViewportPoint) {
        let mut term = self.term.lock();
        let point = to_grid_point(&term, point);
        if let Some(selection) = term.selection.as_mut() {
            selection.update(point, Side::Right);
            // Makes both end cells part of the selection whichever way it was dragged.
            selection.include_all();
        }
    }

    /// Drops the selection.
    pub fn clear_selection(&self) {
        self.term.lock().selection = None;
    }

    /// Selects everything: the history and the screen.
    pub fn select_all(&self) {
        let mut term = self.term.lock();
        let first = Point::new(term.topmost_line(), Column(0));
        let last = Point::new(term.bottommost_line(), term.last_column());
        let mut selection = Selection::new(SelectionType::Simple, first, Side::Left);
        selection.update(last, Side::Right);
        term.selection = Some(selection);
    }

    /// Empties the history and the screen above the line the cursor is on,
    /// so the prompt stays where the shell believes it is.
    pub fn clear(&self) {
        let mut term = self.term.lock();
        term.selection = None;
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let grid = term.grid_mut();
        grid.clear_history();
        let cursor_line = grid.cursor.point.line;
        if cursor_line.0 > 0 {
            grid.reset_region(..cursor_line);
        }
        let cursor_row = grid.dropped_lines() + usize::try_from(cursor_line.0).unwrap_or(0);
        lock(&self.tracker).forget_above(cursor_row);
    }

    /// Changes the shape the cursor has until a program asks for another.
    pub fn set_cursor_shape(&self, cursor: CursorShape) {
        self.term
            .lock()
            .set_options(config(self.scrollback, cursor, self.pulls_history));
    }

    /// The selected text, or `None` when nothing is selected.
    pub fn selected_text(&self) -> Option<String> {
        self.term.lock().selection_to_string()
    }

    /// The text between two viewport points, both included, without touching
    /// the selection. The points may be given in either order.
    pub fn text_between(&self, from: ViewportPoint, to: ViewportPoint) -> String {
        let term = self.term.lock();
        let (from, to) = (to_grid_point(&term, from), to_grid_point(&term, to));
        let (start, end) = if from <= to { (from, to) } else { (to, from) };
        term.bounds_to_string(start, end)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Backend::Linked { program, .. } = &self.backend {
            program.close();
        }
        self.stop_loop();
    }
}

/// Starts the shell `options` ask for on a pseudo-terminal, with an I/O loop
/// that feeds `term` and reports through `shared`.
fn start_shell(
    options: &TerminalOptions,
    window_size: WindowSize,
    term: &Arc<FairMutex<Term<Proxy>>>,
    shared: &Arc<Shared>,
    tracker: &Arc<Mutex<Tracker>>,
) -> Result<(EventLoopSender, LoopThread), TerminalError> {
    let (program, mut args) = options::shell_command(options);
    let mut env = HashMap::from([
        ("TERM".to_owned(), "xterm-256color".to_owned()),
        ("COLORTERM".to_owned(), "truecolor".to_owned()),
    ]);
    let nonce = integration::new_nonce();
    if let Some(setup) = nonce
        .as_deref()
        .and_then(|nonce| integrate(options, &args, nonce))
    {
        args = setup.args;
        env.extend(setup.env);
    }
    env.extend(options.env.iter().cloned());
    let pty_options = tty::Options {
        shell: Some(tty::Shell::new(program, args)),
        working_directory: options.working_dir.clone(),
        // The last output of a short-lived command must reach the screen.
        drain_on_exit: true,
        env,
        #[cfg(windows)]
        escape_args: true,
    };
    let pty = tty::new(&pty_options, window_size, 0).map_err(TerminalError::Spawn)?;
    let event_loop = EventLoop::new(term.clone(), Proxy(shared.clone()), pty, true, false)
        .map_err(TerminalError::EventLoop)?
        .with_tap(Box::new(Tap::new(Arc::clone(tracker), nonce)));
    let sender = event_loop.channel();
    shared.set_sender(sender.clone());
    Ok((sender, event_loop.spawn()))
}

/// How the shell `options` start is made to mark its commands, if it is to be.
fn integrate(
    options: &TerminalOptions,
    args: &[String],
    nonce: &str,
) -> Option<integration::Setup> {
    let prompt = options.prompt.filter(|_| options.command.is_none())?;
    let dialect = integration::Dialect::of(&options::shell_program(options))?;
    integration::prepare(
        dialect,
        args,
        prompt,
        &integration::home(),
        std::env::var_os("ZDOTDIR"),
        nonce,
    )
}

fn config(scrollback: usize, cursor: CursorShape, pull_history_on_grow: bool) -> Config {
    Config {
        scrolling_history: scrollback.min(MAX_SCROLLBACK),
        default_cursor_style: CursorStyle {
            shape: cursor.to_vte(),
            blinking: false,
        },
        pull_history_on_grow,
        ..Config::default()
    }
}

fn new_term(
    scrollback: usize,
    cursor: CursorShape,
    pull_history_on_grow: bool,
    columns: u16,
    rows: u16,
    shared: &Arc<Shared>,
) -> Arc<FairMutex<Term<Proxy>>> {
    let config = config(scrollback, cursor, pull_history_on_grow);
    let size = Size {
        columns: usize::from(columns),
        lines: usize::from(rows),
    };
    Arc::new(FairMutex::new(Term::new(
        config,
        &size,
        Proxy(shared.clone()),
    )))
}

fn to_grid_point<T>(term: &Term<T>, point: ViewportPoint) -> Point {
    let last_line = i64::try_from(term.screen_lines()).unwrap_or(i64::MAX) - 1;
    let last_column = i64::try_from(term.columns()).unwrap_or(i64::MAX) - 1;
    let line = i64::from(point.line).clamp(0, last_line);
    let column = i64::from(point.column).clamp(0, last_column);
    let offset = i64::try_from(term.grid().display_offset()).unwrap_or(0);
    Point::new(
        Line(i32::try_from(line - offset).unwrap_or(0)),
        Column(usize::try_from(column).unwrap_or(0)),
    )
}

fn selection_type(kind: SelectionKind) -> SelectionType {
    match kind {
        SelectionKind::Simple => SelectionType::Simple,
        SelectionKind::Word => SelectionType::Semantic,
        SelectionKind::Line => SelectionType::Lines,
    }
}

/// The cell of the grid that `point` names, kept inside the history and the screen.
fn row_point<T>(term: &Term<T>, point: RowPoint) -> Point {
    let grid = term.grid();
    let history = grid.history_size();
    let row = point.row.min(history + grid.screen_lines() - 1);
    Point::new(
        Line(i32::try_from(row).unwrap_or(i32::MAX) - i32::try_from(history).unwrap_or(0)),
        Column(point.column.min(grid.columns() - 1)),
    )
}

/// The reports of the mouse for `lines` turns of the wheel, upwards when positive, at `at`:
/// buttons 64 and 65, as `xterm` has them, in the form the program asked for.
fn wheel_reports(lines: i32, at: ViewportPoint, sgr: bool) -> Vec<u8> {
    let button: u8 = if lines > 0 { 64 } else { 65 };
    let column = u32::try_from(at.column.max(0)).unwrap_or(0) + 1;
    let row = u32::try_from(at.line.max(0)).unwrap_or(0) + 1;
    let mut bytes = Vec::new();
    for _ in 0..lines.unsigned_abs().min(MAX_WHEEL_STEPS) {
        if sgr {
            bytes.extend_from_slice(format!("\x1b[<{button};{column};{row}M").as_bytes());
        } else if let (Ok(column), Ok(row)) = (u8::try_from(column + 32), u8::try_from(row + 32)) {
            // The plain form has one byte for each number, so it ends at the 223rd cell.
            bytes.extend_from_slice(&[0x1b, b'[', b'M', button + 32, column, row]);
        }
    }
    bytes
}

/// The arrow keys that turn the wheel into for a program that keeps the whole screen.
fn wheel_arrows(lines: i32, application: bool) -> Vec<u8> {
    let key: &[u8] = match (lines > 0, application) {
        (true, false) => b"\x1b[A",
        (true, true) => b"\x1bOA",
        (false, false) => b"\x1b[B",
        (false, true) => b"\x1bOB",
    };
    key.repeat(lines.unsigned_abs().min(MAX_WHEEL_STEPS) as usize)
}

fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
    if !bracketed {
        return normalized.into_bytes();
    }
    // An embedded ESC could end the bracket early and make the rest of the
    // paste run as typed commands.
    let safe = normalized.replace('\x1b', "");
    let mut out = Vec::with_capacity(safe.len() + 12);
    out.extend_from_slice(b"\x1b[200~");
    out.extend_from_slice(safe.as_bytes());
    out.extend_from_slice(b"\x1b[201~");
    out
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;
    use std::sync::mpsc;

    use super::*;
    use crate::snapshot::{CursorShape, Run, TermColor};

    fn feed_text(rows: u16, columns: u16, input: &str) -> (Terminal, Snapshot) {
        let terminal = Terminal::headless(columns, rows);
        terminal.feed(input.as_bytes());
        let snapshot = terminal.snapshot();
        (terminal, snapshot)
    }

    fn run_at(snapshot: &Snapshot, line: usize, column: u16) -> &Run {
        snapshot.cells[line]
            .runs
            .iter()
            .find(|run| run.column == column)
            .unwrap_or_else(|| panic!("no run at line {line} column {column}: {snapshot:#?}"))
    }

    #[test]
    fn plain_text_lands_on_the_screen_and_moves_the_cursor() {
        let (_, snapshot) = feed_text(5, 20, "hello\r\nworld");

        assert_eq!(snapshot.columns, 20);
        assert_eq!(snapshot.rows, 5);
        assert_eq!(snapshot.cells.len(), 5);
        assert_eq!(snapshot.text(), "hello\nworld\n\n\n");
        let cursor = snapshot.cursor.expect("cursor visible");
        assert_eq!((cursor.line, cursor.column), (1, 5));
        assert_eq!(cursor.shape, CursorShape::Block);
    }

    #[test]
    fn blank_default_cells_produce_no_runs() {
        let (_, snapshot) = feed_text(3, 10, "ab");

        assert_eq!(snapshot.cells[0].runs.len(), 1);
        assert_eq!(snapshot.cells[1].runs, Vec::new());
    }

    #[test]
    fn sgr_named_colors_and_attributes() {
        let (_, snapshot) = feed_text(2, 40, "\x1b[31mred\x1b[0m \x1b[1;4;3;9;2mattr\x1b[0m");

        let red = run_at(&snapshot, 0, 0);
        assert_eq!(red.text, "red");
        assert_eq!(red.fg, TermColor::Named(1));
        assert_eq!(red.bg, TermColor::DefaultBackground);
        assert!(!red.bold);

        let attr = run_at(&snapshot, 0, 4);
        assert_eq!(attr.text, "attr");
        assert_eq!(attr.fg, TermColor::DefaultForeground);
        assert!(attr.bold && attr.underline && attr.italic && attr.strikethrough && attr.dim);
    }

    #[test]
    fn sgr_bright_indexed_and_truecolor() {
        let input = "\x1b[92ma\x1b[0m\x1b[38;5;200mb\x1b[0m\x1b[38;5;5mc\x1b[0m\
                     \x1b[38;2;10;20;30;48;2;40;50;60md\x1b[0m\x1b[44me";
        let (_, snapshot) = feed_text(2, 40, input);

        assert_eq!(run_at(&snapshot, 0, 0).fg, TermColor::Named(10));
        assert_eq!(run_at(&snapshot, 0, 1).fg, TermColor::Indexed(200));
        // Palette entries below 16 are the ANSI colors by another route.
        assert_eq!(run_at(&snapshot, 0, 2).fg, TermColor::Named(5));
        let truecolor = run_at(&snapshot, 0, 3);
        assert_eq!(truecolor.fg, TermColor::Rgb(10, 20, 30));
        assert_eq!(truecolor.bg, TermColor::Rgb(40, 50, 60));
        assert_eq!(run_at(&snapshot, 0, 4).bg, TermColor::Named(4));
    }

    #[test]
    fn reverse_video_swaps_the_resolved_colors() {
        let (_, snapshot) = feed_text(2, 40, "\x1b[7mdef\x1b[0m \x1b[31;44;7mclr");

        let default = run_at(&snapshot, 0, 0);
        assert_eq!(default.fg, TermColor::DefaultBackground);
        assert_eq!(default.bg, TermColor::DefaultForeground);
        assert!(default.inverse);

        let colored = run_at(&snapshot, 0, 4);
        assert_eq!(colored.fg, TermColor::Named(4));
        assert_eq!(colored.bg, TermColor::Named(1));
    }

    #[test]
    fn same_style_cells_merge_and_style_changes_split() {
        let (_, snapshot) = feed_text(2, 40, "ab\x1b[32mcd\x1b[0mef");

        let texts: Vec<_> = snapshot.cells[0]
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect();
        assert_eq!(texts, ["ab", "cd", "ef"]);
        let columns: Vec<_> = snapshot.cells[0]
            .runs
            .iter()
            .map(|run| run.column)
            .collect();
        assert_eq!(columns, [0, 2, 4]);
    }

    #[test]
    fn colored_blank_cells_still_paint_a_background() {
        let (_, snapshot) = feed_text(2, 20, "\x1b[44m   \x1b[0mx");

        let blank = run_at(&snapshot, 0, 0);
        assert_eq!(blank.text, "   ");
        assert_eq!(blank.bg, TermColor::Named(4));
        assert_eq!(run_at(&snapshot, 0, 3).text, "x");
    }

    #[test]
    fn wide_characters_get_their_own_run_and_keep_columns_aligned() {
        let (_, snapshot) = feed_text(2, 20, "a\u{4f60}b");

        let runs = &snapshot.cells[0].runs;
        let summary: Vec<_> = runs
            .iter()
            .map(|run| (run.column, run.width, run.wide))
            .collect();
        assert_eq!(summary, [(0, 1, false), (1, 2, true), (3, 1, false)]);
        assert_eq!(runs[1].text, "\u{4f60}");
        assert_eq!(snapshot.text().lines().next(), Some("a\u{4f60}b"));
        // The cursor sits after the three cells (four columns).
        assert_eq!(snapshot.cursor.expect("cursor").column, 4);
    }

    #[test]
    fn hidden_text_is_not_exposed() {
        let (_, snapshot) = feed_text(2, 20, "\x1b[8msecret\x1b[0m!");

        assert!(!snapshot.text().contains("secret"));
        assert!(snapshot.text().contains('!'));
    }

    #[test]
    fn cursor_can_be_hidden_and_changes_shape() {
        let terminal = Terminal::headless(20, 3);

        terminal.feed(b"\x1b[?25l");
        assert_eq!(terminal.snapshot().cursor, None);

        terminal.feed(b"\x1b[?25h\x1b[6 q");
        assert_eq!(
            terminal.snapshot().cursor.expect("cursor").shape,
            CursorShape::Beam
        );
    }

    #[test]
    fn programs_that_set_palette_colors_are_honored() {
        let (_, snapshot) = feed_text(2, 20, "\x1b]4;1;rgb:ff/80/00\x07\x1b[31mx");

        assert_eq!(run_at(&snapshot, 0, 0).fg, TermColor::Rgb(0xff, 0x80, 0x00));
    }

    #[test]
    fn scrollback_scrolls_and_hides_the_cursor() {
        let terminal = Terminal::headless(20, 10);
        let mut input = String::new();
        for line in 1..=200 {
            let _ = write!(input, "line{line}\r\n");
        }
        terminal.feed(input.as_bytes());

        let live = terminal.snapshot();
        assert_eq!(live.display_offset, 0);
        assert!(live.history_size >= 190);
        assert!(live.cursor.is_some());
        assert!(live.text().contains("line200"));

        terminal.scroll(5);
        let back = terminal.snapshot();
        assert_eq!(back.display_offset, 5);
        assert_eq!(back.cursor, None);
        assert!(!back.text().contains("line200"));
        assert_eq!(back.text().lines().next(), Some("line187"));

        terminal.scroll(-2);
        assert_eq!(terminal.snapshot().display_offset, 3);

        terminal.scroll(1_000_000);
        assert_eq!(terminal.snapshot().display_offset, live.history_size);

        terminal.scroll_to_bottom();
        assert_eq!(terminal.snapshot().display_offset, 0);
    }

    #[test]
    fn typing_returns_to_the_live_output() {
        let terminal = Terminal::headless(20, 5);
        terminal.feed("x\r\n".repeat(30).as_bytes());
        terminal.scroll(10);

        terminal.write(b"a");

        assert_eq!(terminal.snapshot().display_offset, 0);
        assert_eq!(terminal.take_output(), b"a");
    }

    #[test]
    fn resize_changes_the_grid_and_keeps_content() {
        let terminal = Terminal::headless(20, 5);
        terminal.feed(b"keep");

        terminal.resize(40, 12, 9, 18);

        let snapshot = terminal.snapshot();
        assert_eq!((snapshot.columns, snapshot.rows), (40, 12));
        assert_eq!(snapshot.cells.len(), 12);
        assert!(snapshot.text().starts_with("keep"));
    }

    #[test]
    fn resize_clamps_degenerate_sizes() {
        let terminal = Terminal::headless(20, 5);

        terminal.resize(0, 0, 0, 0);

        let snapshot = terminal.snapshot();
        assert_eq!((snapshot.columns, snapshot.rows), (MIN_COLUMNS, MIN_ROWS));
    }

    #[test]
    fn paste_without_bracketed_mode_only_normalizes_newlines() {
        let terminal = Terminal::headless(20, 5);

        terminal.paste("a\nb\r\nc");

        assert_eq!(terminal.take_output(), b"a\rb\rc");
    }

    #[test]
    fn paste_in_bracketed_mode_is_wrapped_and_stripped_of_escapes() {
        let terminal = Terminal::headless(20, 5);
        terminal.feed(b"\x1b[?2004h");

        terminal.paste("a\nb\x1b[201~evil");

        assert_eq!(terminal.take_output(), b"\x1b[200~a\rb[201~evil\x1b[201~");

        terminal.feed(b"\x1b[?2004l");
        terminal.paste("x");
        assert_eq!(terminal.take_output(), b"x");
    }

    #[test]
    fn application_cursor_mode_changes_arrow_encoding() {
        let terminal = Terminal::headless(20, 5);
        let none = Modifiers::default();
        assert_eq!(terminal.encode_key(Key::Up, none), Some(b"\x1b[A".to_vec()));

        terminal.feed(b"\x1b[?1h");
        assert_eq!(terminal.encode_key(Key::Up, none), Some(b"\x1bOA".to_vec()));
        assert!(terminal.key_mode().application_cursor);

        terminal.feed(b"\x1b[?1l");
        assert_eq!(terminal.encode_key(Key::Up, none), Some(b"\x1b[A".to_vec()));
    }

    #[test]
    fn mouse_mode_follows_the_program() {
        let terminal = Terminal::headless(20, 5);
        assert!(!terminal.mouse_mode());

        terminal.feed(b"\x1b[?1000h");
        assert!(terminal.mouse_mode());

        terminal.feed(b"\x1b[?1000l");
        assert!(!terminal.mouse_mode());
    }

    #[test]
    fn the_wheel_goes_to_a_program_that_has_the_whole_screen_as_arrow_keys() {
        let terminal = Terminal::headless(20, 5);
        let at = ViewportPoint::new(2, 3);
        // The history of the shell is scrolled, not the program's.
        assert!(!terminal.wheel(3, at));
        assert!(!terminal.alternate_screen());

        terminal.feed(b"\x1b[?1049h");
        assert!(terminal.alternate_screen());
        assert!(terminal.wheel(2, at));
        assert_eq!(terminal.take_output(), b"\x1b[A\x1b[A");
        assert!(terminal.wheel(-1, at));
        assert_eq!(terminal.take_output(), b"\x1b[B");

        // A program that uses the application keys is sent those.
        terminal.feed(b"\x1b[?1h");
        assert!(terminal.wheel(1, at));
        assert_eq!(terminal.take_output(), b"\x1bOA");

        // And not at all one that turned the wheel into keys off.
        terminal.feed(b"\x1b[?1007l");
        assert!(!terminal.wheel(1, at));
        assert_eq!(terminal.take_output(), Vec::<u8>::new());

        // A turn of many steps is not a flood.
        terminal.feed(b"\x1b[?1007h");
        assert!(terminal.wheel(1_000_000, at));
        assert_eq!(terminal.take_output().len(), 30 * 3);
    }

    #[test]
    fn the_wheel_is_reported_to_a_program_that_asked_for_the_mouse() {
        let terminal = Terminal::headless(20, 5);
        let at = ViewportPoint::new(2, 3);

        terminal.feed(b"\x1b[?1000h\x1b[?1006h");
        assert!(terminal.wheel(1, at));
        assert_eq!(terminal.take_output(), b"\x1b[<64;4;3M");
        assert!(terminal.wheel(-2, at));
        assert_eq!(terminal.take_output(), b"\x1b[<65;4;3M\x1b[<65;4;3M");

        // Without the form of numbers, a byte each, from 32.
        terminal.feed(b"\x1b[?1006l");
        assert!(terminal.wheel(1, at));
        assert_eq!(terminal.take_output(), [0x1b, b'[', b'M', 96, 36, 35]);

        // The wheel is the view's again once the program lets the mouse go.
        terminal.feed(b"\x1b[?1000l");
        assert!(!terminal.wheel(1, at));
    }
    #[test]
    fn simple_selection_extracts_text_and_reports_spans() {
        let terminal = Terminal::headless(20, 5);
        terminal.feed(b"hello world\r\nsecond line");

        terminal.start_selection(ViewportPoint::new(0, 0), SelectionKind::Simple);
        assert_eq!(terminal.selected_text(), None);
        assert_eq!(terminal.snapshot().selection, Vec::new());

        terminal.update_selection(ViewportPoint::new(0, 4));
        assert_eq!(terminal.selected_text().as_deref(), Some("hello"));
        let spans = terminal.snapshot().selection;
        assert_eq!(spans.len(), 1);
        assert_eq!(
            (spans[0].line, spans[0].start_column, spans[0].end_column),
            (0, 0, 4)
        );

        terminal.update_selection(ViewportPoint::new(1, 5));
        assert_eq!(
            terminal.selected_text().as_deref(),
            Some("hello world\nsecond")
        );
        let spans = terminal.snapshot().selection;
        assert_eq!(spans.len(), 2);
        assert_eq!((spans[0].start_column, spans[0].end_column), (0, 19));
        assert_eq!(
            (spans[1].line, spans[1].start_column, spans[1].end_column),
            (1, 0, 5)
        );

        terminal.clear_selection();
        assert_eq!(terminal.selected_text(), None);
        assert_eq!(terminal.snapshot().selection, Vec::new());
    }

    #[test]
    fn selection_dragged_backwards_includes_both_end_cells() {
        let terminal = Terminal::headless(20, 5);
        terminal.feed(b"hello world");

        terminal.start_selection(ViewportPoint::new(0, 10), SelectionKind::Simple);
        terminal.update_selection(ViewportPoint::new(0, 6));

        assert_eq!(terminal.selected_text().as_deref(), Some("world"));
    }

    #[test]
    fn word_and_line_selection_expand_to_boundaries() {
        let terminal = Terminal::headless(30, 5);
        terminal.feed(b"hello world\r\nsecond line");

        terminal.start_selection(ViewportPoint::new(0, 8), SelectionKind::Word);
        terminal.update_selection(ViewportPoint::new(0, 8));
        assert_eq!(terminal.selected_text().as_deref(), Some("world"));

        terminal.start_selection(ViewportPoint::new(1, 3), SelectionKind::Line);
        terminal.update_selection(ViewportPoint::new(1, 3));
        assert_eq!(terminal.selected_text().as_deref(), Some("second line\n"));
    }

    #[test]
    fn selection_points_outside_the_viewport_are_clamped() {
        let terminal = Terminal::headless(10, 3);
        terminal.feed(b"abc");

        terminal.start_selection(ViewportPoint::new(-5, -5), SelectionKind::Simple);
        terminal.update_selection(ViewportPoint::new(0, 2));

        assert_eq!(terminal.selected_text().as_deref(), Some("abc"));
    }

    #[test]
    fn selection_spans_keep_wide_characters_whole() {
        let terminal = Terminal::headless(10, 3);
        terminal.feed("a\u{4f60}b".as_bytes());

        // Column 2 is the right half of the wide character.
        terminal.start_selection(ViewportPoint::new(0, 2), SelectionKind::Simple);
        terminal.update_selection(ViewportPoint::new(0, 2));

        let spans = terminal.snapshot().selection;
        assert_eq!((spans[0].start_column, spans[0].end_column), (1, 2));
        assert_eq!(terminal.selected_text().as_deref(), Some("\u{4f60}"));
    }

    #[test]
    fn text_between_reads_a_range_in_any_order() {
        let terminal = Terminal::headless(20, 5);
        terminal.feed(b"hello world");

        let forward = terminal.text_between(ViewportPoint::new(0, 0), ViewportPoint::new(0, 4));
        let backward = terminal.text_between(ViewportPoint::new(0, 4), ViewportPoint::new(0, 0));

        assert_eq!(forward, "hello");
        assert_eq!(backward, "hello");
        assert_eq!(terminal.selected_text(), None);
    }

    #[test]
    fn selection_follows_the_scrolled_view() {
        let terminal = Terminal::headless(20, 4);
        terminal.feed("l1\r\nl2\r\nl3\r\nl4\r\nl5\r\nl6".as_bytes());
        terminal.scroll(2);

        terminal.start_selection(ViewportPoint::new(0, 0), SelectionKind::Simple);
        terminal.update_selection(ViewportPoint::new(0, 1));

        assert_eq!(terminal.selected_text().as_deref(), Some("l1"));
    }

    #[test]
    fn title_is_tracked_and_reported() {
        let (tx, rx) = mpsc::channel();
        let terminal = Terminal::headless_with_events(20, 5, move |event| {
            let _ = tx.send(event);
        });
        assert_eq!(terminal.title(), None);

        // Pushing the (unset) title first gives the pop below something to restore.
        terminal.feed(b"\x1b[22t\x1b]0;my title\x07");
        assert_eq!(terminal.title().as_deref(), Some("my title"));
        assert_eq!(
            rx.try_recv(),
            Ok(TerminalEvent::Title("my title".to_owned()))
        );

        terminal.feed(b"\x1b[23t");
        assert_eq!(terminal.title(), None);
        assert_eq!(rx.try_recv(), Ok(TerminalEvent::ResetTitle));
    }

    #[test]
    fn bell_and_clipboard_store_become_events() {
        let (tx, rx) = mpsc::channel();
        let terminal = Terminal::headless_with_events(20, 5, move |event| {
            let _ = tx.send(event);
        });

        terminal.feed(b"\x07\x1b]52;c;aGVsbG8=\x07");

        assert_eq!(rx.try_recv(), Ok(TerminalEvent::Bell));
        assert_eq!(
            rx.try_recv(),
            Ok(TerminalEvent::ClipboardStore("hello".to_owned()))
        );
    }

    #[test]
    fn device_status_and_cursor_position_reports_are_answered() {
        let terminal = Terminal::headless(20, 5);

        terminal.feed(b"ab\r\ncd\x1b[5n\x1b[6n");

        assert_eq!(terminal.take_output(), b"\x1b[0n\x1b[2;3R");
    }

    #[test]
    fn color_queries_report_the_configured_defaults() {
        let terminal = Terminal::headless(20, 5);
        terminal.set_default_colors([0xaa, 0xbb, 0xcc], [0x10, 0x20, 0x30]);

        terminal.feed(b"\x1b]10;?\x07\x1b]11;?\x07");

        let reply = String::from_utf8(terminal.take_output()).expect("utf8");
        assert!(reply.contains("rgb:aaaa/bbbb/cccc"), "{reply:?}");
        assert!(reply.contains("rgb:1010/2020/3030"), "{reply:?}");
    }

    #[test]
    fn text_area_size_query_uses_the_reported_cell_size() {
        let terminal = Terminal::headless(20, 5);
        terminal.resize(20, 5, 10, 20);

        terminal.feed(b"\x1b[14t\x1b[18t");

        assert_eq!(terminal.take_output(), b"\x1b[4;100;200t\x1b[8;5;20t");
    }

    #[test]
    fn wakeups_are_coalesced_until_the_next_snapshot() {
        use alacritty_terminal::event::EventListener;

        let (tx, rx) = mpsc::channel();
        let terminal = Terminal::headless_with_events(20, 5, move |event| {
            let _ = tx.send(event);
        });
        let proxy = Proxy(terminal.shared.clone());

        proxy.send_event(alacritty_terminal::event::Event::Wakeup);
        proxy.send_event(alacritty_terminal::event::Event::Wakeup);
        assert_eq!(rx.try_recv(), Ok(TerminalEvent::Wakeup));
        assert!(rx.try_recv().is_err());

        let _ = terminal.snapshot();
        proxy.send_event(alacritty_terminal::event::Event::Wakeup);
        assert_eq!(rx.try_recv(), Ok(TerminalEvent::Wakeup));
    }

    #[test]
    fn exit_event_reports_the_status_once() {
        use alacritty_terminal::event::{Event, EventListener};

        let (tx, rx) = mpsc::channel();
        let terminal = Terminal::headless_with_events(20, 5, move |event| {
            let _ = tx.send(event);
        });
        let proxy = Proxy(terminal.shared.clone());
        assert_eq!(terminal.process_exited(), None);

        proxy.send_event(Event::Exit);
        proxy.send_event(Event::Exit);

        assert_eq!(rx.try_recv(), Ok(TerminalEvent::Exited(None)));
        assert!(rx.try_recv().is_err());
        assert_eq!(terminal.process_exited(), Some(-1));
    }

    #[test]
    fn feed_and_take_output_are_inert_on_nothing_to_do() {
        let terminal = Terminal::headless(20, 5);

        assert_eq!(terminal.take_output(), Vec::<u8>::new());
        terminal.feed(b"");
        assert_eq!(terminal.snapshot().text(), "\n\n\n\n");
    }

    #[test]
    fn lines_are_read_as_text_from_history_and_view() {
        let terminal = Terminal::headless(20, 3);
        terminal.feed(b"one\r\ntwo\r\nthree\r\nfour");

        let all: Vec<_> = terminal
            .cell_lines()
            .iter()
            .map(|line| line.text().to_owned())
            .collect();
        assert_eq!(all, ["one", "two", "three", "four"]);

        let top = |terminal: &Terminal| terminal.viewport_line(0).map(|l| l.text().to_owned());
        assert_eq!(top(&terminal).as_deref(), Some("two"));
        terminal.scroll(1);
        assert_eq!(top(&terminal).as_deref(), Some("one"));
        assert!(terminal.viewport_line(3).is_none());
    }

    #[test]
    fn revealing_a_row_scrolls_only_when_it_is_out_of_view() {
        let terminal = Terminal::headless(20, 4);
        let mut input = String::new();
        for line in 0..100 {
            let _ = write!(input, "l{line}\r\n");
        }
        terminal.feed(input.as_bytes());
        let offset = |terminal: &Terminal| terminal.snapshot().display_offset;
        let history = terminal.snapshot().history_size;
        assert_eq!(offset(&terminal), 0);

        // Already on the screen: nothing moves.
        terminal.reveal_row(history + 1);
        assert_eq!(offset(&terminal), 0);

        // Far up: the row lands near the middle of the view.
        terminal.reveal_row(10);
        let top = history - offset(&terminal);
        assert_eq!(terminal.top_row(), top);
        assert!((top..top + 4).contains(&10), "{top}");
        assert_eq!(terminal.snapshot().text().lines().next(), Some("l8"));

        // The first row, and one past the end, stay within the history.
        terminal.reveal_row(0);
        assert_eq!(offset(&terminal), history);
        terminal.reveal_row(usize::MAX / 2);
        assert_eq!(offset(&terminal), 0);
    }

    #[test]
    fn select_all_covers_the_history_and_the_screen() {
        let terminal = Terminal::headless(10, 2);
        terminal.feed(b"one\r\ntwo\r\nthree");

        terminal.select_all();

        let text = terminal.selected_text().expect("a selection");
        assert!(text.starts_with("one\ntwo\nthree"), "{text:?}");
    }

    #[test]
    fn clear_drops_the_history_and_the_lines_above_the_cursor() {
        let terminal = Terminal::headless(10, 3);
        terminal.feed(b"a\r\nb\r\nc\r\nd\r\ne");
        assert!(terminal.snapshot().history_size > 0);

        terminal.clear();

        let snapshot = terminal.snapshot();
        assert_eq!(snapshot.history_size, 0);
        assert_eq!(snapshot.text(), "\n\ne");
        assert_eq!(snapshot.cursor.expect("cursor").line, 2);
    }

    #[test]
    fn clear_leaves_full_screen_programs_alone() {
        let terminal = Terminal::headless(10, 3);
        terminal.feed(b"\x1b[?1049hmenu");

        terminal.clear();

        assert_eq!(terminal.snapshot().text().lines().next(), Some("menu"));
    }

    #[test]
    fn the_cursor_shape_is_a_default_that_programs_override() {
        let terminal = Terminal::headless(10, 3);
        let shape = |terminal: &Terminal| terminal.snapshot().cursor.expect("cursor").shape;
        assert_eq!(shape(&terminal), CursorShape::Block);

        terminal.set_cursor_shape(CursorShape::Beam);
        assert_eq!(shape(&terminal), CursorShape::Beam);

        terminal.feed(b"\x1b[4 q");
        terminal.set_cursor_shape(CursorShape::Block);
        assert_eq!(shape(&terminal), CursorShape::Underline);
    }

    /// A terminal that keeps `history` lines and does not bring them back when it grows, as one
    /// of a pseudoconsole does.
    fn anchored(history: usize, rows: u16) -> Terminal {
        let terminal = Terminal::headless(12, rows);
        terminal
            .term
            .lock()
            .set_options(config(history, CursorShape::Block, false));
        terminal
    }

    /// Every line from the oldest kept, and how many lines left before it.
    fn lines_and_dropped(terminal: &Terminal) -> (Vec<String>, usize) {
        let lines = terminal
            .cell_lines()
            .iter()
            .map(|line| line.text().to_owned())
            .collect();
        (lines, terminal.term.lock().grid().dropped_lines())
    }

    #[test]
    fn a_terminal_that_does_not_pull_history_keeps_its_lines_when_it_grows() {
        for history in [100, 8] {
            let terminal = anchored(history, 4);
            let mut input = String::new();
            for line in 0..30 {
                let _ = write!(input, "line{line}\r\n");
            }
            terminal.feed(input.as_bytes());
            let (before, dropped) = lines_and_dropped(&terminal);
            let cursor = terminal.term.lock().grid().cursor.point.line.0;

            for rows in [5, 9, 40] {
                terminal.resize(12, rows, 8, 16);
                let (after, now_dropped) = lines_and_dropped(&terminal);

                assert_eq!(now_dropped, dropped, "history {history}, {rows} rows");
                assert_eq!(
                    after[..before.len()],
                    before[..],
                    "history {history}, {rows} rows"
                );
                assert!(after[before.len()..].iter().all(String::is_empty));
                assert_eq!(terminal.term.lock().grid().cursor.point.line.0, cursor);
            }
        }
    }

    #[test]
    fn a_terminal_that_pulls_history_shows_the_lines_that_come_back() {
        let terminal = Terminal::headless(12, 4);
        let mut input = String::new();
        for line in 0..30 {
            let _ = write!(input, "line{line}\r\n");
        }
        terminal.feed(input.as_bytes());

        terminal.resize(12, 9, 8, 16);

        let top = terminal.viewport_line(0).expect("the first line");
        assert_eq!(top.text(), "line22");
    }
    #[test]
    fn history_is_capped() {
        assert_eq!(config(7, CursorShape::Block, true).scrolling_history, 7);
        assert_eq!(
            config(usize::MAX, CursorShape::Block, true).scrolling_history,
            MAX_SCROLLBACK
        );
    }

    #[test]
    fn paste_bytes_table() {
        assert_eq!(paste_bytes("a\nb", false), b"a\rb");
        assert_eq!(paste_bytes("a\r\nb\rc", false), b"a\rb\rc");
        assert_eq!(paste_bytes("", true), b"\x1b[200~\x1b[201~");
    }

    /// A program that records what the terminal tells it.
    #[derive(Default)]
    struct Recorder {
        sent: Mutex<Vec<u8>>,
        sizes: Mutex<Vec<(u16, u16)>>,
        closed: std::sync::atomic::AtomicUsize,
    }

    impl Program for Recorder {
        fn send(&self, bytes: &[u8]) {
            self.sent.lock().unwrap().extend_from_slice(bytes);
        }

        fn resize(&self, columns: u16, rows: u16) {
            self.sizes.lock().unwrap().push((columns, rows));
        }

        fn close(&self) {
            self.closed
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn linked() -> (
        Terminal,
        Feeder,
        Arc<Recorder>,
        mpsc::Receiver<TerminalEvent>,
    ) {
        let program = Arc::new(Recorder::default());
        let (events, received) = mpsc::channel();
        let (terminal, feeder) = Terminal::linked(
            &TerminalOptions {
                columns: 20,
                rows: 4,
                ..TerminalOptions::default()
            },
            Arc::clone(&program) as Arc<dyn Program>,
            move |event| {
                let _ = events.send(event);
            },
        );
        (terminal, feeder, program, received)
    }

    #[test]
    fn what_a_linked_program_prints_is_shown_and_what_is_typed_goes_to_it() {
        let (terminal, feeder, program, _events) = linked();
        assert!(terminal.is_linked());

        feeder.feed(b"hello\r\nworld");
        let screen = terminal.snapshot().text();
        assert!(
            screen.contains("hello") && screen.contains("world"),
            "{screen}"
        );

        terminal.write(b"ls\r");
        terminal.paste("a\nb");
        assert_eq!(*program.sent.lock().unwrap(), b"ls\ra\rb");

        // What the program asks the terminal comes back to the program.
        program.sent.lock().unwrap().clear();
        feeder.feed(b"\x1b[6n");
        assert_eq!(*program.sent.lock().unwrap(), b"\x1b[2;6R");
    }

    #[test]
    fn a_linked_program_is_told_the_size_and_closed_once() {
        let (mut terminal, _feeder, program, events) = linked();
        terminal.resize(100, 30, 8, 16);
        terminal.resize(100, 30, 8, 16);
        assert_eq!(*program.sizes.lock().unwrap(), [(100, 30)]);

        terminal.kill();
        terminal.kill();
        assert_eq!(events_of(&events), [TerminalEvent::Exited(None)]);
        assert_eq!(terminal.process_exited(), Some(-1));
        drop(terminal);
        // Closing it again is harmless for the program, which is already ended.
        assert!(program.closed.load(std::sync::atomic::Ordering::SeqCst) >= 1);
    }

    #[test]
    fn a_linked_program_that_ends_by_itself_is_reported_with_its_code() {
        let (terminal, feeder, _program, events) = linked();
        feeder.feed(b"done");
        feeder.exited(Some(3));
        feeder.exited(Some(4));
        assert_eq!(terminal.process_exited(), Some(3));
        assert!(
            events_of(&events).contains(&TerminalEvent::Exited(Some(3))),
            "the end is reported"
        );
        assert!(terminal.snapshot().text().contains("done"));
    }

    fn events_of(events: &mpsc::Receiver<TerminalEvent>) -> Vec<TerminalEvent> {
        events
            .try_iter()
            .filter(|event| matches!(event, TerminalEvent::Exited(_)))
            .collect()
    }
}
