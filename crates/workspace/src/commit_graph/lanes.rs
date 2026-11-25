//! Draws the lanes of the graph: the lines that join commits and the nodes that stand for them.
//!
//! One canvas lies over the whole list and paints the rows in view, so a line runs unbroken
//! from one row into the next whatever the rows are made of, and the cost of a frame follows
//! the number of rows on screen, not the length of the history.
//!
//! Every size here is as the interface writes it, before the zoom; the painter scales them where
//! they meet the screen.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use vireo_git::{Edge, GraphRow, PALETTE};
use vireo_ui::form::FieldSize;
use vireo_ui::gpui::{BorderStyle, Styled as _};
use vireo_ui::gpui::{
    Bounds, Corners, Div, Edges, Hsla, Pixels, Point, UniformListScrollHandle, Window, canvas, div,
    point, px, quad, size,
};
use vireo_ui::gpui::{ParentElement as _, PathBuilder};
use vireo_ui::zoom::{self, zoomed};

/// Height of a row of the list, which the rows of the graph follow.
pub(super) const ROW_HEIGHT: f32 = FieldSize::Medium.height();

/// Distance between two lanes.
const LANE_WIDTH: f32 = 14.0;
/// Room before the first lane and after the last.
const MARGIN: f32 = 4.0;
/// Lanes drawn side by side; those beyond are drawn on the last one's place.
const MAX_LANES: u16 = 10;
/// Radius of a commit's node.
const NODE_RADIUS: f32 = 4.0;
/// Radius of the ring around the commit `HEAD` is on.
const HEAD_RADIUS: f32 = 7.0;
/// Width of the lines, and of the ring of a merge.
const STROKE: f32 = 1.75;

/// What the painter reads of the history, shared with the view that loads it.
#[derive(Default)]
pub(super) struct Lanes {
    /// The lane layout of every loaded commit, newest first.
    pub rows: Vec<GraphRow>,
    /// The row of the commit `HEAD` is on, when it is loaded.
    pub head: Option<usize>,
    /// The widest row, in lanes.
    pub widest: u16,
}

/// The lanes, shared between the view and the canvas that paints them.
pub(super) type SharedLanes = Rc<RefCell<Lanes>>;

impl Lanes {
    /// Forgets the rows, as a new history replaces them.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Adds rows read after the others.
    pub(super) fn extend(&mut self, rows: impl IntoIterator<Item = GraphRow>) {
        for row in rows {
            self.widest = self.widest.max(row.width);
            self.rows.push(row);
        }
    }

    /// Width of the column the lanes need, so far.
    pub(super) fn column_width(&self) -> f32 {
        column_width(self.widest)
    }
}

/// Width of a column that holds `lanes` lanes side by side.
pub(super) fn column_width(lanes: u16) -> f32 {
    MARGIN * 2.0 + LANE_WIDTH * f32::from(lanes.clamp(1, MAX_LANES))
}

/// The distance of the middle of `lane` from the left edge of the column.
fn lane_x(lane: u16) -> f32 {
    MARGIN + LANE_WIDTH * (f32::from(lane.min(MAX_LANES - 1)) + 0.5)
}

/// The rows a list `height` tall shows when scrolled `offset` down, with the distance of the
/// first row's top from the top of the list (zero or less).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "counts of rows that fit a screen, from positive pixel sizes"
)]
pub(super) fn visible_rows(offset: f32, height: f32, count: usize) -> (Range<usize>, f32) {
    let scrolled = offset.max(0.0);
    // Whole rows above the first one in view; the cast keeps the integral part of a positive
    // number.
    let skipped = (scrolled / ROW_HEIGHT).floor();
    let first = (skipped as usize).min(count);
    let shown = (height / ROW_HEIGHT).ceil() as usize + 1;
    (
        first..(first + shown).min(count),
        skipped * ROW_HEIGHT - scrolled,
    )
}

/// How a commit's node is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Node {
    /// A dot.
    Commit,
    /// A ring: the commit has more than one parent.
    Merge,
    /// A dot with a halo: the commit `HEAD` is on.
    Head,
}

impl Node {
    fn of(row: &GraphRow, head: bool) -> Self {
        let parents = row
            .edges
            .iter()
            .filter(|edge| matches!(edge, Edge::Fork { .. }))
            .count();
        if head {
            Self::Head
        } else if parents > 1 {
            Self::Merge
        } else {
            Self::Commit
        }
    }
}

/// The row nearest the top of a list scrolled down `scrolled`.
pub(super) fn row_at(scrolled: f32) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a row count"
    )]
    let row = (scrolled.max(0.0) / ROW_HEIGHT).round() as usize;
    row
}

/// The canvas that paints the lanes over a list: `width` wide, from `left` pixels of the list's
/// own left edge, as tall as the list. `colors` are the lane colors in the palette's order.
pub(super) fn overlay(
    lanes: SharedLanes,
    scroll: UniformListScrollHandle,
    colors: [Hsla; PALETTE as usize],
    left: f32,
    width: f32,
) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(left))
        .w(zoomed(width))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let offset = scroll.0.borrow().base_handle.offset().y.as_f32();
                    paint(&lanes.borrow(), offset, &colors, bounds, window);
                },
            )
            .size_full(),
        )
}

fn paint(
    lanes: &Lanes,
    offset: f32,
    colors: &[Hsla; PALETTE as usize],
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let scale = zoom::factor();
    let (rows, first_top) = visible_rows(
        zoom::unscale(-offset),
        zoom::unscale(bounds.size.height.as_f32()),
        lanes.rows.len(),
    );
    window.with_content_mask(Some(vireo_ui::gpui::ContentMask { bounds }), |window| {
        let mut top = bounds.top() + px(first_top * scale);
        for at in rows {
            let origin = point(bounds.left(), top);
            top += px(ROW_HEIGHT * scale);
            let row = &lanes.rows[at];
            paint_lines(window, row, origin, scale, colors);
            paint_node(
                window,
                row,
                Node::of(row, lanes.head == Some(at)),
                origin,
                scale,
                colors,
            );
        }
    });
}

/// The color of palette entry `index`.
fn color_of(colors: &[Hsla; PALETTE as usize], index: u8) -> Hsla {
    colors[usize::from(index % PALETTE)]
}

/// Strokes the lines of one row, a path to each color. They end at the circle of the node, so
/// a ring stays empty inside, and meet it going straight up or down. `scale` is the zoom.
fn paint_lines(
    window: &mut Window,
    row: &GraphRow,
    origin: Point<Pixels>,
    scale: f32,
    colors: &[Hsla; PALETTE as usize],
) {
    let mut paths: Vec<Option<PathBuilder>> = (0..PALETTE).map(|_| None).collect();
    let x = |lane: u16| origin.x + px(lane_x(lane) * scale);
    let (top, bottom, middle) = (
        origin.y,
        origin.y + px(ROW_HEIGHT * scale),
        origin.y + px(ROW_HEIGHT / 2.0 * scale),
    );
    let node = px(NODE_RADIUS * scale);
    let (above, below) = (middle - node, middle + node);
    for edge in &row.edges {
        let (color, from, to) = match *edge {
            Edge::Pass { lane, color } => (color, point(x(lane), top), point(x(lane), bottom)),
            Edge::Join { from, color } => (color, point(x(from), top), point(x(row.lane), above)),
            Edge::Fork { to, color } => (color, point(x(row.lane), below), point(x(to), bottom)),
        };
        let path = paths[usize::from(color % PALETTE)]
            .get_or_insert_with(|| PathBuilder::stroke(px(STROKE * scale)));
        path.move_to(from);
        if from.x == to.x {
            path.line_to(to);
        } else {
            // An S that leaves and arrives straight: both control points are halfway down.
            let halfway = from.y + (to.y - from.y) / 2.0;
            path.cubic_bezier_to(to, point(from.x, halfway), point(to.x, halfway));
        }
    }
    for (color, path) in paths.into_iter().enumerate() {
        if let Some(Ok(path)) = path.map(PathBuilder::build) {
            let index = u8::try_from(color).unwrap_or(0);
            window.paint_path(path, color_of(colors, index));
        }
    }
}

fn paint_node(
    window: &mut Window,
    row: &GraphRow,
    node: Node,
    origin: Point<Pixels>,
    scale: f32,
    colors: &[Hsla; PALETTE as usize],
) {
    let color = color_of(colors, row.color);
    let center = point(
        origin.x + px(lane_x(row.lane) * scale),
        origin.y + px(ROW_HEIGHT / 2.0 * scale),
    );
    let circle = |radius: f32, fill: Hsla, border: f32, border_color: Hsla| {
        quad(
            Bounds::centered_at(
                center,
                size(px(radius * 2.0 * scale), px(radius * 2.0 * scale)),
            ),
            Corners::all(px(radius * scale)),
            fill,
            Edges::all(px(border * scale)),
            border_color,
            BorderStyle::Solid,
        )
    };
    let clear = Hsla::transparent_black();
    match node {
        Node::Commit => window.paint_quad(circle(NODE_RADIUS, color, 0.0, clear)),
        Node::Merge => window.paint_quad(circle(NODE_RADIUS + 0.5, clear, STROKE, color)),
        Node::Head => {
            window.paint_quad(circle(HEAD_RADIUS, clear, 1.5, color.opacity(0.5)));
            window.paint_quad(circle(NODE_RADIUS, color, 0.0, clear));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_top_row_is_the_one_the_list_is_scrolled_to() {
        assert_eq!(row_at(0.0), 0);
        assert_eq!(row_at(2.4 * ROW_HEIGHT), 2);
        assert_eq!(row_at(2.6 * ROW_HEIGHT), 3);
        assert_eq!(row_at(-20.0), 0);
    }

    #[test]
    fn the_column_fits_its_lanes_and_stops_growing() {
        assert!(column_width(1) < column_width(2));
        assert_eq!(column_width(0), column_width(1));
        assert_eq!(column_width(MAX_LANES), column_width(MAX_LANES + 40));
    }

    #[test]
    fn lanes_stand_one_after_the_other_inside_the_column() {
        assert!(lane_x(0) > MARGIN);
        assert!((lane_x(1) - lane_x(0) - LANE_WIDTH).abs() < f32::EPSILON);
        // Lanes past the last one share its place.
        assert_eq!(lane_x(MAX_LANES + 5), lane_x(MAX_LANES - 1));
        assert!(lane_x(MAX_LANES - 1) < column_width(MAX_LANES));
    }

    #[test]
    fn the_rows_in_view_follow_the_scroll() {
        // At the top, the first rows, one more than fit.
        let (rows, top) = visible_rows(0.0, 280.0, 1_000);
        assert_eq!(rows, 0..11);
        assert!(top.abs() < f32::EPSILON);

        // Scrolled by two rows and a half: the third row is cut at the top.
        let (rows, top) = visible_rows(2.5 * ROW_HEIGHT, 280.0, 1_000);
        assert_eq!(rows.start, 2);
        assert!((top + 0.5 * ROW_HEIGHT).abs() < 0.001);
    }

    #[test]
    fn the_rows_in_view_never_pass_the_last_row() {
        let (rows, _) = visible_rows(0.0, 2_800.0, 5);
        assert_eq!(rows, 0..5);
        let (rows, _) = visible_rows(1.0e9, 280.0, 5);
        assert_eq!(rows, 5..5);
        let (rows, _) = visible_rows(0.0, 280.0, 0);
        assert_eq!(rows, 0..0);
        // A list pulled past its top, as a bounce does, shows from the first row.
        assert_eq!(visible_rows(-30.0, 280.0, 100).0.start, 0);
    }

    #[test]
    fn a_merge_is_a_ring_and_head_wins() {
        let mut row = GraphRow::bare();
        assert_eq!(Node::of(&row, false), Node::Commit);
        row.edges = vec![
            Edge::Fork { to: 0, color: 0 },
            Edge::Fork { to: 1, color: 1 },
            Edge::Join { from: 0, color: 0 },
        ];
        assert_eq!(Node::of(&row, false), Node::Merge);
        assert_eq!(Node::of(&row, true), Node::Head);
    }

    #[test]
    fn lanes_keep_the_widest_row() {
        let mut lanes = Lanes::default();
        let mut wide = GraphRow::bare();
        wide.width = 3;
        lanes.extend([GraphRow::bare(), wide, GraphRow::bare()]);
        assert_eq!(lanes.rows.len(), 3);
        assert_eq!(lanes.column_width(), column_width(3));
        lanes.clear();
        assert_eq!(lanes.rows, []);
        assert_eq!(lanes.column_width(), column_width(1));
    }
}
