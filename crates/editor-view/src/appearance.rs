//! How the editor looks: cursor shape, line numbers, whitespace marks.
//!
//! The choices live in [`Appearance`]; what they mean for single numbers,
//! cursors and characters is plain math here, so it can be tested without a
//! window.

use crate::features::Severity;

/// Width of the line cursor.
pub(crate) const CURSOR_WIDTH: f32 = 2.0;
/// Thickness of the underline cursor.
const UNDERLINE_THICKNESS: f32 = 2.0;
/// Side of the dot that marks a space.
const DOT: f32 = 2.0;
/// Space kept free at both ends of the arrow that marks a tab.
const ARROW_MARGIN: f32 = 2.0;

/// A rectangle as `[x, y, width, height]`, from the top left of its cell.
pub(crate) type Rect = [f32; 4];

/// How the cursor is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    /// A thin bar before the character.
    #[default]
    Line,
    /// A box over the character.
    Block,
    /// A bar under the character.
    Underline,
}

/// Which line numbers the gutter shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineNumbers {
    /// Each line's number.
    #[default]
    On,
    /// The distance from the cursor's line; that line shows its own number.
    Relative,
    /// None; the gutter keeps only the marks of changed lines.
    Off,
}

/// Which spaces and tabs are drawn as marks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Whitespace {
    /// None.
    #[default]
    Off,
    /// Tabs, spaces at the ends of lines and runs of several.
    Boundary,
    /// Those inside the selection.
    Selection,
    /// All of them.
    All,
}

/// Which diagnostics are written out after the end of their line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InlineDiagnostics {
    /// None; the underlines and the hover popup tell.
    Off,
    /// Errors.
    Errors,
    /// Errors and warnings.
    #[default]
    Warnings,
    /// Everything, down to hints.
    All,
}

impl InlineDiagnostics {
    /// Whether a diagnostic of `severity` is written after its line.
    pub(crate) fn shows(self, severity: Severity) -> bool {
        match self {
            Self::Off => false,
            Self::Errors => severity == Severity::Error,
            Self::Warnings => severity <= Severity::Warning,
            Self::All => true,
        }
    }
}

/// The choices that set how an editor looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each switch is a setting of its own"
)]
pub struct Appearance {
    /// How the cursor is drawn.
    pub cursor_shape: CursorShape,
    /// Whether the cursor blinks rather than staying visible.
    pub cursor_blinking: bool,
    /// Which line numbers the gutter shows.
    pub line_numbers: LineNumbers,
    /// Which spaces and tabs are marked.
    pub render_whitespace: Whitespace,
    /// Whether the line of the cursor has a background of its own.
    pub highlight_active_line: bool,
    /// Whether vertical guides mark the indentation levels.
    pub indent_guides: bool,
    /// Whether blocks of code can be folded away.
    pub folding: bool,
    /// Whether the headers of the scopes around the top line stay in view.
    pub sticky_scroll: bool,
    /// How many of those headers show at most.
    pub sticky_max_lines: usize,
    /// Whether an overview of the file sits along the right edge.
    pub minimap: bool,
    /// Pixels for each character in the minimap, from 1 to 3.
    pub minimap_scale: usize,
    /// Which diagnostics are written after the end of their line.
    pub inline_diagnostics: InlineDiagnostics,
    /// Whether the line of a written diagnostic is tinted in its color.
    pub diagnostic_line_highlight: bool,
    /// Whether play buttons in the gutter run the programs and tests of the file.
    pub run_buttons: bool,
    /// Whether a lightbulb in the gutter says that the line of the cursor has code actions.
    pub lightbulb: bool,
    /// Whether the completion list has a panel beside it with the signature
    /// and documentation of the selected item.
    pub completion_docs: bool,
    /// Whether the wheel with Ctrl held zooms the text instead of scrolling it.
    pub mouse_wheel_zoom: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            cursor_shape: CursorShape::Line,
            cursor_blinking: true,
            line_numbers: LineNumbers::On,
            render_whitespace: Whitespace::Off,
            highlight_active_line: true,
            indent_guides: true,
            folding: true,
            sticky_scroll: false,
            sticky_max_lines: 5,
            minimap: false,
            minimap_scale: 1,
            inline_diagnostics: InlineDiagnostics::Warnings,
            diagnostic_line_highlight: true,
            run_buttons: true,
            lightbulb: true,
            completion_docs: true,
            mouse_wheel_zoom: true,
        }
    }
}

impl LineNumbers {
    /// Whether the gutter has room for numbers.
    pub(crate) fn shown(self) -> bool {
        self != Self::Off
    }
}

/// The number shown for line `row` when the cursor is on line `current`;
/// both count from 0.
pub(crate) fn displayed_number(mode: LineNumbers, row: usize, current: usize) -> usize {
    match mode {
        LineNumbers::Relative if row != current => row.abs_diff(current),
        _ => row + 1,
    }
}

/// Width of the block or underline cursor, given the width of the character
/// under it. At the end of a line, or where the character cannot be told
/// from the hints around it, it is half a digit wide.
pub(crate) fn cell_width(character: Option<f32>, digit_width: f32) -> f32 {
    character
        .filter(|width| *width >= 1.0)
        .unwrap_or(digit_width / 2.0)
}

/// The cursor of `shape` in a cell `width` by `height`.
pub(crate) fn cursor_rect(shape: CursorShape, width: f32, height: f32) -> Rect {
    match shape {
        CursorShape::Line => [0.0, 0.0, CURSOR_WIDTH, height],
        CursorShape::Block => [0.0, 0.0, width, height],
        CursorShape::Underline => [
            0.0,
            height - UNDERLINE_THICKNESS,
            width,
            UNDERLINE_THICKNESS,
        ],
    }
}

/// A space or tab to mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    /// Byte column in the line.
    pub column: usize,
    /// Whether it is a tab.
    pub tab: bool,
}

/// The spaces and tabs of `text`, a single line, that `mode` marks.
/// `selected` tells whether a byte column is inside a selection.
///
/// Tabs are always marked in `Boundary` mode, spaces only where they are
/// not a lone gap between words: at either end of the line, or in a run.
pub(crate) fn whitespace_marks(
    text: &str,
    mode: Whitespace,
    selected: impl Fn(usize) -> bool,
) -> Vec<Mark> {
    let mut out = Vec::new();
    if mode == Whitespace::Off {
        return out;
    }
    // Spaces and tabs are ASCII, so bytes never fall inside a character.
    let bytes = text.trim_end_matches(['\n', '\r']).as_bytes();
    let blank = |at: usize| matches!(bytes[at], b' ' | b'\t');
    let mut end = 0;
    while end < bytes.len() {
        if !blank(end) {
            end += 1;
            continue;
        }
        let start = end;
        while end < bytes.len() && blank(end) {
            end += 1;
        }
        let at_edge = start == 0 || end == bytes.len();
        for (column, byte) in (start..end).zip(&bytes[start..end]) {
            let tab = *byte == b'\t';
            let marked = match mode {
                Whitespace::Off => false,
                Whitespace::All => true,
                Whitespace::Boundary => tab || at_edge || end - start > 1,
                Whitespace::Selection => selected(column),
            };
            if marked {
                out.push(Mark { column, tab });
            }
        }
    }
    out
}

/// The rectangles that draw a mark in a cell `width` by `height`: a dot for
/// a space, a line ending in an arrowhead for a tab.
pub(crate) fn mark_rects(tab: bool, width: f32, height: f32) -> impl Iterator<Item = Rect> {
    let mut rects = [[0.0; 4]; 4];
    let count = if tab {
        let margin = ARROW_MARGIN.min(width / 4.0);
        let (from, to) = (margin, width - margin);
        let middle = (height / 2.0).floor();
        rects[0] = [from, middle, to - from, 1.0];
        // Three columns of 5, 3 and 1 pixels make the head.
        for (rect, (tall, offset)) in
            rects[1..]
                .iter_mut()
                .zip([(5.0, 0.0), (3.0, 1.0), (1.0, 2.0)])
        {
            *rect = [to - 3.0 + offset, middle + 0.5 - tall / 2.0, 1.0, tall];
        }
        4
    } else {
        rects[0] = [(width - DOT) / 2.0, (height - DOT) / 2.0, DOT, DOT];
        1
    };
    rects.into_iter().take(count)
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::*;

    fn columns(text: &str, mode: Whitespace, selected: Range<usize>) -> Vec<usize> {
        whitespace_marks(text, mode, |column| selected.contains(&column))
            .iter()
            .map(|mark| mark.column)
            .collect()
    }

    #[test]
    fn numbers_are_absolute_unless_relative() {
        assert_eq!(displayed_number(LineNumbers::On, 4, 9), 5);
        assert_eq!(displayed_number(LineNumbers::Relative, 4, 9), 5);
        assert_eq!(displayed_number(LineNumbers::Relative, 3, 9), 6);
        assert_eq!(displayed_number(LineNumbers::Relative, 12, 9), 3);
        // The cursor's line keeps its own number.
        assert_eq!(displayed_number(LineNumbers::Relative, 9, 9), 10);
        assert!(LineNumbers::Relative.shown());
        assert!(!LineNumbers::Off.shown());
    }

    #[test]
    fn each_level_writes_the_severities_up_to_its_own() {
        let levels = [
            (InlineDiagnostics::Off, [false; 4]),
            (InlineDiagnostics::Errors, [true, false, false, false]),
            (InlineDiagnostics::Warnings, [true, true, false, false]),
            (InlineDiagnostics::All, [true; 4]),
        ];
        let severities = [
            Severity::Error,
            Severity::Warning,
            Severity::Information,
            Severity::Hint,
        ];
        for (level, expected) in levels {
            let shown = severities.map(|severity| level.shows(severity));
            assert_eq!(shown, expected, "{level:?}");
        }
    }

    #[test]
    fn the_cursor_cell_falls_back_to_half_a_digit() {
        assert_eq!(cell_width(Some(9.0), 8.0), 9.0);
        assert_eq!(cell_width(None, 8.0), 4.0);
        assert_eq!(cell_width(Some(0.0), 8.0), 4.0);
    }

    #[test]
    fn cursor_shapes_fill_their_part_of_the_cell() {
        assert_eq!(
            cursor_rect(CursorShape::Line, 9.0, 20.0),
            [0.0, 0.0, 2.0, 20.0]
        );
        assert_eq!(
            cursor_rect(CursorShape::Block, 9.0, 20.0),
            [0.0, 0.0, 9.0, 20.0]
        );
        assert_eq!(
            cursor_rect(CursorShape::Underline, 9.0, 20.0),
            [0.0, 18.0, 9.0, 2.0]
        );
    }

    #[test]
    fn no_marks_when_off() {
        assert_eq!(
            columns(" \t x ", Whitespace::Off, 0..9),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn all_marks_every_space_and_tab() {
        let marks = whitespace_marks("a b\t c\r\n", Whitespace::All, |_| false);
        assert_eq!(
            marks,
            [
                Mark {
                    column: 1,
                    tab: false
                },
                Mark {
                    column: 3,
                    tab: true
                },
                Mark {
                    column: 4,
                    tab: false
                },
            ]
        );
    }

    #[test]
    fn boundary_skips_single_spaces_between_words() {
        // Leading, trailing, and a run of two; the lone gaps stay clear.
        let text = "  let a  = b c ";
        assert_eq!(columns(text, Whitespace::Boundary, 0..0), [0, 1, 7, 8, 14]);
        // Tabs are always marked, even alone between words.
        assert_eq!(columns("a\tb", Whitespace::Boundary, 0..0), [1]);
        // A line of blanks is all edge.
        assert_eq!(columns("   ", Whitespace::Boundary, 0..0), [0, 1, 2]);
    }

    #[test]
    fn selection_marks_only_inside_the_selection() {
        let text = "a b c d";
        assert_eq!(columns(text, Whitespace::Selection, 2..5), [3]);
        assert_eq!(columns(text, Whitespace::Selection, 0..7), [1, 3, 5]);
        assert_eq!(
            columns(text, Whitespace::Selection, 0..0),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn multibyte_text_keeps_byte_columns() {
        // "é" is two bytes, so the space is at byte column 2.
        assert_eq!(columns("é b", Whitespace::All, 0..0), [2]);
    }

    #[test]
    fn marks_stay_inside_their_cell() {
        for (tab, width) in [(false, 8.0), (true, 8.0), (true, 32.0), (true, 4.0)] {
            for [x, y, w, h] in mark_rects(tab, width, 20.0) {
                assert!(x >= 0.0 && x + w <= width, "{tab} {width}: {x} {w}");
                assert!(y >= 0.0 && y + h <= 20.0, "{tab} {width}: {y} {h}");
            }
        }
        assert_eq!(mark_rects(false, 8.0, 20.0).count(), 1);
        assert_eq!(mark_rects(true, 8.0, 20.0).count(), 4);
    }
}
