use alacritty_terminal::grid::{Dimensions, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::selection::SelectionRange;
use alacritty_terminal::term::Term;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, CursorShape as VteCursorShape, NamedColor};

/// A color as the terminal program asked for it. The UI resolves the palette
/// entries against its theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermColor {
    /// The theme's terminal foreground.
    DefaultForeground,
    /// The theme's terminal background.
    DefaultBackground,
    /// One of the 16 ANSI colors: 0 to 7 normal, 8 to 15 bright.
    Named(u8),
    /// An entry of the 256-color palette, 16 to 255.
    Indexed(u8),
    /// A 24-bit color.
    Rgb(u8, u8, u8),
}

/// A stretch of cells on one line that share a style.
///
/// Cells that would paint nothing (blank, default background, no line
/// decoration) are left out; runs carry their own column, so gaps are fine.
// One flag per attribute is the shape a renderer wants to read.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// Column of the first cell.
    pub column: u16,
    /// Number of cells covered. Equals the character count except for a wide
    /// character, which covers two.
    pub width: u16,
    /// The text, one `char` per cell (plus combining marks). Blank cells are
    /// spaces, so drawing the text from `column` keeps everything aligned.
    pub text: String,
    /// Foreground, with reverse video already applied.
    pub fg: TermColor,
    /// Background, with reverse video already applied.
    pub bg: TermColor,
    /// Bold weight.
    pub bold: bool,
    /// Italic slant.
    pub italic: bool,
    /// Any kind of underline.
    pub underline: bool,
    /// Strike-through.
    pub strikethrough: bool,
    /// Reverse video was on. `fg` and `bg` are already swapped; this is only
    /// informational.
    pub inverse: bool,
    /// Faint intensity.
    pub dim: bool,
    /// The run is a single double-width character. Wide characters always get
    /// their own run so the cells after them start at the right column.
    pub wide: bool,
}

/// The runs of one screen line, left to right.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotLine {
    /// Runs in increasing column order. Empty for a blank line.
    pub runs: Vec<Run>,
}

/// How the cursor is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    /// A filled cell.
    Block,
    /// A line under the cell.
    Underline,
    /// A vertical bar at the left of the cell.
    Beam,
    /// An outlined cell.
    HollowBlock,
}

impl CursorShape {
    pub(crate) fn to_vte(self) -> VteCursorShape {
        match self {
            Self::Block => VteCursorShape::Block,
            Self::Underline => VteCursorShape::Underline,
            Self::Beam => VteCursorShape::Beam,
            Self::HollowBlock => VteCursorShape::HollowBlock,
        }
    }
}

/// Where the cursor is, relative to the viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotCursor {
    /// Shape requested by the program.
    pub shape: CursorShape,
    /// Line, 0 at the top of the viewport.
    pub line: u16,
    /// Column of the cell (the left one for a wide character).
    pub column: u16,
    /// The cell under the cursor is a double-width character.
    pub wide: bool,
    /// The program asked for a blinking cursor.
    pub blinking: bool,
}

/// Selected cells of one viewport line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionSpan {
    /// Line, 0 at the top of the viewport.
    pub line: u16,
    /// First selected column.
    pub start_column: u16,
    /// Last selected column, inclusive.
    pub end_column: u16,
}

/// Everything needed to draw one frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// Width in cells.
    pub columns: u16,
    /// Height in cells.
    pub rows: u16,
    /// The cursor, or `None` when the program hid it or the view is scrolled
    /// back into the history.
    pub cursor: Option<SnapshotCursor>,
    /// Lines scrolled back from the bottom; 0 follows the live output.
    pub display_offset: usize,
    /// Lines of history above the screen (the scroll range).
    pub history_size: usize,
    /// One entry per viewport line, `rows` in total.
    pub cells: Vec<SnapshotLine>,
    /// Selected cells per line, only for lines that have some.
    pub selection: Vec<SelectionSpan>,
}

impl Snapshot {
    /// The visible text, one line per row with trailing blanks trimmed.
    /// Handy for tests and previews.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (index, line) in self.cells.iter().enumerate() {
            if index > 0 {
                out.push('\n');
            }
            let line_start = out.len();
            let mut column = 0;
            for run in &line.runs {
                let column_of_run = usize::from(run.column);
                for _ in column..column_of_run {
                    out.push(' ');
                }
                out.push_str(&run.text);
                column = column_of_run + usize::from(run.width);
            }
            let trimmed = out[line_start..].trim_end().len();
            out.truncate(line_start + trimmed);
        }
        out
    }
}

pub(crate) fn to_u16(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

fn to_i32(value: usize) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

pub(crate) fn build<T>(term: &Term<T>) -> Snapshot {
    let grid = term.grid();
    let display_offset = grid.display_offset();
    let mut snapshot = window(term, -to_i32(display_offset), grid.screen_lines());
    // The cursor is not shown while the view is back in the history.
    if display_offset > 0 {
        snapshot.cursor = None;
    }
    snapshot
}

/// `rows` lines from grid line `top` on, which is negative for those of the history.
pub(crate) fn window<T>(term: &Term<T>, top: i32, rows: usize) -> Snapshot {
    let grid = term.grid();
    let columns = grid.columns();
    let colors = term.colors();
    let last = grid.screen_lines() - 1;
    let blank = SnapshotLine::default();

    let cells = (0..rows)
        .map(|row| {
            let line = Line(top + to_i32(row));
            // A window that reaches past the end has blank lines there.
            if line.0 > to_i32(last) || line < grid.topmost_line() {
                return blank.clone();
            }
            SnapshotLine {
                runs: line_runs(&grid[line], columns, colors),
            }
        })
        .collect();

    let selection = term
        .selection
        .as_ref()
        .and_then(|selection| selection.to_range(term))
        .map(|range| selection_spans(term, range, top, rows))
        .unwrap_or_default();

    Snapshot {
        columns: to_u16(columns),
        rows: to_u16(rows),
        cursor: cursor(term, top, rows),
        display_offset: usize::try_from(-top).unwrap_or(0),
        history_size: grid.history_size(),
        cells,
        selection,
    }
}

fn cursor<T>(term: &Term<T>, top: i32, rows: usize) -> Option<SnapshotCursor> {
    if !term.mode().contains(TermMode::SHOW_CURSOR) {
        return None;
    }
    let style = term.cursor_style();
    let shape = match style.shape {
        VteCursorShape::Block => CursorShape::Block,
        VteCursorShape::Underline => CursorShape::Underline,
        VteCursorShape::Beam => CursorShape::Beam,
        VteCursorShape::HollowBlock => CursorShape::HollowBlock,
        VteCursorShape::Hidden => return None,
    };

    let grid = term.grid();
    let mut point = grid.cursor.point;
    if grid[point].flags.contains(Flags::WIDE_CHAR_SPACER) && point.column.0 > 0 {
        point.column -= 1;
    }
    let line = usize::try_from(point.line.0 - top)
        .ok()
        .filter(|line| *line < rows)?;
    Some(SnapshotCursor {
        shape,
        line: to_u16(line),
        column: to_u16(point.column.0),
        wide: grid[point].flags.contains(Flags::WIDE_CHAR),
        blinking: style.blinking,
    })
}

fn selection_spans<T>(
    term: &Term<T>,
    range: SelectionRange,
    top: i32,
    rows: usize,
) -> Vec<SelectionSpan> {
    let grid = term.grid();
    let last_column = grid.columns() - 1;
    let mut spans = Vec::new();
    for row in 0..rows {
        let line = Line(top + to_i32(row));
        if line.0 > to_i32(grid.screen_lines()) - 1 || line < grid.topmost_line() {
            continue;
        }
        if line < range.start.line || line > range.end.line {
            continue;
        }
        let mut start = if line == range.start.line {
            range.start.column.0
        } else {
            0
        };
        let mut end = if line == range.end.line {
            range.end.column.0
        } else {
            last_column
        };
        // Keep a wide character whole when only one of its two cells was hit.
        if start > 0
            && grid[line][Column(start)]
                .flags
                .contains(Flags::WIDE_CHAR_SPACER)
        {
            start -= 1;
        }
        if end < last_column && grid[line][Column(end)].flags.contains(Flags::WIDE_CHAR) {
            end += 1;
        }
        if start <= end {
            spans.push(SelectionSpan {
                line: to_u16(row),
                start_column: to_u16(start),
                end_column: to_u16(end),
            });
        }
    }
    spans
}

/// What decides whether two neighboring cells can share a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Style {
    fg: TermColor,
    bg: TermColor,
    flags: Flags,
}

const STYLE_FLAGS: Flags = Flags::BOLD
    .union(Flags::ITALIC)
    .union(Flags::ALL_UNDERLINES)
    .union(Flags::STRIKEOUT)
    .union(Flags::INVERSE)
    .union(Flags::DIM);

impl Style {
    fn of(cell: &Cell, colors: &Colors) -> Self {
        let inverse = cell.flags.contains(Flags::INVERSE);
        let (fg, bg) = (
            resolve_color(cell.fg, colors),
            resolve_color(cell.bg, colors),
        );
        let (fg, bg) = if inverse { (bg, fg) } else { (fg, bg) };
        Self {
            fg,
            bg,
            flags: cell.flags.intersection(STYLE_FLAGS),
        }
    }
}

/// Maps the emulator's color to ours, honoring palette changes the program made
/// with OSC 4, 10 and 11.
fn resolve_color(color: Color, colors: &Colors) -> TermColor {
    match color {
        Color::Spec(rgb) => TermColor::Rgb(rgb.r, rgb.g, rgb.b),
        Color::Indexed(index) => {
            if let Some(rgb) = colors[usize::from(index)] {
                TermColor::Rgb(rgb.r, rgb.g, rgb.b)
            } else if index < 16 {
                TermColor::Named(index)
            } else {
                TermColor::Indexed(index)
            }
        }
        Color::Named(name) => {
            if let Some(rgb) = colors[name] {
                return TermColor::Rgb(rgb.r, rgb.g, rgb.b);
            }
            named_color(name)
        }
    }
}

fn named_color(name: NamedColor) -> TermColor {
    use NamedColor as N;
    match name {
        N::Black | N::DimBlack => TermColor::Named(0),
        N::Red | N::DimRed => TermColor::Named(1),
        N::Green | N::DimGreen => TermColor::Named(2),
        N::Yellow | N::DimYellow => TermColor::Named(3),
        N::Blue | N::DimBlue => TermColor::Named(4),
        N::Magenta | N::DimMagenta => TermColor::Named(5),
        N::Cyan | N::DimCyan => TermColor::Named(6),
        N::White | N::DimWhite => TermColor::Named(7),
        N::BrightBlack => TermColor::Named(8),
        N::BrightRed => TermColor::Named(9),
        N::BrightGreen => TermColor::Named(10),
        N::BrightYellow => TermColor::Named(11),
        N::BrightBlue => TermColor::Named(12),
        N::BrightMagenta => TermColor::Named(13),
        N::BrightCyan => TermColor::Named(14),
        N::BrightWhite => TermColor::Named(15),
        N::Background => TermColor::DefaultBackground,
        N::Foreground | N::Cursor | N::BrightForeground | N::DimForeground => {
            TermColor::DefaultForeground
        }
    }
}

fn line_runs(row: &Row<Cell>, columns: usize, colors: &Colors) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut current: Option<(Run, Style)> = None;

    for index in 0..columns {
        let cell = &row[Column(index)];
        // The right half of a wide character, and the blank that pads a line
        // when a wide character wrapped, are drawn by the character itself.
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let style = Style::of(cell, colors);
        let wide = cell.flags.contains(Flags::WIDE_CHAR);
        let column = to_u16(index);

        let extends = current.as_ref().is_some_and(|(run, current_style)| {
            !wide && !run.wide && *current_style == style && run.column + run.width == column
        });
        if extends {
            if let Some((run, _)) = current.as_mut() {
                push_cell(run, cell);
                run.width += 1;
            }
            continue;
        }

        runs.extend(current.take().map(|(run, _)| run));
        let mut run = Run {
            column,
            width: if wide { 2 } else { 1 },
            text: String::new(),
            fg: style.fg,
            bg: style.bg,
            bold: style.flags.contains(Flags::BOLD),
            italic: style.flags.contains(Flags::ITALIC),
            underline: style.flags.intersects(Flags::ALL_UNDERLINES),
            strikethrough: style.flags.contains(Flags::STRIKEOUT),
            inverse: style.flags.contains(Flags::INVERSE),
            dim: style.flags.contains(Flags::DIM),
            wide,
        };
        push_cell(&mut run, cell);
        current = Some((run, style));
    }
    runs.extend(current.map(|(run, _)| run));

    for run in &mut runs {
        trim_invisible_tail(run);
    }
    runs.retain(paints_something);
    runs
}

/// Blank cells at the end of a run that paint nothing are the rest of the
/// line, not content; dropping them keeps lines short.
fn trim_invisible_tail(run: &mut Run) {
    if run.wide || run.bg != TermColor::DefaultBackground || run.underline || run.strikethrough {
        return;
    }
    let kept = run.text.trim_end_matches(' ').len();
    let removed = run.text.len() - kept;
    run.text.truncate(kept);
    run.width -= to_u16(removed);
}

fn push_cell(run: &mut Run, cell: &Cell) {
    if cell.flags.contains(Flags::HIDDEN) {
        run.text.push(' ');
        return;
    }
    run.text.push(cell.c);
    run.text.extend(cell.zerowidth().into_iter().flatten());
}

fn paints_something(run: &Run) -> bool {
    run.bg != TermColor::DefaultBackground
        || run.underline
        || run.strikethrough
        || run.text.chars().any(|c| c != ' ')
}
