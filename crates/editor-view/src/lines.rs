//! Font metrics and the cache of shaped lines.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use vireo_editor_core::Buffer;
use vireo_language::{Highlight, HighlightSpan};
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    App, Font, FontStyle, FontWeight, Hsla, Pixels, ShapedLine, SharedString, TextRun,
    UnderlineStyle, Window, font, px,
};
use vireo_ui::{ActiveVireoTheme as _, color};

use crate::geometry::{MAX_SHAPED_BYTES, TabMap, expand_tabs};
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
    pub digit_width: f32,
    pub tab_width: usize,
    /// Columns rows wrap at, when wrapping.
    pub wrap_columns: Option<usize>,
    /// Color and font of each highlight; `None` keeps the plain style.
    pub syntax: Arc<[Option<SyntaxRun>; Highlight::ALL.len()]>,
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
        let fonts = &cx.vireo_theme().fonts;
        let size = px(fonts.editor_size);
        // Whole-pixel line heights keep rows aligned to device pixels, which
        // avoids shimmering text while scrolling.
        let line_height = px((fonts.editor_size * fonts.editor_line_height)
            .round()
            .max(fonts.editor_size));
        let font = font(cx.theme().mono_font_family.clone());
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font);
        let digit_width = text_system
            .advance(font_id, size, '0')
            .map_or(fonts.editor_size * 0.6, |advance| advance.width.as_f32());
        let theme = cx.vireo_theme();
        let syntax = Highlight::ALL.map(|highlight| {
            theme
                .syntax
                .get(highlight.theme_key())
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
            digit_width,
            tab_width,
            wrap_columns: None,
            syntax: Arc::new(syntax),
        }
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

/// A shaped, tab-expanded line, in one piece per row, with the mapping back
/// to buffer columns.
pub(crate) struct ShapedRow {
    /// Never empty.
    pieces: Vec<Piece>,
    tabs: TabMap,
}

impl ShapedRow {
    /// The rows of the line, top to bottom.
    pub(crate) fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// Width of the widest row.
    pub(crate) fn width(&self) -> Pixels {
        self.pieces
            .iter()
            .map(|piece| piece.line.width())
            .fold(px(0.0), Pixels::max)
    }

    /// The row holding byte column `column` of the source line, and the
    /// horizontal position of the column in it. A column where a row starts
    /// belongs to that row.
    pub(crate) fn place(&self, column: usize) -> (usize, Pixels) {
        let display = self.tabs.to_display(column);
        let row = self
            .pieces
            .partition_point(|piece| piece.start <= display)
            .max(1)
            - 1;
        let piece = &self.pieces[row];
        (row, piece.line.x_for_index(display - piece.start))
    }

    /// Byte column of the source line closest to horizontal position `x` on
    /// row `row`. Past the end of a row that continues below, the cursor
    /// stays before the row's last character so it is drawn on that row.
    pub(crate) fn column_at(&self, row: usize, x: Pixels) -> usize {
        let row = row.min(self.pieces.len() - 1);
        let piece = &self.pieces[row];
        let line = &piece.line;
        let mut index = line.closest_index_for_x(x);
        let last = line.text.char_indices().next_back().map(|(last, _)| last);
        // GPUI reports the end of the line for any x past the last glyph's
        // start, which would make the right half of the last character
        // unreachable for placing the cursor before it.
        if index == line.len()
            && let Some(last) = last
            && (row + 1 < self.pieces.len() || x < (line.x_for_index(last) + line.width()) / 2.0)
        {
            index = last;
        }
        self.tabs.to_source(piece.start + index)
    }

    /// The parts of the byte columns `columns` on each row, as the row and
    /// the horizontal span. An empty range gives its position on its row.
    pub(crate) fn spans(&self, columns: Range<usize>) -> Vec<(usize, Pixels, Pixels)> {
        let from = self.tabs.to_display(columns.start);
        let to = self.tabs.to_display(columns.end).max(from);
        let (first, _) = self.place(columns.start);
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
            let x = |index: usize| piece.line.x_for_index(index.min(end) - piece.start);
            out.push((row, x(low), x(high)));
        }
        out
    }
}

#[derive(Default)]
pub(crate) struct LineCache {
    version: u64,
    syntax_generation: u64,
    style: Option<TextStyle>,
    rows: HashMap<usize, Rc<ShapedRow>>,
}

impl LineCache {
    /// Drops cached rows when the text or the way it is shaped has changed.
    ///
    /// Returns whether the font settings changed, which invalidates measured
    /// content widths.
    pub(crate) fn validate(
        &mut self,
        version: u64,
        syntax_generation: u64,
        style: &TextStyle,
    ) -> bool {
        let style_changed = self.style.as_ref() != Some(style);
        if style_changed
            || self.version != version
            || self.syntax_generation != syntax_generation
            || self.rows.len() > MAX_CACHED_ROWS
        {
            self.rows.clear();
            self.version = version;
            self.syntax_generation = syntax_generation;
            if style_changed {
                self.style = Some(style.clone());
            }
        }
        style_changed
    }

    /// The shaped row, from the cache when `marked` does not touch it.
    ///
    /// `marked` is the composing range in columns of this row; rows with
    /// composing text are shaped on demand because the underline is not part
    /// of the cache key. `highlights` are only asked for on a cache miss.
    pub(crate) fn row(
        &mut self,
        buffer: &Buffer,
        row: usize,
        style: &TextStyle,
        marked: Option<Range<usize>>,
        highlights: impl FnOnce() -> Vec<HighlightSpan>,
        window: &Window,
    ) -> Rc<ShapedRow> {
        if marked.is_none()
            && let Some(cached) = self.rows.get(&row)
        {
            return Rc::clone(cached);
        }
        let cacheable = marked.is_none();
        let shaped = Rc::new(shape(buffer, row, style, marked, &highlights(), window));
        if cacheable {
            self.rows.insert(row, Rc::clone(&shaped));
        }
        shaped
    }
}

/// `highlights` are in byte columns of the row, sorted and disjoint.
fn shape(
    buffer: &Buffer,
    row: usize,
    style: &TextStyle,
    marked: Option<Range<usize>>,
    highlights: &[HighlightSpan],
    window: &Window,
) -> ShapedRow {
    let source = buffer.line(row);
    // Slicing before converting keeps a multi-megabyte line from being copied
    // on every edit.
    let limit = source.len_chars().min(MAX_SHAPED_BYTES);
    let mut text = source.slice(..limit).to_string();
    text.truncate(text.trim_end_matches('\n').len());
    let (text, tabs) = expand_tabs(&text, style.tab_width);

    if text.is_empty() {
        return ShapedRow {
            pieces: vec![Piece {
                start: 0,
                line: ShapedLine::default(),
            }],
            tabs,
        };
    }

    let to_display = |column: usize| tabs.to_display(column).min(text.len());
    let segments = highlights.iter().map(|span| {
        (
            to_display(span.range.start)..to_display(span.range.end),
            span.highlight,
        )
    });
    let marked = marked.map(|columns| {
        let start = to_display(columns.start);
        start..to_display(columns.end).max(start)
    });
    let runs = runs(style, text.len(), segments, marked.as_ref());
    let starts: Vec<usize> = style.wrap_columns.map_or_else(Vec::new, |columns| {
        breaks(source.slice(..limit).chars(), style.tab_width, columns)
            .iter()
            .map(|at| at.display.min(text.len()))
            .collect()
    });
    let text_system = window.text_system();
    if starts.is_empty() {
        let line = text_system.shape_line(SharedString::from(text), style.size, &runs, None);
        return ShapedRow {
            pieces: vec![Piece { start: 0, line }],
            tabs,
        };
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
    ShapedRow { pieces, tabs }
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
    segments: impl Iterator<Item = (Range<usize>, Highlight)>,
    marked: Option<&Range<usize>>,
) -> Vec<TextRun> {
    let mut pieces: Vec<(Range<usize>, Option<Highlight>)> = Vec::new();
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
            let mut run = style.styled_run(part.len(), highlight);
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
