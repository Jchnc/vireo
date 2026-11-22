//! Font metrics and the cache of shaped lines.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use vireo_editor_core::Buffer;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    App, Font, Hsla, Pixels, ShapedLine, SharedString, TextRun, UnderlineStyle, Window, font, px,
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
        Self {
            font,
            size,
            line_height,
            color: color(cx.vireo_theme().colors.editor_foreground).into(),
            digit_width,
            tab_width,
        }
    }

    fn run(&self, len: usize) -> TextRun {
        TextRun {
            len,
            font: self.font.clone(),
            color: self.color,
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
    style: Option<TextStyle>,
    rows: HashMap<usize, Rc<ShapedRow>>,
}

impl LineCache {
    /// Drops cached rows when the text or the way it is shaped has changed.
    ///
    /// Returns whether the font settings changed, which invalidates measured
    /// content widths.
    pub(crate) fn validate(&mut self, version: u64, style: &TextStyle) -> bool {
        let style_changed = self.style.as_ref() != Some(style);
        if style_changed || self.version != version || self.rows.len() > MAX_CACHED_ROWS {
            self.rows.clear();
            self.version = version;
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
    /// of the cache key.
    pub(crate) fn row(
        &mut self,
        buffer: &Buffer,
        row: usize,
        style: &TextStyle,
        marked: Option<Range<usize>>,
        window: &Window,
    ) -> Rc<ShapedRow> {
        if marked.is_none()
            && let Some(cached) = self.rows.get(&row)
        {
            return Rc::clone(cached);
        }
        let cacheable = marked.is_none();
        let shaped = Rc::new(shape(buffer, row, style, marked, window));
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

    let runs = match marked {
        Some(columns) => {
            let start = tabs.to_display(columns.start).min(text.len());
            let end = tabs.to_display(columns.end).clamp(start, text.len());
            let underlined = TextRun {
                underline: Some(UnderlineStyle {
                    color: Some(style.color),
                    thickness: px(1.0),
                    wavy: false,
                }),
                ..style.run(end - start)
            };
            [style.run(start), underlined, style.run(text.len() - end)]
                .into_iter()
                .filter(|run| run.len > 0)
                .collect()
        }
        None => vec![style.run(text.len())],
    };
    let line = window
        .text_system()
        .shape_line(SharedString::from(text), style.size, &runs, None);
    ShapedRow { line, tabs }
}
