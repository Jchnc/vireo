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

/// A shaped, tab-expanded line with the mapping back to buffer columns.
pub(crate) struct ShapedRow {
    pub line: ShapedLine,
    tabs: TabMap,
}

impl ShapedRow {
    /// Horizontal position of a byte column of the source line.
    pub(crate) fn x_for_column(&self, column: usize) -> Pixels {
        self.line.x_for_index(self.tabs.to_display(column))
    }

    /// Byte column of the source line closest to horizontal position `x`.
    pub(crate) fn column_for_x(&self, x: Pixels) -> usize {
        let mut display = self.line.closest_index_for_x(x);
        // GPUI reports the end of the line for any x past the last glyph's
        // start, which would make the right half of the last character
        // unreachable for placing the cursor before it.
        if display == self.line.len()
            && let Some((last, _)) = self.line.text.char_indices().next_back()
            && x < (self.line.x_for_index(last) + self.line.width()) / 2.0
        {
            display = last;
        }
        self.tabs.to_source(display)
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
            line: ShapedLine::default(),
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
    let line = window
        .text_system()
        .shape_line(SharedString::from(text), style.size, &runs, None);
    ShapedRow { line, tabs }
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
