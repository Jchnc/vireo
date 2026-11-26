//! Painting the text of a drawing: the lines of a text element and the label of a shape. Text
//! is shaped as it is painted, so a line is the unit everything about it is built on.

use vireo_scratchpad::LINE_HEIGHT;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{App, Hsla, Pixels, Point, TextAlign, TextRun, Window, font, point, px};

/// The smallest letters that are painted, in pixels.
const LEAST_FONT: f32 = 3.0;

/// How the lines of a text sit in its box.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::scratchpad) enum Align {
    /// Each line starts at the left of the box.
    Left,
    /// Each line is in the middle of the widest.
    Center,
}

/// What `paint_lines` paints and where.
#[derive(Clone, Copy)]
pub(in crate::scratchpad) struct Block<'a> {
    /// The text, in lines.
    pub text: &'a str,
    /// Where the top left corner of the box of the text is.
    pub at: Point<Pixels>,
    /// How high the letters are.
    pub size: Pixels,
    /// How wide the box is, which the lines are centered in.
    pub width: Pixels,
    /// How the lines sit in the box.
    pub align: Align,
    /// What color the letters are.
    pub color: Hsla,
}

/// Paints the lines of `text` in letters `size` high, the first line with its box's top left
/// at `at` and the box `width` wide, which is what the lines are centered in.
pub(in crate::scratchpad) fn paint_lines(window: &mut Window, cx: &mut App, block: &Block<'_>) {
    let Block {
        text,
        at,
        size,
        width,
        align,
        color,
    } = *block;
    if size < px(LEAST_FONT) {
        return;
    }
    let family = cx.theme().font_family.clone();
    let line_height = size * LINE_HEIGHT;
    for (row, line) in text.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let run = TextRun {
            len: line.len(),
            font: font(family.clone()),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_line(line.to_owned().into(), size, &[run], None);
        let left = match align {
            Align::Left => px(0.0),
            Align::Center => (width - shaped.width) / 2.0,
        };
        #[allow(clippy::cast_precision_loss)]
        let top = line_height * row as f32;
        let _ = shaped.paint(
            point(at.x + left, at.y + top),
            line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}
