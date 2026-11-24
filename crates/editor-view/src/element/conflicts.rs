//! Merge conflicts in a frame: a tint behind each line, an edge along each side, the links on the
//! line that opens a conflict, and a mark for each conflict on the scrollbar.
//!
//! The current side is tinted green and the incoming one blue, the marker lines a little
//! stronger, and the links are written after the `<<<<<<<` line the way the blame is written
//! after a line, in muted text that lights up under the pointer.

use std::rc::Rc;

use vireo_editor_core::conflicts::Conflict;
use vireo_ui::gpui::{
    App, Bounds, Context, Hsla, Pixels, Point, ShapedLine, Window, fill, point, px, size,
};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::{Grid, paint_line, shape_text};
use crate::conflicts::LinkAction;
use crate::geometry::count_f32;
use crate::lines::{ShapedRow, TextStyle};
use crate::rows::Visible;
use crate::view::{Axis, EditorView};

/// Space between the end of the `<<<<<<<` line and the first link, in digit widths.
const GAP_COLUMNS: f32 = 3.0;
/// Space kept free at the view edge.
const EDGE: f32 = 12.0;
/// How much of the muted text color a link keeps.
const LINK_OPACITY: f32 = 0.85;
/// How much of the muted text color the dots between links keep.
const DOT_OPACITY: f32 = 0.45;
/// What stands between two links.
const DOT: &str = "  \u{b7}  ";
/// Width of the edge along the side of a conflict, and the thickness of a link's underline.
const EDGE_WIDTH: f32 = 2.0;
const UNDERLINE: f32 = 1.0;
/// How far under the text the underline of a link sits.
const UNDERLINE_INSET: f32 = 4.0;
/// Height of a conflict's mark on the scrollbar.
const TICK_HEIGHT: f32 = 3.0;

/// The part of a conflict a line belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Current,
    Ancestor,
    Incoming,
}

/// Which part line `line` of `conflict` belongs to, and whether it is a marker line. The
/// `=======` line closes the current side, as the `<<<<<<<` line opens it.
pub(super) fn part_of(conflict: &Conflict, line: usize) -> (Part, bool) {
    if line == conflict.start || line == conflict.separator {
        (Part::Current, true)
    } else if Some(line) == conflict.ancestor {
        (Part::Ancestor, true)
    } else if line == conflict.end {
        (Part::Incoming, true)
    } else if line < conflict.ancestor.unwrap_or(conflict.separator) {
        (Part::Current, false)
    } else if line < conflict.separator {
        (Part::Ancestor, false)
    } else {
        (Part::Incoming, false)
    }
}

/// The theme's merge colors, as the editor paints them.
struct Palette {
    current: [Hsla; 3],
    incoming: [Hsla; 3],
    ancestor: [Hsla; 2],
}

impl Palette {
    fn new(cx: &App) -> Self {
        let merge = cx.vireo_theme().merge_colors();
        let hsla = |value| Hsla::from(color(value));
        Self {
            current: [
                hsla(merge.current),
                hsla(merge.current_header),
                hsla(merge.current_edge),
            ],
            incoming: [
                hsla(merge.incoming),
                hsla(merge.incoming_header),
                hsla(merge.incoming_edge),
            ],
            ancestor: [hsla(merge.ancestor), hsla(merge.ancestor_header)],
        }
    }

    fn tint(&self, part: Part, header: bool) -> Hsla {
        let at = usize::from(header);
        match part {
            Part::Current => self.current[at],
            Part::Incoming => self.incoming[at],
            Part::Ancestor => self.ancestor[at],
        }
    }

    /// The color of the edge along a side; the ancestor has none.
    fn edge(&self, part: Part) -> Option<Hsla> {
        match part {
            Part::Current => Some(self.current[2]),
            Part::Incoming => Some(self.incoming[2]),
            Part::Ancestor => None,
        }
    }
}

/// A piece of text written after a line, with the underline of a link under the pointer.
struct Piece {
    origin: Point<Pixels>,
    line: ShapedLine,
    underline: Option<(Bounds<Pixels>, Hsla)>,
}

/// The conflicts of a frame.
#[derive(Default)]
pub(super) struct ConflictMarks {
    /// Tints behind the lines, from the text area's edge.
    bands: Vec<(Bounds<Pixels>, Hsla)>,
    /// Edges along the sides.
    edges: Vec<(Bounds<Pixels>, Hsla)>,
    pieces: Vec<Piece>,
    /// Marks on the scrollbar.
    ticks: Vec<(Bounds<Pixels>, Hsla)>,
    /// Where each link can be clicked, with its conflict and what it does.
    pub hits: Vec<(Bounds<Pixels>, (usize, LinkAction))>,
}

impl ConflictMarks {
    pub(super) fn paint_bands(&self, window: &mut Window) {
        for (bounds, tint) in &self.bands {
            window.paint_quad(fill(*bounds, *tint));
        }
        for (bounds, color) in &self.edges {
            window.paint_quad(fill(*bounds, *color));
        }
    }

    pub(super) fn paint_links(&self, line_height: Pixels, window: &mut Window, cx: &mut App) {
        for piece in &self.pieces {
            paint_line(&piece.line, piece.origin, line_height, window, cx);
            if let Some((bounds, color)) = piece.underline {
                window.paint_quad(fill(bounds, color));
            }
        }
    }

    pub(super) fn paint_ticks(&self, window: &mut Window) {
        for (bounds, color) in &self.ticks {
            window.paint_quad(fill(*bounds, *color));
        }
    }
}

impl EditorView {
    /// The tints, the links and the scrollbar marks of the conflicts in view. Remembers where
    /// the links are, for the pointer.
    pub(super) fn conflict_marks(
        &mut self,
        rows: &Visible,
        shaped: &[Rc<ShapedRow>],
        grid: &Grid,
        style: &TextStyle,
        (window, cx): (&Window, &Context<Self>),
    ) -> ConflictMarks {
        let mut out = ConflictMarks::default();
        self.conflicts.hits.clear();
        if self.conflicts.blocks.is_empty() {
            return out;
        }
        let palette = Palette::new(cx);
        if let Some((first, last)) = rows.bounds() {
            let blocks = &self.conflicts.blocks;
            let from = blocks.partition_point(|block| block.end < first);
            for (index, conflict) in blocks.iter().enumerate().skip(from) {
                if conflict.start > last {
                    break;
                }
                out.tint_lines(conflict, (first, last), rows, grid, &palette);
                let at = rows.index_of(conflict.start);
                let folded = self.folds.folded_at(conflict.start).is_some();
                if let Some(shaped_row) = at.filter(|_| !folded).and_then(|at| shaped.get(at)) {
                    let hovered = self.conflicts.hovered;
                    out.write_links(
                        (index, conflict),
                        shaped_row,
                        hovered,
                        grid,
                        style,
                        (window, cx),
                    );
                }
            }
        }
        self.conflicts.hits.clone_from(&out.hits);
        out.ticks = self.conflict_ticks(&palette);
        out
    }

    /// A mark on the vertical scrollbar for each conflict: the current color on the left half,
    /// the incoming one on the right. Nothing without a scrollbar.
    fn conflict_ticks(&self, palette: &Palette) -> Vec<(Bounds<Pixels>, Hsla)> {
        let Some(bar) = self.bar(Axis::Vertical) else {
            return Vec::new();
        };
        let total = count_f32(self.rows.total().max(1));
        let half = bar.track.size.width / 2.0;
        let mut ticks = Vec::new();
        for conflict in &self.conflicts.blocks {
            let fraction = count_f32(self.rows.start_of(conflict.start)) / total;
            let top = bar.track.top() + bar.track.size.height * fraction;
            let tick = Bounds::new(point(bar.track.left(), top), size(half, px(TICK_HEIGHT)));
            ticks.push((tick, palette.current[2]));
            ticks.push((
                Bounds::new(point(bar.track.left() + half, top), tick.size),
                palette.incoming[2],
            ));
        }
        ticks
    }
}

impl ConflictMarks {
    /// Tints the visible lines of `conflict` and draws the edges along its sides.
    fn tint_lines(
        &mut self,
        conflict: &Conflict,
        (first, last): (usize, usize),
        rows: &Visible,
        grid: &Grid,
        palette: &Palette,
    ) {
        let text_left = grid.bounds.left() + px(grid.gutter);
        for line in conflict.start.max(first)..=conflict.end.min(last) {
            if !rows.contains(line) {
                continue;
            }
            let (part, header) = part_of(conflict, line);
            let band = grid.band(line);
            self.bands.push((
                Bounds::from_corners(point(text_left, band.top()), band.bottom_right()),
                palette.tint(part, header),
            ));
            if let Some(edge) = palette.edge(part) {
                self.edges.push((
                    Bounds::new(
                        point(text_left, band.top()),
                        size(px(EDGE_WIDTH), band.size.height),
                    ),
                    edge,
                ));
            }
        }
    }

    /// Writes the links after the `<<<<<<<` line, as many as fit.
    fn write_links(
        &mut self,
        (index, conflict): (usize, &Conflict),
        shaped_row: &ShapedRow,
        hovered: Option<(usize, LinkAction)>,
        grid: &Grid,
        style: &TextStyle,
        (window, cx): (&Window, &Context<EditorView>),
    ) {
        let Some(last) = shaped_row.pieces().len().checked_sub(1) else {
            return;
        };
        let colors = &cx.vireo_theme().colors;
        let muted = Hsla::from(color(colors.text_muted));
        let accent = Hsla::from(color(colors.accent));
        let text_left = grid.bounds.left() + px(grid.gutter);
        let text = Bounds::from_corners(
            point(text_left, grid.bounds.top()),
            grid.bounds.bottom_right(),
        );
        let top = grid.row_top(conflict.start) + px(count_f32(last) * grid.line_height);
        let right = text.right() - px(EDGE);
        let mut x = grid.origin_x
            + shaped_row.pieces()[last].line.width()
            + px(GAP_COLUMNS * style.digit_width);
        for (n, action) in LinkAction::ALL.into_iter().enumerate() {
            let lit = hovered == Some((index, action));
            let link = shape_text(
                action.label().to_owned(),
                if lit {
                    accent
                } else {
                    muted.opacity(LINK_OPACITY)
                },
                style,
                window,
            );
            let dot = (n > 0)
                .then(|| shape_text(DOT.to_owned(), muted.opacity(DOT_OPACITY), style, window));
            let dot_width = dot.as_ref().map_or(px(0.0), ShapedLine::width);
            if x + dot_width + link.width() > right {
                break;
            }
            if let Some(dot) = dot {
                self.pieces.push(Piece {
                    origin: point(x, top),
                    line: dot,
                    underline: None,
                });
                x += dot_width;
            }
            let area = Bounds::new(point(x, top), size(link.width(), px(grid.line_height)));
            let visible = text.intersect(&area);
            if !visible.is_empty() {
                self.hits.push((visible, (index, action)));
            }
            let underline = lit.then(|| {
                (
                    Bounds::new(
                        point(x, top + px(grid.line_height - UNDERLINE_INSET)),
                        size(link.width(), px(UNDERLINE)),
                    ),
                    accent,
                )
            });
            x += link.width();
            self.pieces.push(Piece {
                origin: area.origin,
                line: link,
                underline,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conflict(ancestor: Option<usize>) -> Conflict {
        Conflict {
            start: 10,
            ancestor,
            separator: 14,
            end: 17,
            current_label: String::new(),
            incoming_label: String::new(),
        }
    }

    #[test]
    fn the_sides_and_their_markers_are_told_apart() {
        let plain = conflict(None);
        let parts: Vec<_> = (10..=17).map(|line| part_of(&plain, line)).collect();
        assert_eq!(
            parts,
            [
                (Part::Current, true),
                (Part::Current, false),
                (Part::Current, false),
                (Part::Current, false),
                (Part::Current, true),
                (Part::Incoming, false),
                (Part::Incoming, false),
                (Part::Incoming, true),
            ]
        );
    }

    #[test]
    fn a_diff3_conflict_has_an_ancestor_between_the_sides() {
        let three = conflict(Some(12));
        assert_eq!(part_of(&three, 11), (Part::Current, false));
        assert_eq!(part_of(&three, 12), (Part::Ancestor, true));
        assert_eq!(part_of(&three, 13), (Part::Ancestor, false));
        assert_eq!(part_of(&three, 14), (Part::Current, true));
        assert_eq!(part_of(&three, 15), (Part::Incoming, false));
    }
}
