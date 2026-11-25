//! Font metrics and the cache of shaped lines.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use vireo_editor_core::Buffer;
use vireo_language::{Highlight, HighlightSpan};
use vireo_ui::gpui::{
    App, Font, FontStyle, FontWeight, Hsla, Pixels, ShapedLine, SharedString, TextRun,
    UnderlineStyle, Window, font, px,
};
use vireo_ui::{ActiveVireoTheme as _, color};

use crate::accents::{AccentRun, RowAccent};
use crate::display::{DisplayMap, Side};
use crate::geometry::{MAX_COLORED_BYTES, MAX_SHAPED_BYTES, expand_tabs};
use crate::inlays::LineHint;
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
        let font = font(editor_font.family);
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font);
        let digit_width = text_system
            .advance(font_id, size, '0')
            .map_or(editor_font.size * 0.6, |advance| advance.width.as_f32());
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
            hint_color: color(theme.colors.text_muted).into(),
            digit_width,
            tab_width,
            wrap_columns: None,
            syntax: Arc::new(syntax),
            accents: Arc::from([]),
        }
    }

    /// The run of an inlay hint's text.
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
pub(crate) struct ShapedRow {
    /// Never empty.
    pieces: Vec<Piece>,
    map: DisplayMap,
    /// Where the backgrounds of the hints go.
    pills: Vec<Pill>,
}

/// The background of an inlay hint.
pub(crate) struct Pill {
    pub row: usize,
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
            .map(|hint| {
                let row = row_at(&pieces, hint.pill.start);
                let piece = &pieces[row];
                let end = hint.pill.end.min(piece.start + piece.line.len());
                Pill {
                    row,
                    from: piece.line.x_for_index(hint.pill.start - piece.start),
                    to: piece.line.x_for_index(end - piece.start),
                    full: hint.full.clone(),
                }
            })
            .collect();
        Self { pieces, map, pills }
    }

    /// The rows of the line, top to bottom.
    pub(crate) fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// The background of each inlay hint.
    pub(crate) fn pills(&self) -> &[Pill] {
        &self.pills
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
        let display = self.map.to_display(column, Side::Caret);
        let row = row_at(&self.pieces, display);
        let piece = &self.pieces[row];
        (row, piece.line.x_for_index(display - piece.start))
    }

    /// Byte column of the source line closest to horizontal position `x` on
    /// row `row`. Past the end of a row that continues below, the cursor
    /// stays before the row's last character so it is drawn on that row.
    /// A position on an inlay hint is the column it is anchored at.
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
        self.map.to_source(piece.start + index)
    }

    /// The parts of the byte columns `columns` on each row, as the row and
    /// the horizontal span. Hints inside the range are covered, those at its
    /// edges are not. An empty range gives its position on its row.
    pub(crate) fn spans(&self, columns: Range<usize>) -> Vec<(usize, Pixels, Pixels)> {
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
            let x = |index: usize| piece.line.x_for_index(index.min(end) - piece.start);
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

#[derive(Default)]
pub(crate) struct LineCache {
    version: u64,
    syntax_generation: u64,
    hints_generation: u64,
    hidden_generation: u64,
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
        hints_generation: u64,
        hidden_generation: u64,
        style: &TextStyle,
    ) -> bool {
        let style_changed = self.style.as_ref() != Some(style);
        if style_changed
            || self.version != version
            || self.syntax_generation != syntax_generation
            || self.hints_generation != hints_generation
            || self.hidden_generation != hidden_generation
            || self.rows.len() > MAX_CACHED_ROWS
        {
            self.rows.clear();
            self.version = version;
            self.syntax_generation = syntax_generation;
            self.hints_generation = hints_generation;
            self.hidden_generation = hidden_generation;
            if style_changed {
                self.style = Some(style.clone());
            }
        }
        style_changed
    }

    /// Whether `row` is shaped already, so asking for it costs nothing.
    pub(crate) fn contains(&self, row: usize) -> bool {
        self.rows.contains_key(&row)
    }

    /// The shaped row, from the cache when `marked` does not touch it.
    ///
    /// `marked` is the composing range in columns of this row; rows with
    /// composing text are shaped on demand because the underline is not part
    /// of the cache key. `source` is only asked for on a cache miss.
    pub(crate) fn row(
        &mut self,
        buffer: &Buffer,
        row: usize,
        style: &TextStyle,
        marked: Option<Range<usize>>,
        source: impl FnOnce() -> RowSource,
        window: &Window,
    ) -> Rc<ShapedRow> {
        let cacheable = marked.is_none();
        if cacheable && let Some(cached) = self.rows.get(&row) {
            return Rc::clone(cached);
        }
        let shaped = Rc::new(shape(buffer, row, style, marked, &source(), window));
        if cacheable {
            self.rows.insert(row, Rc::clone(&shaped));
        }
        shaped
    }
}

fn shape(
    buffer: &Buffer,
    row: usize,
    style: &TextStyle,
    marked: Option<Range<usize>>,
    input: &RowSource,
    window: &Window,
) -> ShapedRow {
    let source = buffer.line(row);
    // Slicing before converting keeps a multi-megabyte line from being copied
    // on every edit.
    let limit = source.len_chars().min(MAX_SHAPED_BYTES);
    let mut text = source.slice(..limit).to_string();
    text.truncate(text.trim_end_matches('\n').len());
    let (text, tabs) = expand_tabs(&text, style.tab_width);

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
        let start = to_display(columns.start);
        start..to_display(columns.end).max(start)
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
        source.slice(..limit).chars(),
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

/// `runs`, which cover the tab-expanded text, with a run for each inlay hint
/// inserted where `map` placed it.
fn with_hint_runs(style: &TextStyle, runs: Vec<TextRun>, map: &DisplayMap) -> Vec<TextRun> {
    if map.hints().is_empty() {
        return runs;
    }
    let mut out = Vec::with_capacity(runs.len() + 2 * map.hints().len());
    let mut hints = map.hints().iter().peekable();
    let mut at = 0;
    for mut run in runs {
        let end = at + run.len;
        while let Some(hint) = hints.next_if(|hint| hint.at() < end) {
            let before = hint.at() - at;
            if before > 0 {
                out.push(TextRun {
                    len: before,
                    ..run.clone()
                });
                run.len -= before;
                at = hint.at();
            }
            out.push(style.hint_run(hint.range.len()));
        }
        if run.len > 0 {
            out.push(run);
        }
        at = end;
    }
    out.extend(hints.map(|hint| style.hint_run(hint.range.len())));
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
}
