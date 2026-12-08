//! Font metrics and the cache of shaped lines.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use vireo_editor_core::{Buffer, TextChange};
use vireo_language::{Highlight, HighlightSpan};
use vireo_ui::gpui::{
    App, Font, FontStyle, FontWeight, Hsla, Pixels, ShapedLine, SharedString, StrikethroughStyle,
    TextRun, UnderlineStyle, Window, font, px,
};
use vireo_ui::{ActiveVireoTheme as _, color};

use crate::accents::{AccentRun, RowAccent};
use crate::clusters;
use crate::display::{DisplayMap, Side};
use crate::geometry::{
    MAX_COLORED_BYTES, MAX_SHAPED_BYTES, WINDOW_MARGIN, WINDOWED_LINE_BYTES, count_f32,
    expand_tabs_from, floor_index, nearest_column,
};
use crate::inlays::{ChipLook, ChipTone, LineHint};
use crate::wrap::breaks;

/// Bound on cached rows; far above any viewport, it only guards against
/// unbounded growth while scrolling a very large file between edits.
const MAX_CACHED_ROWS: usize = 2048;

/// Everything that changes how a line is shaped.
#[derive(Clone, PartialEq)]
pub(crate) struct TextStyle {
    pub font: Font,
    pub size: Pixels,
    pub line_height: Pixels,
    pub color: Hsla,
    /// Color of inlay hints.
    pub hint_color: Hsla,
    /// Color of the words of a chip whose place is gone.
    pub error_color: Hsla,
    pub digit_width: f32,
    pub tab_width: usize,
    /// Columns rows wrap at, when wrapping.
    pub wrap_columns: Option<usize>,
    /// Color and font of each highlight; `None` keeps the plain style.
    pub syntax: Arc<[Option<SyntaxRun>; Highlight::ALL.len()]>,
    /// How comments that start with a tag are drawn, by the index of the tag.
    pub accents: Arc<[AccentRun]>,
}

/// What a stretch of a line is painted as.
#[derive(Clone, Copy)]
enum Paint {
    /// The color and font of a syntax class.
    Syntax(Highlight),
    /// The look of a comment tag, by its index.
    Accent(usize),
}

/// How one kind of highlighted text is drawn.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct SyntaxRun {
    pub color: Option<Hsla>,
    pub italic: bool,
    pub bold: bool,
}

impl TextStyle {
    pub(crate) fn resolve(tab_width: usize, window: &Window, cx: &App) -> Self {
        let editor_font = vireo_ui::editor_font(window, cx);
        let size = px(editor_font.size);
        let line_height = px(editor_font.row_height());
        let font = Font {
            features: editor_font.features,
            ..font(editor_font.family)
        };
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font);
        let digit_width = text_system
            .advance(font_id, size, '0')
            .map_or(editor_font.size * 0.6, |advance| advance.width.as_f32());
        let theme = cx.vireo_theme();
        let syntax = Highlight::ALL.map(|highlight| {
            theme
                .syntax_style(highlight.theme_keys())
                .map(|style| SyntaxRun {
                    color: style.color.map(|value| color(value).into()),
                    italic: style.italic,
                    bold: style.bold,
                })
        });
        Self {
            font,
            size,
            line_height,
            color: color(theme.colors.editor_foreground).into(),
            hint_color: color(theme.colors.text_muted).into(),
            error_color: color(theme.colors.error).into(),
            digit_width,
            tab_width,
            wrap_columns: None,
            syntax: Arc::new(syntax),
            accents: Arc::from([]),
        }
    }

    /// The run of an inlay hint's text.
    /// The run of the suggestion after the cursor: the hint color, in italics.
    fn ghost_run(&self, len: usize) -> TextRun {
        let mut run = self.hint_run(len);
        run.font.style = FontStyle::Italic;
        run
    }

    fn hint_run(&self, len: usize) -> TextRun {
        TextRun {
            len,
            font: self.font.clone(),
            color: self.hint_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }

    /// The run of the words of a chip.
    fn chip_run(&self, len: usize, look: &ChipLook) -> TextRun {
        let mut run = self.hint_run(len);
        match look.tone {
            ChipTone::Normal => run.color = self.color,
            ChipTone::Dimmed => {}
            ChipTone::Missing => {
                run.color = self.error_color;
                run.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.0),
                    color: None,
                });
            }
        }
        run
    }

    /// The run of the bullets that stand for a hidden value.
    fn bullet_run(&self, len: usize) -> TextRun {
        self.hint_run(len)
    }

    /// The run of a comment that starts with the tag at `index`: a comment's
    /// own font with the tag's color and marks over it.
    fn accent_run(&self, len: usize, index: usize) -> TextRun {
        let mut run = self.styled_run(len, Some(Highlight::Comment));
        let Some(accent) = self.accents.get(index) else {
            return run;
        };
        run.color = accent.color;
        if accent.italic {
            run.font.style = FontStyle::Italic;
        }
        if accent.bold {
            run.font.weight = FontWeight::BOLD;
        }
        run.strikethrough = accent.strikethrough;
        run.background_color = accent.background;
        run
    }

    fn styled_run(&self, len: usize, highlight: Option<Highlight>) -> TextRun {
        let syntax = highlight
            .and_then(|highlight| Highlight::ALL.iter().position(|h| *h == highlight))
            .and_then(|index| self.syntax[index]);
        let mut font = self.font.clone();
        if let Some(syntax) = syntax {
            if syntax.italic {
                font.style = FontStyle::Italic;
            }
            if syntax.bold {
                font.weight = FontWeight::BOLD;
            }
        }
        TextRun {
            len,
            font,
            color: syntax.and_then(|syntax| syntax.color).unwrap_or(self.color),
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }
}

/// One row of a line: all of it, or a part when the line wraps.
pub(crate) struct Piece {
    /// Byte index in the tab-expanded line where the row starts.
    start: usize,
    pub line: ShapedLine,
}

/// What a row is shaped from besides its text.
pub(crate) struct RowSource {
    /// Highlighted ranges in byte columns of the row, sorted and disjoint.
    pub highlights: Vec<HighlightSpan>,
    /// The comments of the row that start with a tag, in the same columns.
    pub accents: Vec<RowAccent>,
    /// Inlay hints inserted into the row.
    pub hints: Vec<LineHint>,
    /// Byte columns of the line drawn as bullets instead of their text. A
    /// line with some shows no hints.
    pub hidden: Option<Range<usize>>,
}

/// A shaped line, in one piece per row, with the mapping back to buffer
/// columns. Tabs are expanded and inlay hints inserted in what is shaped.
///
/// A very long line is shaped only in part, as a [`Slice`], and what lies
/// outside it is taken to be as wide as the columns it has.
pub(crate) struct ShapedRow {
    /// Never empty.
    pieces: Vec<Piece>,
    map: DisplayMap,
    /// Where the backgrounds of the hints go.
    pills: Vec<Pill>,
    slice: Option<Slice>,
}

/// The part of a very long line that was shaped, which is a single row.
#[derive(Clone, Debug)]
pub(crate) struct Slice {
    /// The byte columns of the line it stands for.
    columns: Range<usize>,
    /// Where it starts, from the start of the line.
    lead: Pixels,
    /// Bytes in the whole line.
    len: usize,
    /// How wide a column outside it is taken to be.
    cell: Pixels,
}

impl Slice {
    /// Where byte column `column` is, from the start of the line, when it is
    /// outside the slice, whose text takes `shaped` of room.
    fn outside(&self, column: usize, shaped: Pixels) -> Pixels {
        if column < self.columns.start {
            self.cell * count_f32(column)
        } else {
            self.lead + shaped + self.cell * count_f32(column.saturating_sub(self.columns.end))
        }
    }

    /// Whether the columns in view, from `left` to `right` of the line, with a margin
    /// of half of the one a slice is made with, are all shaped.
    fn covers(&self, left: Pixels, right: Pixels, shaped: Pixels) -> bool {
        let margin = self.cell * count_f32(WINDOW_MARGIN / 2);
        (self.columns.start == 0 || self.lead <= left - margin)
            && (self.columns.end >= self.len || self.lead + shaped >= right + margin)
    }
}

/// The background of an inlay hint.
pub(crate) struct Pill {
    pub row: usize,
    /// How a chip is drawn, and which byte columns of the line it stands for; none for a hint.
    pub chip: Option<(ChipLook, Range<usize>)>,
    /// Horizontal span in the row.
    pub from: Pixels,
    pub to: Pixels,
    /// The whole label, when the hint shows it shortened.
    pub full: Option<SharedString>,
}

impl ShapedRow {
    fn new(pieces: Vec<Piece>, map: DisplayMap) -> Self {
        let pills = map
            .hints()
            .iter()
            .filter(|hint| !hint.ghost)
            .map(|hint| {
                let row = row_at(&pieces, hint.pill.start);
                let piece = &pieces[row];
                let end = hint.pill.end.min(piece.start + piece.line.len());
                Pill {
                    row,
                    chip: hint.look.clone().map(|look| {
                        (
                            look,
                            map.to_source(hint.range.start)..map.to_source(hint.range.end),
                        )
                    }),
                    from: clusters::x_for_index(&piece.line, hint.pill.start - piece.start),
                    to: clusters::x_for_index(&piece.line, end - piece.start),
                    full: hint.full.clone(),
                }
            })
            .collect();
        Self {
            pieces,
            map,
            pills,
            slice: None,
        }
    }

    /// This row as the part of a longer line that `slice` says.
    fn of_slice(mut self, slice: Slice) -> Self {
        self.slice = Some(slice);
        self
    }

    /// The rows of the line, top to bottom.
    pub(crate) fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// Whether the row, as it was shaped, has everything the view reaches from `view.0` to
    /// `view.1` of the line, as a row that is a part of a very long line may not.
    fn shows(&self, view: (Pixels, Pixels)) -> bool {
        self.slice
            .as_ref()
            .is_none_or(|slice| slice.covers(view.0, view.1, self.shaped_width()))
    }

    /// The background of each inlay hint.
    pub(crate) fn pills(&self) -> &[Pill] {
        &self.pills
    }

    /// Where the first row's text starts, from the start of the line: not
    /// zero when only a part of a very long line was shaped.
    pub(crate) fn lead(&self) -> Pixels {
        self.slice.as_ref().map_or(px(0.0), |slice| slice.lead)
    }

    /// Width of the widest row, which for a part of a line is the width of what was
    /// shaped.
    fn shaped_width(&self) -> Pixels {
        self.pieces
            .iter()
            .map(|piece| piece.line.width())
            .fold(px(0.0), Pixels::max)
    }

    /// Width of the line: the widest row of it, or where the text of a very long line ends.
    pub(crate) fn width(&self) -> Pixels {
        self.slice.as_ref().map_or_else(
            || self.shaped_width(),
            |slice| slice.outside(slice.len, self.shaped_width()),
        )
    }

    /// Where the text of row `row` ends, from the start of the line.
    pub(crate) fn end_x(&self, row: usize) -> Pixels {
        match &self.slice {
            Some(_) => self.width(),
            None => self.pieces[row].line.width(),
        }
    }

    /// The row holding byte column `column` of the source line, and the
    /// horizontal position of the column in it. A column where a row starts
    /// belongs to that row. A column outside the part of a very long line that was shaped
    /// is placed as if its columns were each a cell wide.
    pub(crate) fn place(&self, column: usize) -> (usize, Pixels) {
        let Some(slice) = &self.slice else {
            return self.place_in(column);
        };
        if !slice.columns.contains(&column) && column != slice.columns.end {
            return (0, slice.outside(column, self.shaped_width()));
        }
        let (row, x) = self.place_in(column - slice.columns.start);
        (row, slice.lead + x)
    }

    fn place_in(&self, column: usize) -> (usize, Pixels) {
        let display = self.map.to_display(column, Side::Caret);
        let row = row_at(&self.pieces, display);
        let piece = &self.pieces[row];
        (
            row,
            clusters::x_for_index(&piece.line, display - piece.start),
        )
    }

    /// Byte column of the source line closest to horizontal position `x` on
    /// row `row`. Past the end of a row that continues below, the cursor
    /// stays before the row's last character so it is drawn on that row.
    /// A position on an inlay hint is the column it is anchored at.
    pub(crate) fn column_at(&self, row: usize, x: Pixels) -> usize {
        let Some(slice) = &self.slice else {
            return self.column_in(row, x);
        };
        let shaped = self.shaped_width();
        if x < slice.lead && slice.columns.start > 0 {
            return nearest_column(x.as_f32(), slice.cell.as_f32()).min(slice.columns.start);
        }
        if x > slice.lead + shaped && slice.columns.end < slice.len {
            let beyond = nearest_column((x - slice.lead - shaped).as_f32(), slice.cell.as_f32());
            return (slice.columns.end + beyond).min(slice.len);
        }
        slice.columns.start + self.column_in(row, x - slice.lead)
    }

    fn column_in(&self, row: usize, x: Pixels) -> usize {
        let row = row.min(self.pieces.len() - 1);
        let piece = &self.pieces[row];
        let line = &piece.line;
        let mut index = clusters::closest_index_for_x(line, x);
        let last = line.text.char_indices().next_back().map(|(last, _)| last);
        // GPUI reports the end of the line for any x past the last glyph's
        // start, which would make the right half of the last character
        // unreachable for placing the cursor before it.
        if index == line.len()
            && let Some(last) = last
            && (row + 1 < self.pieces.len()
                || x < (clusters::x_for_index(line, last) + line.width()) / 2.0)
        {
            index = last;
        }
        self.map.to_source(piece.start + index)
    }

    /// The parts of the byte columns `columns` on each row, as the row and
    /// the horizontal span. Hints inside the range are covered, those at its
    /// edges are not. An empty range gives its position on its row.
    pub(crate) fn spans(&self, columns: Range<usize>) -> Vec<(usize, Pixels, Pixels)> {
        let Some(slice) = &self.slice else {
            return self.spans_in(columns);
        };
        if slice.columns.start <= columns.start && columns.end <= slice.columns.end {
            let start = slice.columns.start;
            return self
                .spans_in(columns.start - start..columns.end - start)
                .into_iter()
                .map(|(row, from, to)| (row, slice.lead + from, slice.lead + to))
                .collect();
        }
        // Partly outside what was shaped: from where the first column is to where the last is.
        let from = self.place(columns.start).1;
        vec![(0, from, self.place(columns.end).1.max(from))]
    }

    fn spans_in(&self, columns: Range<usize>) -> Vec<(usize, Pixels, Pixels)> {
        let (from, to) = if columns.is_empty() {
            let at = self.map.to_display(columns.start, Side::Caret);
            (at, at)
        } else {
            (
                self.map.to_display(columns.start, Side::After),
                self.map.to_display(columns.end, Side::Before),
            )
        };
        let to = to.max(from);
        let first = row_at(&self.pieces, from);
        let mut out = Vec::new();
        for (row, piece) in self.pieces.iter().enumerate().skip(first) {
            let end = self
                .pieces
                .get(row + 1)
                .map_or(usize::MAX, |next| next.start);
            let low = from.max(piece.start);
            let high = to.min(end);
            if low > high || (low == high && row != first) {
                break;
            }
            let x = |index: usize| clusters::x_for_index(&piece.line, index.min(end) - piece.start);
            out.push((row, x(low), x(high)));
        }
        out
    }
}

/// The row of `pieces` that display byte `display` belongs to.
fn row_at(pieces: &[Piece], display: usize) -> usize {
    pieces
        .partition_point(|piece| piece.start <= display)
        .max(1)
        - 1
}

/// Most edits of one version that the cache follows one by one; a version of
/// more, such as a thousand cursors typing, drops everything.
const MAX_FOLLOWED_EDITS: usize = 16;

/// What the cache is brought up to date with: the stamps of the text and of
/// everything else a row is shaped from.
#[derive(Clone, Copy)]
pub(crate) struct Stamps {
    pub version: u64,
    pub syntax: u64,
    pub hints: u64,
    pub hidden: u64,
}

/// What changed since the cache was last valid, as far as it is known.
pub(crate) struct Changes {
    /// The edits since its version, or `None` when they are not known.
    pub edits: Option<Vec<TextChange>>,
    /// The lines the syntax tree colors differently, or `None` when that is not known.
    pub colors: Option<Vec<Range<usize>>>,
}

#[derive(Default)]
pub(crate) struct LineCache {
    stamps: Option<Stamps>,
    style: Option<TextStyle>,
    rows: HashMap<usize, Rc<ShapedRow>>,
}

impl LineCache {
    /// The stamps the cache is valid for, before the first frame none.
    pub(crate) fn stamps(&self) -> Stamps {
        self.stamps.unwrap_or(Stamps {
            version: 0,
            syntax: 0,
            hints: 0,
            hidden: 0,
        })
    }

    /// Drops cached rows when the text or the way it is shaped has changed:
    /// all of them when the style, the hints or the hidden values did, and
    /// otherwise only the rows an edit touched or the syntax colors anew,
    /// the rows after a line break moving to their new numbers.
    ///
    /// Returns whether the font settings changed, which invalidates measured
    /// content widths.
    pub(crate) fn validate(
        &mut self,
        now: Stamps,
        style: &TextStyle,
        changes: impl FnOnce(Stamps) -> Changes,
    ) -> bool {
        let style_changed = self.style.as_ref() != Some(style);
        if style_changed {
            self.style = Some(style.clone());
        }
        let before = self.stamps();
        if style_changed
            || before.hints != now.hints
            || before.hidden != now.hidden
            || self.rows.len() > MAX_CACHED_ROWS
        {
            self.rows.clear();
        } else if before.version != now.version || before.syntax != now.syntax {
            let changes = changes(before);
            if before.version != now.version {
                match changes.edits {
                    Some(edits) if edits.len() <= MAX_FOLLOWED_EDITS => self.follow(&edits),
                    _ => self.rows.clear(),
                }
            }
            if before.syntax != now.syntax {
                match changes.colors {
                    Some(lines) => self.forget(&lines),
                    None => self.rows.clear(),
                }
            }
        }
        self.stamps = Some(now);
        style_changed
    }

    /// Follows `edits`, which turned the text the rows were shaped from into
    /// the current one: the rows of the lines they replaced are gone, and
    /// those after them are the rows of the lines they became.
    fn follow(&mut self, edits: &[TextChange]) {
        for edit in edits {
            let (first, was, is) = (
                edit.start_point.row,
                edit.old_end_point.row,
                edit.new_end_point.row,
            );
            if was == is {
                self.rows.retain(|row, _| !(first..=was).contains(row));
                continue;
            }
            self.rows = std::mem::take(&mut self.rows)
                .into_iter()
                .filter(|(row, _)| *row < first || *row > was)
                .map(|(row, shaped)| (if row > was { row + is - was } else { row }, shaped))
                .collect();
        }
    }

    /// Drops the rows of `lines`.
    fn forget(&mut self, lines: &[Range<usize>]) {
        if lines.len() > MAX_FOLLOWED_EDITS * 4 {
            self.rows.clear();
        } else if !lines.is_empty() {
            self.rows
                .retain(|row, _| !lines.iter().any(|stretch| stretch.contains(row)));
        }
    }

    /// Whether `row` is shaped already, so asking for it costs nothing.
    pub(crate) fn contains(&self, row: usize) -> bool {
        self.rows.contains_key(&row)
    }

    /// The shaped row, from the cache when `want` does not touch it.
    ///
    /// Rows with composing text are shaped on demand because the underline is not part of the
    /// cache key. `source` is asked for on a cache miss, with the columns of the line that
    /// are to be shaped when it is very long, and for the whole line when it is not.
    pub(crate) fn row(
        &mut self,
        buffer: &Buffer,
        row: usize,
        style: &TextStyle,
        want: Want,
        source: impl Fn(Option<&Range<usize>>) -> RowSource,
        window: &Window,
    ) -> Rc<ShapedRow> {
        let cacheable = want.marked.is_none();
        if cacheable
            && let Some(cached) = self.rows.get(&row)
            && cached.shows(want.view)
        {
            return Rc::clone(cached);
        }
        let mut columns = slice_of(buffer, row, style, want.view);
        let mut input = source(columns.as_ref());
        // Hints and hidden values are placed in the whole line.
        if columns.is_some() && (!input.hints.is_empty() || input.hidden.is_some()) {
            columns = None;
            input = source(None);
        }
        let shaped = Rc::new(shape(
            buffer,
            row,
            style,
            (want.marked, columns),
            &input,
            window,
        ));
        if cacheable {
            self.rows.insert(row, Rc::clone(&shaped));
        }
        shaped
    }
}

/// What is wanted of a row.
pub(crate) struct Want {
    /// The composing range in columns of the row.
    pub marked: Option<Range<usize>>,
    /// From where to where of the line the view reaches: a very long line is shaped there only.
    pub view: (Pixels, Pixels),
}

/// The byte columns of a very long line to shape for a `view` that reaches from `view.0` to
/// `view.1` of it, the margin included, or `None` for a line that is shaped whole.
fn slice_of(
    buffer: &Buffer,
    row: usize,
    style: &TextStyle,
    view: (Pixels, Pixels),
) -> Option<Range<usize>> {
    let len = buffer.line_len(row);
    if len <= WINDOWED_LINE_BYTES || style.wrap_columns.is_some() {
        return None;
    }
    let cell = style.digit_width.max(1.0);
    let first = floor_index(view.0.as_f32() / cell).saturating_sub(WINDOW_MARGIN);
    let first = first.min(len.saturating_sub(1));
    let last = (floor_index(view.1.as_f32() / cell) + 1 + WINDOW_MARGIN)
        .clamp(first + 1, first + MAX_SHAPED_BYTES)
        .min(len);
    // On boundaries of characters, which the first and the last are rounded out to.
    let line = buffer.line(row);
    let start = line.char_to_byte(line.byte_to_char(first));
    let end_char = line.byte_to_char(last);
    let end = line.char_to_byte(end_char);
    let end = if end < last {
        line.char_to_byte((end_char + 1).min(line.len_chars()))
    } else {
        end
    };
    Some(start..end.min(len))
}

fn shape(
    buffer: &Buffer,
    row: usize,
    style: &TextStyle,
    (marked, columns): (Option<Range<usize>>, Option<Range<usize>>),
    input: &RowSource,
    window: &Window,
) -> ShapedRow {
    let shaped = shape_text(
        buffer,
        row,
        style,
        (marked, columns.as_ref()),
        input,
        window,
    );
    match columns {
        Some(columns) => {
            let first = columns.start;
            shaped.of_slice(Slice {
                columns,
                lead: px(style.digit_width * count_f32(first)),
                len: buffer.line_len(row),
                cell: px(style.digit_width),
            })
        }
        None => shaped,
    }
}

fn shape_text(
    buffer: &Buffer,
    row: usize,
    style: &TextStyle,
    (marked, columns): (Option<Range<usize>>, Option<&Range<usize>>),
    input: &RowSource,
    window: &Window,
) -> ShapedRow {
    let source = buffer.line(row);
    // Slicing before converting keeps a multi-megabyte line from being copied
    // on every edit.
    let (from, to) = columns.map_or_else(
        || (0, source.len_chars().min(MAX_SHAPED_BYTES)),
        |columns| {
            (
                source.byte_to_char(columns.start),
                source.byte_to_char(columns.end),
            )
        },
    );
    let first = columns.map_or(0, |columns| columns.start);
    let mut text = source.slice(from..to).to_string();
    text.truncate(text.trim_end_matches('\n').len());
    let (text, tabs) = expand_tabs_from(&text, style.tab_width, first);

    let to_display = |column: usize| tabs.to_display(column).min(text.len());
    let segments = input
        .highlights
        .iter()
        .map(|span| {
            let accent = input
                .accents
                .iter()
                .find(|accent| accent.range.contains(&span.range.start));
            (
                to_display(span.range.start)..to_display(span.range.end),
                accent.map_or(Paint::Syntax(span.highlight), |accent| {
                    Paint::Accent(accent.tag)
                }),
            )
        })
        .take_while(|(range, _)| range.start < MAX_COLORED_BYTES);
    let marked = marked.map(|columns| {
        let start = to_display(columns.start.saturating_sub(first));
        start..to_display(columns.end.saturating_sub(first)).max(start)
    });
    let runs = runs(style, text.len(), segments, marked.as_ref());
    let hints: &[LineHint] = if input.hidden.is_some() {
        &[]
    } else {
        &input.hints
    };
    let (text, map) = match input.hidden.clone() {
        Some(hidden) => DisplayMap::hiding(&text, tabs, hidden),
        None => DisplayMap::new(text, tabs, hints),
    };
    let runs = with_bullet_runs(style, with_hint_runs(style, runs, &map), &map);

    if text.is_empty() {
        return ShapedRow::new(
            vec![Piece {
                start: 0,
                line: ShapedLine::default(),
            }],
            map,
        );
    }
    let starts = piece_starts(
        source.slice(from..to).chars(),
        style,
        hints,
        &map,
        text.len(),
    );
    let text_system = window.text_system();
    if starts.is_empty() {
        let line = text_system.shape_line(SharedString::from(text), style.size, &runs, None);
        return ShapedRow::new(vec![Piece { start: 0, line }], map);
    }
    let bounds: Vec<usize> = std::iter::once(0)
        .chain(starts)
        .chain(std::iter::once(text.len()))
        .collect();
    let pieces = bounds
        .windows(2)
        .map(|pair| {
            let range = pair[0]..pair[1];
            let piece_runs = slice_runs(&runs, range.clone());
            let piece = SharedString::from(text[range.clone()].to_owned());
            Piece {
                start: range.start,
                line: text_system.shape_line(piece, style.size, &piece_runs, None),
            }
        })
        .collect();
    ShapedRow::new(pieces, map)
}

/// Display bytes where the rows after the first start, for the line with
/// characters `chars` and `hints`, shown as `map` says, or none when not
/// wrapping. A row cannot start past the end of the `len` bytes shown.
fn piece_starts(
    chars: impl Iterator<Item = char>,
    style: &TextStyle,
    hints: &[LineHint],
    map: &DisplayMap,
    len: usize,
) -> Vec<usize> {
    style.wrap_columns.map_or_else(Vec::new, |columns| {
        let mut starts: Vec<usize> = breaks(chars, style.tab_width, columns, hints)
            .iter()
            .map(|at| map.after_hiding(at.display).min(len))
            .collect();
        // Bullets can stand where several characters were.
        starts.dedup();
        starts
    })
}

/// `runs`, which cover the tab-expanded text, with a run for each inlay hint inserted where
/// `map` placed it, and the runs of the words a chip stands for left out.
fn with_hint_runs(style: &TextStyle, runs: Vec<TextRun>, map: &DisplayMap) -> Vec<TextRun> {
    if map.hints().is_empty() {
        return runs;
    }
    let total: usize = runs.iter().map(|run| run.len).sum();
    let mut out = Vec::with_capacity(runs.len() + 2 * map.hints().len());
    let mut from = 0;
    for hint in map.hints() {
        out.extend(slice_runs(&runs, from..hint.at()));
        out.push(match &hint.look {
            Some(look) => style.chip_run(hint.range.len(), look),
            None if hint.ghost => style.ghost_run(hint.range.len()),
            None => style.hint_run(hint.range.len()),
        });
        from = hint.at() + hint.skip();
    }
    out.extend(slice_runs(&runs, from..total));
    out
}

/// `runs`, which cover the tab-expanded text, with the bullets of the hidden
/// value in one run in place of the runs of the text it replaces.
fn with_bullet_runs(style: &TextStyle, runs: Vec<TextRun>, map: &DisplayMap) -> Vec<TextRun> {
    let Some((source, shown)) = map.hidden_range() else {
        return runs;
    };
    let mut out = Vec::with_capacity(runs.len() + 2);
    let mut at = 0;
    for run in runs {
        let end = at + run.len;
        let keep = |range: Range<usize>| TextRun {
            len: range.len(),
            ..run.clone()
        };
        if at < source.start {
            out.push(keep(at..end.min(source.start)));
        }
        // The bullets go in where the last run of the value ends.
        if end >= source.end && at < source.end {
            out.push(style.bullet_run(shown.len()));
        }
        if end > source.end {
            out.push(keep(at.max(source.end)..end));
        }
        at = end;
    }
    out
}

/// The runs covering bytes `range` of the text `runs` cover.
fn slice_runs(runs: &[TextRun], range: Range<usize>) -> Vec<TextRun> {
    let mut out = Vec::new();
    let mut at = 0;
    for run in runs {
        let (start, end) = (at, at + run.len);
        at = end;
        let len = end.min(range.end).saturating_sub(start.max(range.start));
        if len > 0 {
            out.push(TextRun { len, ..run.clone() });
        }
    }
    out
}

/// Text runs covering `len` bytes: highlighted segments in their style, the
/// gaps plain, and the composing range underlined on top of either.
fn runs(
    style: &TextStyle,
    len: usize,
    segments: impl Iterator<Item = (Range<usize>, Paint)>,
    marked: Option<&Range<usize>>,
) -> Vec<TextRun> {
    let mut pieces: Vec<(Range<usize>, Option<Paint>)> = Vec::new();
    let mut at = 0;
    for (range, highlight) in segments {
        let range = range.start.max(at)..range.end.min(len);
        if range.is_empty() {
            continue;
        }
        if range.start > at {
            pieces.push((at..range.start, None));
        }
        at = range.end;
        pieces.push((range, Some(highlight)));
    }
    if at < len {
        pieces.push((at..len, None));
    }

    let mut runs = Vec::with_capacity(pieces.len() + 2);
    for (range, highlight) in pieces {
        // Split at the composing range so only its part is underlined.
        let cuts = marked.map_or([range.start; 2], |marked| {
            [
                marked.start.clamp(range.start, range.end),
                marked.end.clamp(range.start, range.end),
            ]
        });
        for (part, underlined) in [
            (range.start..cuts[0], false),
            (cuts[0]..cuts[1], true),
            (cuts[1]..range.end, false),
        ] {
            if part.is_empty() {
                continue;
            }
            let mut run = match highlight {
                Some(Paint::Accent(index)) => style.accent_run(part.len(), index),
                Some(Paint::Syntax(class)) => style.styled_run(part.len(), Some(class)),
                None => style.styled_run(part.len(), None),
            };
            if underlined {
                run.underline = Some(UnderlineStyle {
                    color: Some(run.color),
                    thickness: px(1.0),
                    wavy: false,
                });
            }
            runs.push(run);
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::Buffer;
    use vireo_ui::gpui::{black, red};

    use crate::geometry::expand_tabs;

    use crate::inlays::{InlayHint, InlayKind, Inlays};
    use crate::rows::{HiddenLines, RowMap};

    use super::*;

    fn style(wrap_columns: Option<usize>) -> TextStyle {
        TextStyle {
            font: font("test"),
            size: px(14.0),
            line_height: px(20.0),
            color: black(),
            hint_color: red(),
            error_color: red(),
            digit_width: 8.0,
            tab_width: 4,
            wrap_columns,
            syntax: Arc::new([None; Highlight::ALL.len()]),
            accents: Arc::from([]),
        }
    }

    fn hint(offset: usize, label: &str, kind: InlayKind, padded: bool) -> InlayHint {
        InlayHint {
            offset,
            label: label.to_owned(),
            kind,
            padding_left: false,
            padding_right: padded,
        }
    }

    fn hinted(buffer: &Buffer, hints: Vec<InlayHint>) -> Inlays {
        let mut inlays = Inlays::default();
        inlays.set(buffer, buffer.version(), hints);
        inlays
    }

    #[test]
    fn hint_runs_are_spliced_into_the_runs_of_the_text() {
        let style = style(None);
        let buffer = Buffer::new("abcdef");
        let inlays = hinted(
            &buffer,
            vec![
                hint(0, "s:", InlayKind::Parameter, false),
                hint(2, ": m", InlayKind::Type, false),
                hint(3, ": b", InlayKind::Type, false),
                hint(6, "// e", InlayKind::Other, false),
            ],
        );
        let (text, tabs) = expand_tabs("abcdef", 4);
        let (text, map) = DisplayMap::new(text, tabs, &inlays.line(buffer.rope(), 0));
        assert_eq!(text, "s:ab: mc: bdef// e");
        // The text is two runs, split at 3.
        let runs = [style.styled_run(3, None), style.styled_run(3, None)];
        let runs = with_hint_runs(&style, runs.to_vec(), &map);
        let spans: Vec<_> = runs
            .iter()
            .map(|run| (run.len, run.color == style.hint_color))
            .collect();
        assert_eq!(
            spans,
            [
                (2, true),
                (2, false),
                (3, true),
                (1, false),
                (3, true),
                (3, false),
                (4, true)
            ]
        );
        assert_eq!(runs.iter().map(|run| run.len).sum::<usize>(), text.len());
    }

    fn accented(style: &mut TextStyle) {
        use crate::accents::AccentRun;
        use vireo_ui::gpui::{StrikethroughStyle, hsla};

        style.syntax = Arc::new(std::array::from_fn(|index| {
            (Highlight::ALL[index] == Highlight::Comment).then_some(SyntaxRun {
                color: Some(hsla(0.5, 0.1, 0.5, 1.0)),
                italic: true,
                bold: false,
            })
        }));
        style.accents = Arc::from([
            AccentRun {
                tag: "TODO".into(),
                color: hsla(0.1, 0.8, 0.5, 1.0),
                bold: true,
                italic: false,
                strikethrough: None,
                background: None,
            },
            AccentRun {
                tag: "//".into(),
                color: hsla(0.0, 0.0, 0.5, 1.0),
                bold: false,
                italic: false,
                strikethrough: Some(StrikethroughStyle {
                    thickness: px(1.0),
                    color: None,
                }),
                background: Some(hsla(0.0, 0.0, 0.5, 0.1)),
            },
        ]);
    }

    #[test]
    fn a_comment_with_a_tag_is_drawn_in_the_color_and_marks_of_its_tag() {
        let mut style = style(None);
        accented(&mut style);
        let comment = style.styled_run(5, Some(Highlight::Comment));
        let todo = style.accent_run(5, 0);
        assert_eq!(todo.color, style.accents[0].color);
        assert_eq!(todo.font.weight, FontWeight::BOLD);
        // The font of comments is kept: this theme writes them in italics.
        assert_eq!(todo.font.style, FontStyle::Italic);
        assert_eq!(comment.font.style, FontStyle::Italic);
        assert!(todo.strikethrough.is_none() && todo.background_color.is_none());
        let struck = style.accent_run(5, 1);
        assert!(struck.strikethrough.is_some());
        assert_eq!(struck.background_color, style.accents[1].background);
        // A tag that is not in the table is a plain comment.
        assert_eq!(style.accent_run(5, 9).color, comment.color);
    }

    #[test]
    fn the_runs_of_a_line_put_the_tagged_comment_between_code_and_the_end() {
        let mut style = style(None);
        accented(&mut style);
        let segments = [
            (0..3, Paint::Syntax(Highlight::Keyword)),
            (4..9, Paint::Accent(0)),
            (9..12, Paint::Accent(0)),
        ];
        let runs = runs(&style, 14, segments.into_iter(), None);
        let lens: Vec<usize> = runs.iter().map(|run| run.len).collect();
        assert_eq!(lens, [3, 1, 5, 3, 2]);
        assert_eq!(runs[2].color, style.accents[0].color);
        assert_eq!(runs[3].color, style.accents[0].color);
        assert_eq!(runs[4].color, style.color);
    }

    #[test]
    fn a_line_of_only_hints_gets_only_hint_runs() {
        let style = style(None);
        let buffer = Buffer::new("");
        let inlays = hinted(&buffer, vec![hint(0, "p:", InlayKind::Parameter, false)]);
        let (text, tabs) = expand_tabs("", 4);
        let (_, map) = DisplayMap::new(text, tabs, &inlays.line(buffer.rope(), 0));
        let runs = with_hint_runs(&style, Vec::new(), &map);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].len, 2);
    }

    #[test]
    fn shaped_rows_match_the_row_map_with_hints() {
        let text = "fn main() {\n\tlet answer = compute(first_value, second_value);\n\tprintln!(\"{}\", answer);\n}\n";
        let buffer = Buffer::new(text);
        let at = |needle: &str, after: usize| text.find(needle).expect("needle") + after;
        let inlays = hinted(
            &buffer,
            vec![
                hint(at("answer", 6), ": Vec<String>", InlayKind::Type, false),
                hint(at("first_value", 0), "left:", InlayKind::Parameter, true),
                hint(at("second_value", 0), "right:", InlayKind::Parameter, true),
                hint(at("}\n", 1), "// fn main", InlayKind::Other, false),
            ],
        );
        for columns in [8, 14, 22, 40, 120] {
            let style = style(Some(columns));
            let mut map = RowMap::default();
            map.update(
                &buffer,
                Some(columns),
                style.tab_width,
                &inlays,
                &HiddenLines::default(),
                &crate::blocks::Blocks::default(),
            );
            for row in 0..buffer.line_count() {
                let source = buffer.line(row).to_string();
                let source = source.trim_end_matches('\n');
                let hints = inlays.line(buffer.rope(), row);
                let (expanded, tabs) = expand_tabs(source, style.tab_width);
                let (shown, display) = DisplayMap::new(expanded, tabs, &hints);
                let starts = piece_starts(source.chars(), &style, &hints, &display, shown.len());
                assert_eq!(
                    map.rows_of(row),
                    starts.len() + 1,
                    "line {row} at {columns} columns"
                );
                // Rows start inside the text and in order.
                assert!(starts.windows(2).all(|pair| pair[0] < pair[1]));
                assert!(starts.iter().all(|start| *start < shown.len()));
                // No row starts inside a hint.
                for hint in display.hints() {
                    assert!(
                        starts
                            .iter()
                            .all(|start| !(hint.range.start < *start && *start < hint.range.end)),
                        "line {row} at {columns} columns splits a hint"
                    );
                }
            }
        }
    }

    #[test]
    fn bullet_runs_replace_the_runs_of_the_hidden_text() {
        let style = style(None);
        let (text, tabs) = expand_tabs("K=abcdef!", 4);
        let (shown, map) = DisplayMap::hiding(&text, tabs, 2..8);
        // The text is three runs, the value spanning the last two.
        let runs = [
            style.styled_run(4, None),
            style.styled_run(3, Some(Highlight::String)),
            style.styled_run(2, None),
        ];
        let runs = with_bullet_runs(&style, runs.to_vec(), &map);
        let spans: Vec<_> = runs
            .iter()
            .map(|run| (run.len, run.color == style.hint_color))
            .collect();
        assert_eq!(spans, [(2, false), (18, true), (1, false)]);
        assert_eq!(runs.iter().map(|run| run.len).sum::<usize>(), shown.len());
    }

    #[test]
    fn rows_of_a_wrapped_hidden_value_start_on_bullets() {
        let style = style(Some(8));
        let line = "KEY=0123456789abcdef";
        let (text, tabs) = expand_tabs(line, 4);
        let (shown, map) = DisplayMap::hiding(&text, tabs, 4..20);
        let starts = piece_starts(line.chars(), &style, &[], &map, shown.len());
        assert_eq!(starts.len(), 2);
        for start in starts {
            assert!(shown.is_char_boundary(start), "{start}");
        }
    }

    fn point(row: usize, column: usize) -> vireo_editor_core::Point {
        vireo_editor_core::Point { row, column }
    }

    /// The change that inserts a character at `at`, with `lines_added` line breaks.
    fn typed(at: (usize, usize), lines_added: usize) -> TextChange {
        let end = (
            at.0 + lines_added,
            if lines_added == 0 { at.1 + 1 } else { 0 },
        );
        TextChange {
            start: 0,
            old_end: 0,
            new_end: 1,
            start_point: point(at.0, at.1),
            old_end_point: point(at.0, at.1),
            new_end_point: point(end.0, end.1),
        }
    }

    fn stamps(version: u64, syntax: u64) -> Stamps {
        Stamps {
            version,
            syntax,
            hints: 1,
            hidden: 1,
        }
    }

    /// A cache that holds a row, shaped from nothing, for each of `lines`.
    fn rows_of(lines: &[usize]) -> LineCache {
        let mut cache = LineCache::default();
        cache.validate(stamps(1, 1), &style(None), |_| {
            unreachable!("nothing to follow yet")
        });
        for line in lines {
            let row = ShapedRow::new(
                vec![Piece {
                    start: 0,
                    line: ShapedLine::default(),
                }],
                DisplayMap::default(),
            );
            cache.rows.insert(*line, Rc::new(row));
        }
        cache
    }

    fn cached(cache: &LineCache) -> Vec<usize> {
        let mut lines: Vec<usize> = cache.rows.keys().copied().collect();
        lines.sort_unstable();
        lines
    }

    #[test]
    fn a_character_typed_in_a_line_drops_the_row_of_that_line_only() {
        let mut cache = rows_of(&[0, 1, 2, 3]);
        cache.validate(stamps(2, 1), &style(None), |_| Changes {
            edits: Some(vec![typed((2, 4), 0)]),
            colors: None,
        });
        assert_eq!(cached(&cache), [0, 1, 3]);
    }

    #[test]
    fn a_line_break_moves_the_rows_after_it_and_drops_the_row_it_split() {
        let mut cache = rows_of(&[0, 1, 2, 3]);
        cache.validate(stamps(2, 1), &style(None), |_| Changes {
            edits: Some(vec![typed((1, 3), 1)]),
            colors: None,
        });
        assert_eq!(cached(&cache), [0, 3, 4]);

        // Joining two lines is the reverse: both rows go and the rest comes back up.
        let mut cache = rows_of(&[0, 1, 2, 3, 4]);
        let join = TextChange {
            start_point: point(1, 3),
            old_end_point: point(2, 0),
            new_end_point: point(1, 3),
            ..typed((0, 0), 0)
        };
        cache.validate(stamps(2, 1), &style(None), |_| Changes {
            edits: Some(vec![join]),
            colors: None,
        });
        assert_eq!(cached(&cache), [0, 2, 3]);
    }

    #[test]
    fn edits_that_are_not_known_or_are_many_drop_every_row() {
        let mut cache = rows_of(&[0, 1, 2]);
        cache.validate(stamps(2, 1), &style(None), |_| Changes {
            edits: None,
            colors: None,
        });
        assert_eq!(cached(&cache), Vec::<usize>::new());

        let mut cache = rows_of(&[0, 1, 2]);
        let many = vec![typed((1, 0), 0); MAX_FOLLOWED_EDITS + 1];
        cache.validate(stamps(2, 1), &style(None), |_| Changes {
            edits: Some(many),
            colors: None,
        });
        assert_eq!(cached(&cache), Vec::<usize>::new());
    }

    #[test]
    fn a_tree_that_colors_some_lines_anew_drops_those_rows() {
        let mut cache = rows_of(&[0, 1, 2, 3, 4]);
        cache.validate(stamps(1, 2), &style(None), |_| Changes {
            edits: Some(Vec::new()),
            colors: Some(vec![1..2, 3..4]),
        });
        assert_eq!(cached(&cache), [0, 2, 4]);

        // A tree that does not say what it changed leaves nothing.
        cache.validate(stamps(1, 3), &style(None), |_| Changes {
            edits: Some(Vec::new()),
            colors: None,
        });
        assert_eq!(cached(&cache), Vec::<usize>::new());
    }

    #[test]
    fn a_new_style_or_other_hints_drop_every_row_without_asking_what_changed() {
        let mut cache = rows_of(&[0, 1]);
        let mut other = style(None);
        other.size = px(16.0);
        assert!(cache.validate(stamps(1, 1), &other, |_| unreachable!("not asked")));
        assert_eq!(cached(&cache), Vec::<usize>::new());

        let mut cache = rows_of(&[0, 1]);
        let hinted = Stamps {
            hints: 2,
            ..stamps(1, 1)
        };
        assert!(!cache.validate(hinted, &style(None), |_| unreachable!("not asked")));
        assert_eq!(cached(&cache), Vec::<usize>::new());
    }

    /// A line of `len` bytes that is `a` all the way, and a short one.
    fn long_line(len: usize) -> Buffer {
        Buffer::new(&format!("{}\nnext\n", "a".repeat(len)))
    }

    #[test]
    fn only_a_line_over_the_limit_is_shaped_in_part() {
        let style = style(None);
        let view = (px(0.0), px(800.0));
        let at_limit = long_line(WINDOWED_LINE_BYTES);
        assert_eq!(slice_of(&at_limit, 0, &style, view), None);
        let over = long_line(WINDOWED_LINE_BYTES + 1);
        assert_eq!(slice_of(&over, 1, &style, view), None);
        assert!(slice_of(&over, 0, &style, view).is_some());
        // Wrapped lines are broken into rows, which is what limits what they shape.
        let wrapped = TextStyle {
            wrap_columns: Some(80),
            ..style
        };
        assert_eq!(slice_of(&over, 0, &wrapped, view), None);
    }

    #[test]
    fn the_part_of_a_long_line_reaches_the_view_and_a_margin_on_each_side() {
        let style = style(None);
        let buffer = long_line(100_000);
        // 8 pixels a column: columns 5,000 to 5,100 are in view.
        let view = (px(40_000.0), px(40_800.0));
        let columns = slice_of(&buffer, 0, &style, view).expect("a long line");
        assert_eq!(columns, 5_000 - WINDOW_MARGIN..5_100 + 1 + WINDOW_MARGIN);

        // At the start there is no margin to the left, at the end none to the right.
        let start = slice_of(&buffer, 0, &style, (px(0.0), px(800.0))).expect("long");
        assert_eq!(start.start, 0);
        let end = slice_of(&buffer, 0, &style, (px(799_000.0), px(799_800.0))).expect("long");
        assert_eq!(end.end, 100_000);
        // A view past the end of the line still gets some of it.
        let beyond = slice_of(&buffer, 0, &style, (px(9e6), px(9e6 + 800.0))).expect("long");
        assert!(!beyond.is_empty() && beyond.end == 100_000);
    }

    #[test]
    fn the_part_of_a_long_line_starts_and_ends_on_characters() {
        let style = style(None);
        // Two bytes to a character, so a column in the middle of one is likely.
        let buffer = Buffer::new(&format!("{}\n", "é".repeat(5_000)));
        let columns = slice_of(&buffer, 0, &style, (px(8_001.0), px(8_801.0))).expect("long");
        assert!(
            columns.start.is_multiple_of(2) && columns.end.is_multiple_of(2),
            "{columns:?}"
        );
        assert!(columns.start < columns.end && columns.end <= 10_000);
    }

    fn sliced(columns: Range<usize>, len: usize) -> ShapedRow {
        ShapedRow::new(
            vec![Piece {
                start: 0,
                line: ShapedLine::default(),
            }],
            DisplayMap::default(),
        )
        .of_slice(Slice {
            lead: px(8.0 * count_f32(columns.start)),
            columns,
            len,
            cell: px(8.0),
        })
    }

    #[test]
    fn a_column_outside_what_was_shaped_is_a_cell_wide_like_the_others() {
        let row = sliced(1_000..1_200, 10_000);
        // The text shaped here is empty, so what follows it starts where it does.
        assert_eq!(row.lead(), px(8_000.0));
        assert_eq!(row.place(10), (0, px(80.0)));
        assert_eq!(row.place(999), (0, px(7_992.0)));
        assert_eq!(row.place(5_000).1, px(8_000.0 + 8.0 * 3_800.0));
        assert_eq!(row.width(), px(8_000.0 + 8.0 * 8_800.0));
        assert_eq!(row.end_x(0), row.width());
    }

    #[test]
    fn a_position_outside_what_was_shaped_is_the_column_there() {
        let row = sliced(1_000..1_200, 10_000);
        assert_eq!(row.column_at(0, px(804.0)), 101);
        assert_eq!(row.column_at(0, px(800.0)), 100);
        assert_eq!(row.column_at(0, px(8_000.0 + 8.0 * 500.0)), 1_200 + 500);
        // Never past the line's end.
        assert_eq!(row.column_at(0, px(1e9)), 10_000);
        // A span with a column outside it is one box from the first to the last.
        let spans = row.spans(900..1_300);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].0, 0);
        assert_eq!(spans[0].1, px(7_200.0));
    }

    #[test]
    fn a_slice_is_enough_while_the_view_stays_inside_it_with_room_to_spare() {
        let slice = Slice {
            columns: 1_000..2_000,
            lead: px(8_000.0),
            len: 10_000,
            cell: px(8.0),
        };
        let shaped = px(8_000.0);
        // Half a margin to either side is left over.
        let room = 8.0 * count_f32(WINDOW_MARGIN / 2);
        assert!(slice.covers(px(8_000.0 + room), px(16_000.0 - room), shaped));
        assert!(!slice.covers(px(8_000.0 + room - 1.0), px(16_000.0 - room), shaped));
        assert!(!slice.covers(px(8_000.0 + room), px(16_000.0 - room + 1.0), shaped));
        // The ends of the line are never reached further.
        let first = Slice {
            columns: 0..1_000,
            lead: px(0.0),
            ..slice.clone()
        };
        assert!(first.covers(px(0.0), px(8_000.0 - room), px(8_000.0)));
        let last = Slice {
            columns: 9_000..10_000,
            lead: px(72_000.0),
            ..slice
        };
        assert!(last.covers(px(72_000.0 + room), px(1e9), px(8_000.0)));
    }

    #[test]
    fn the_themes_schema_lists_the_classes_the_editor_paints() {
        let listed: Vec<&str> = vireo_theme::SYNTAX_CLASSES
            .iter()
            .map(|(class, _)| *class)
            .collect();
        let painted: Vec<&str> = Highlight::ALL.iter().map(|h| h.theme_key()).collect();
        assert_eq!(painted, listed);
        for highlight in Highlight::ALL {
            for key in highlight.theme_keys() {
                assert!(listed.contains(key), "{key} is no class of the schema");
            }
        }
    }

    #[test]
    fn a_theme_written_before_the_markup_classes_paints_text_as_it_did() {
        use vireo_theme::{Appearance, ThemeRegistry};

        const BEFORE: [&str; 13] = [
            "keyword",
            "string",
            "comment",
            "function",
            "type",
            "constant",
            "number",
            "variable",
            "property",
            "operator",
            "punctuation",
            "attribute",
            "tag",
        ];
        let mut theme = (**ThemeRegistry::with_builtins().default_for(Appearance::Dark)).clone();
        theme.syntax.retain(|key, _| BEFORE.contains(&key.as_str()));

        for (highlight, was) in [
            (Highlight::Heading, "keyword"),
            (Highlight::Link, "function"),
            (Highlight::LinkUrl, "attribute"),
            (Highlight::Emphasis, "type"),
            (Highlight::Strong, "constant"),
            (Highlight::Code, "string"),
            (Highlight::StringEscape, "constant"),
            (Highlight::Regex, "string"),
            (Highlight::CommentDoc, "comment"),
        ] {
            assert_eq!(
                theme.syntax_style(highlight.theme_keys()),
                theme.syntax.get(was),
                "{highlight:?} should still be painted as {was}"
            );
            assert!(theme.syntax.contains_key(was));
        }
        // Quoted text never had a color of its own.
        assert_eq!(theme.syntax_style(Highlight::Quote.theme_keys()), None);
    }
}
