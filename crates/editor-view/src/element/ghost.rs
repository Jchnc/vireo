//! The blame text drawn after the line of the cursor.

use std::rc::Rc;

use vireo_ui::gpui::{Bounds, Context, Hsla, Pixels, Point, ShapedLine, Window, point, px, size};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::inline::Inline;
use super::lightbulb::BulbMark;
use super::{Grid, shape_text};
use crate::conflicts::opens_conflict;
use crate::lines::{ShapedRow, TextStyle};
use crate::rows::Visible;
use crate::view::EditorView;

/// Space between the end of the line and the text, in digit widths.
const GAP_COLUMNS: f32 = 4.0;
/// How much of the muted text color the blame text keeps.
const OPACITY: f32 = 0.7;

/// The blame text of a frame.
pub(super) struct Ghost {
    pub origin: Point<Pixels>,
    pub line: ShapedLine,
}

impl EditorView {
    /// The blame text after the last row of the cursor's line, when it shows. Remembers where it
    /// is, for the pointer.
    pub(super) fn blame_ghost(
        &mut self,
        (rows, shaped): (&Visible, &[Rc<ShapedRow>]),
        grid: &Grid,
        style: &TextStyle,
        (inline, bulb): (&Inline, &BulbMark),
        (window, cx): (&Window, &Context<Self>),
    ) -> Option<Ghost> {
        self.blame.text = None;
        let head = self.editor().selections().newest().head;
        let row = self.editor.buffer().offset_to_point(head).row;
        let index = rows.index_of(row)?;
        // A line with a diagnostic written after it has no room for the
        // blame as well; the problem is the more urgent of the two. Nor has
        // the line that opens a conflict, which the links to settle it take.
        if self.folds.folded_at(row).is_some()
            || inline.has(row)
            || self.lens.lines.contains(&row)
            || opens_conflict(&self.conflicts.blocks, row)
        {
            return None;
        }
        let text = self.blame_text(row)?;
        let last = shaped.get(index)?.pieces().len().checked_sub(1)?;
        let end = shaped[index].end_x(last);
        let x = bulb.past(
            row,
            grid.origin_x + end + px(GAP_COLUMNS * style.digit_width),
            style,
        );
        let origin = point(x, grid.row_top(row) + px(count(last) * grid.line_height));
        if origin.x >= grid.bounds.right() {
            return None;
        }
        let muted = Hsla::from(color(cx.vireo_theme().colors.text_muted)).opacity(OPACITY);
        let line = shape_text(text, muted, style, window);
        self.blame.text = Some(Bounds::new(
            origin,
            size(line.width(), px(grid.line_height)),
        ));
        Some(Ghost { origin, line })
    }
}

/// A count of rows as pixels.
fn count(rows: usize) -> f32 {
    crate::geometry::count_f32(rows)
}
