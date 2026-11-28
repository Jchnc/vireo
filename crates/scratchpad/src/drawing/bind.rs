//! Arrows tied to shapes: an end of an arrow that is dropped on a shape stays on its outline,
//! and goes where the shape goes.

use std::sync::Arc;

use super::geometry::{Pt, length, sub};
use super::route::{Block, Route, block_of, leaves_vertically};
use super::shape::{Element, Shape};

/// How far from the outline of the shape an arrow tied to it stops, in canvas units.
pub const BIND_GAP: f32 = 6.0;
/// How far away a point is put on a line that is to reach a side of a shape.
const FAR: f32 = 1.0e5;
/// How much room an elbow arrow leaves around the shapes it is tied to, in canvas units: less than
/// the gap it stops at, so that its ends are outside.
const ROOM: f32 = BIND_GAP / 2.0;

impl Element {
    /// Whether an arrow can be tied to the element: shapes with an inside, text and pictures.
    pub fn is_bindable(&self) -> bool {
        !matches!(self.shape, Shape::Stroke { .. } | Shape::Arrow { .. })
    }

    /// How far a point is from the middle of the element's box in the element's own turn,
    /// counted in the distances from the middle to the outline there: one on the outline,
    /// less inside.
    fn gauge(&self, local: Pt, half: Pt) -> f32 {
        let (x, y) = (
            local[0].abs() / half[0].max(f32::EPSILON),
            local[1].abs() / half[1].max(f32::EPSILON),
        );
        match self.shape {
            Shape::Diamond { .. } => x + y,
            Shape::Ellipse { .. } => x.hypot(y),
            _ => x.max(y),
        }
    }

    /// The place `gap` outside the outline of the element on the line from its middle toward
    /// `toward`, which an arrow tied to it ends at.
    pub fn attach_point(&self, toward: Pt, gap: f32) -> Option<Pt> {
        let frame = self.frame().filter(|_| self.is_bindable())?;
        let local = frame.to_local(toward);
        let reach = self.gauge(local, frame.half);
        let edge = if reach < 1e-4 {
            [frame.half[0], 0.0]
        } else {
            [local[0] / reach, local[1] / reach]
        };
        let on_outline = frame.to_canvas(edge);
        let out = sub(on_outline, frame.center);
        let norm = length(out);
        if norm < f32::EPSILON {
            return Some(on_outline);
        }
        Some([
            on_outline[0] + out[0] / norm * gap,
            on_outline[1] + out[1] / norm * gap,
        ])
    }

    /// Whether `at` is on the element, or within `reach` of it, as far as an arrow's end
    /// dropped there is concerned: anywhere in its box.
    fn is_near(&self, at: Pt, reach: f32) -> bool {
        let Some(frame) = self.frame() else {
            return false;
        };
        let local = frame.to_local(at);
        let grown = [frame.half[0] + reach, frame.half[1] + reach];
        self.gauge(local, grown) <= 1.0
    }

    /// The middle of the element's box.
    pub fn middle(&self) -> Option<Pt> {
        self.frame().map(|frame| frame.center)
    }
}

/// The key of the element on top that an end of an arrow dropped at `at` is tied to, within
/// `reach` of its outline, leaving out the element called `skip`.
pub fn bind_target(
    elements: &[Arc<Element>],
    at: Pt,
    reach: f32,
    skip: Option<u64>,
) -> Option<u64> {
    elements
        .iter()
        .rev()
        .filter(|element| element.is_bindable() && Some(element.key) != skip)
        .find(|element| element.is_near(at, reach))
        .map(|element| element.key)
}

/// A point far from `at` on the line through it along the horizontal axis, or the vertical one,
/// on the side that `toward` is on.
fn along(at: Pt, toward: Pt, vertical: bool) -> Pt {
    let (axis, sign) = if vertical {
        (1, if toward[1] < at[1] { -1.0 } else { 1.0 })
    } else {
        (0, if toward[0] < at[0] { -1.0 } else { 1.0 })
    };
    let mut far = at;
    far[axis] += sign * FAR;
    far
}

/// The arrow with each end that is tied to an element put back on it, where `find` finds the
/// elements by their keys. An end whose element is gone is let go. An elbow arrow goes around the
/// elements it is tied to and no others, which [`follow_among`] adds to.
#[must_use]
pub fn follow<'a>(arrow: &Element, find: impl Fn(u64) -> Option<&'a Element>) -> Element {
    follow_around(arrow, find, &[])
}

/// [`follow`] with the elements found in `stack`, which an elbow arrow goes around as well as
/// the ones it is tied to when they are in its way.
#[must_use]
pub fn follow_among(arrow: &Element, stack: &[Arc<Element>]) -> Element {
    follow_around(
        arrow,
        |key| stack.iter().find(|e| e.key == key).map(AsRef::as_ref),
        stack,
    )
}

/// How far from the straight way between the ends of an arrow a shape may be and still be gone
/// around, in canvas units.
const NEAR: f32 = 240.0;
/// The most shapes an arrow is routed around besides the ones it is tied to, the nearest first,
/// which keeps the search quick in a crowded drawing.
const MOST_OBSTACLES: usize = 40;

/// The boxes of the shapes of `stack`, other than `tied`, that an arrow from `from` to `to` goes
/// around: the ones near its way, nearest first, and none that has an end of the arrow inside it,
/// which is a frame drawn around it rather than a shape in its way.
fn obstacles(stack: &[Arc<Element>], tied: [Option<u64>; 2], (from, to): (Pt, Pt)) -> Vec<Block> {
    let window = (
        [from[0].min(to[0]) - NEAR, from[1].min(to[1]) - NEAR],
        [from[0].max(to[0]) + NEAR, from[1].max(to[1]) + NEAR],
    );
    let middle = [f32::midpoint(from[0], to[0]), f32::midpoint(from[1], to[1])];
    let holds =
        |(min, max): Block, p: Pt| p[0] > min[0] && p[0] < max[0] && p[1] > min[1] && p[1] < max[1];
    let mut near: Vec<(f32, Block)> = stack
        .iter()
        .filter(|element| element.is_bindable() && !tied.contains(&Some(element.key)))
        .filter_map(|element| block_of(element, ROOM))
        .filter(|block| {
            block.1[0] > window.0[0]
                && block.0[0] < window.1[0]
                && block.1[1] > window.0[1]
                && block.0[1] < window.1[1]
                && !holds(*block, from)
                && !holds(*block, to)
        })
        .map(|block| {
            let center = [
                f32::midpoint(block.0[0], block.1[0]),
                f32::midpoint(block.0[1], block.1[1]),
            ];
            (length(sub(center, middle)), block)
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.into_iter()
        .take(MOST_OBSTACLES)
        .map(|(_, block)| block)
        .collect()
}

fn follow_around<'a>(
    arrow: &Element,
    find: impl Fn(u64) -> Option<&'a Element>,
    stack: &[Arc<Element>],
) -> Element {
    let mut next = arrow.clone();
    let Shape::Arrow { from, to } = &mut next.shape else {
        return next;
    };
    let start = arrow.start_bind.and_then(&find);
    let end = arrow.end_bind.and_then(&find);
    if arrow.start_bind.is_some() && start.is_none() {
        next.start_bind = None;
    }
    if arrow.end_bind.is_some() && end.is_none() {
        next.end_bind = None;
    }
    let (old_from, old_to) = (*from, *to);
    if arrow.route == Route::Elbow {
        // It leaves the middle of the side of the shape that faces the other end, along the
        // axis it goes further along, and arrives the same way.
        let from_at = start.and_then(Element::middle).unwrap_or(old_from);
        let to_at = end.and_then(Element::middle).unwrap_or(old_to);
        let vertical = leaves_vertically(from_at, to_at);
        if let Some(point) =
            start.and_then(|target| target.attach_point(along(from_at, to_at, vertical), BIND_GAP))
        {
            *from = point;
        }
        if let Some(point) =
            end.and_then(|target| target.attach_point(along(to_at, from_at, vertical), BIND_GAP))
        {
            *to = point;
        }
        next.vertical = vertical;
        let mut blocks: Vec<Block> = [start, end]
            .into_iter()
            .flatten()
            .filter_map(|target| block_of(target, ROOM))
            .collect();
        // An arrow that is tied to nothing goes where it was drawn to, through what is there.
        if start.is_some() || end.is_some() {
            blocks.extend(obstacles(
                stack,
                [start.map(|e| e.key), end.map(|e| e.key)],
                (*from, *to),
            ));
        }
        let axis = usize::from(vertical);
        let forward = if to_at[axis] < from_at[axis] {
            -1.0
        } else {
            1.0
        };
        return next.routed(forward, &blocks);
    }
    next.waypoints.clear();
    let aim_from = end.and_then(Element::middle).unwrap_or(old_to);
    let aim_to = start.and_then(Element::middle).unwrap_or(old_from);
    if let Some(point) = start.and_then(|target| target.attach_point(aim_from, BIND_GAP)) {
        *from = point;
    }
    if let Some(point) = end.and_then(|target| target.attach_point(aim_to, BIND_GAP)) {
        *to = point;
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::style::Style;

    fn shape(id: u64, shape: Shape) -> Arc<Element> {
        Arc::new(Element::new(id, shape, &Style::default()))
    }

    fn rect(id: u64, min: Pt, max: Pt) -> Arc<Element> {
        shape(id, Shape::rect(min, max).expect("big enough"))
    }

    fn close(a: Pt, b: Pt) -> bool {
        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
    }

    #[test]
    fn an_arrow_stops_a_gap_outside_the_side_it_comes_from() {
        let target = rect(1, [0.0, 0.0], [100.0, 100.0]);
        let at = target
            .attach_point([300.0, 50.0], BIND_GAP)
            .expect("bindable");
        assert!(close(at, [100.0 + BIND_GAP, 50.0]), "{at:?}");
        let above = target.attach_point([50.0, -300.0], 0.0).expect("bindable");
        assert!(close(above, [50.0, 0.0]), "{above:?}");
    }

    #[test]
    fn an_arrow_meets_a_diamond_and_an_ellipse_where_they_are_drawn() {
        let diamond = shape(1, Shape::diamond([0.0, 0.0], [100.0, 100.0]).expect("big"));
        let at = diamond.attach_point([300.0, 50.0], 0.0).expect("bindable");
        assert!(close(at, [100.0, 50.0]), "{at:?}");
        // On the way to a corner of its box the line meets the side, halfway there.
        let slant = diamond.attach_point([200.0, 200.0], 0.0).expect("bindable");
        assert!(close(slant, [75.0, 75.0]), "{slant:?}");
        let ellipse = shape(2, Shape::ellipse([0.0, 0.0], [200.0, 100.0]).expect("big"));
        let at = ellipse.attach_point([0.0, 50.0], 0.0).expect("bindable");
        assert!(close(at, [0.0, 50.0]), "{at:?}");
    }

    #[test]
    fn a_turned_shape_is_met_where_it_is_turned_to() {
        let mut turned = Element::new(
            1,
            Shape::rect([0.0, 0.0], [200.0, 20.0]).expect("big"),
            &Style::default(),
        );
        turned.angle = std::f32::consts::FRAC_PI_2;
        // Turned a quarter it stands 20 wide and 200 high about (100, 10).
        let at = turned.attach_point([100.0, 500.0], 0.0).expect("bindable");
        assert!(close(at, [100.0, 110.0]), "{at:?}");
    }

    fn elbow(id: u64, from: Pt, to: Pt, start: u64, end: u64) -> Element {
        let style = Style {
            route: Route::Elbow,
            ..Style::default()
        };
        let mut arrow = Element::new(id, Shape::arrow(from, to).expect("long"), &style);
        arrow.start_bind = Some(start);
        arrow.end_bind = Some(end);
        arrow
    }

    #[test]
    fn an_elbow_arrow_between_side_by_side_shapes_meets_the_middles_of_their_facing_sides() {
        let a = rect(1, [0.0, 0.0], [100.0, 100.0]);
        let b = rect(2, [300.0, 80.0], [400.0, 180.0]);
        let arrow = elbow(3, [0.0, 0.0], [10.0, 10.0], 1, 2);
        let find = |key: u64| {
            [Some(&*a), Some(&*b)]
                .into_iter()
                .flatten()
                .find(|e| e.key == key)
        };
        let followed = follow(&arrow, find);
        let Shape::Arrow { from, to } = followed.shape else {
            panic!("an arrow");
        };
        assert!(close(from, [100.0 + BIND_GAP, 50.0]), "{from:?}");
        assert!(close(to, [300.0 - BIND_GAP, 130.0]), "{to:?}");
        assert!(!followed.vertical, "it leaves sideways");
    }

    #[test]
    fn an_elbow_arrow_between_shapes_one_above_the_other_leaves_downward() {
        let a = rect(1, [0.0, 0.0], [100.0, 100.0]);
        let b = rect(2, [20.0, 300.0], [120.0, 400.0]);
        let arrow = elbow(3, [0.0, 0.0], [10.0, 10.0], 1, 2);
        let find = |key: u64| {
            [Some(&*a), Some(&*b)]
                .into_iter()
                .flatten()
                .find(|e| e.key == key)
        };
        let followed = follow(&arrow, find);
        let Shape::Arrow { from, to } = followed.shape else {
            panic!("an arrow");
        };
        assert!(close(from, [50.0, 100.0 + BIND_GAP]), "{from:?}");
        assert!(close(to, [70.0, 300.0 - BIND_GAP]), "{to:?}");
        assert!(followed.vertical);
        let points = followed.route_points();
        assert_eq!(points.len(), 4);
        assert!(
            points
                .windows(2)
                .all(|p| (p[0][0] - p[1][0]).abs() < 1e-3 || (p[0][1] - p[1][1]).abs() < 1e-3)
        );
    }

    #[test]
    fn an_elbow_arrow_with_one_end_free_leaves_the_shape_toward_that_end() {
        let a = rect(1, [0.0, 0.0], [100.0, 100.0]);
        let mut arrow = elbow(3, [0.0, 0.0], [260.0, 150.0], 1, 2);
        arrow.end_bind = None;
        let find = |key: u64| (key == 1).then_some(&*a);
        let followed = follow(&arrow, find);
        let Shape::Arrow { from, to } = followed.shape else {
            panic!("an arrow");
        };
        assert!(close(from, [100.0 + BIND_GAP, 50.0]), "{from:?}");
        assert_eq!(to, [260.0, 150.0], "the free end stays");
    }

    #[test]
    fn lines_and_strokes_cannot_be_tied_to() {
        let line = shape(1, Shape::arrow([0.0, 0.0], [10.0, 10.0]).expect("long"));
        assert!(!line.is_bindable());
        assert_eq!(line.attach_point([5.0, 5.0], 0.0), None);
    }

    #[test]
    fn the_shape_on_top_under_the_end_of_an_arrow_is_the_one_it_ties_to() {
        let under = rect(1, [0.0, 0.0], [100.0, 100.0]);
        let over = rect(2, [20.0, 20.0], [60.0, 60.0]);
        let stack = [under, over];
        assert_eq!(bind_target(&stack, [30.0, 30.0], 4.0, None), Some(2));
        assert_eq!(bind_target(&stack, [80.0, 80.0], 4.0, None), Some(1));
        assert_eq!(
            bind_target(&stack, [103.0, 50.0], 4.0, None),
            Some(1),
            "near it counts"
        );
        assert_eq!(bind_target(&stack, [200.0, 50.0], 4.0, None), None);
        assert_eq!(bind_target(&stack, [30.0, 30.0], 4.0, Some(2)), Some(1));
    }

    #[test]
    fn a_tied_arrow_follows_the_shape_and_lets_go_of_one_that_is_gone() {
        let a = rect(1, [0.0, 0.0], [100.0, 100.0]);
        let b = rect(2, [300.0, 0.0], [400.0, 100.0]);
        let mut arrow = Element::new(
            3,
            Shape::arrow([100.0, 50.0], [300.0, 50.0]).expect("long"),
            &Style::default(),
        );
        arrow.start_bind = Some(1);
        arrow.end_bind = Some(2);
        let moved = b.moved([0.0, 200.0], 9);
        let find = |key: u64| {
            [Some(&*a), Some(&moved)]
                .into_iter()
                .flatten()
                .find(|e| e.key == key)
        };
        let followed = follow(&arrow, find);
        let Shape::Arrow { from, to } = followed.shape else {
            panic!("an arrow")
        };
        assert!(
            from[0] > 100.0 && from[1] > 50.0,
            "leaves the first toward the second: {from:?}"
        );
        assert!(
            to[0] < 300.0 && to[1] > 100.0,
            "arrives at the side facing the first: {to:?}"
        );
        let only_a = |key: u64| (key == 1).then_some(&*a);
        let freed = follow(&arrow, only_a);
        assert_eq!(freed.end_bind, None);
        assert_eq!(freed.start_bind, Some(1));
        assert_eq!(arrow.end_bind, Some(2), "the arrow itself is not changed");
    }

    #[test]
    fn an_elbow_arrow_goes_around_the_shapes_it_is_tied_to_instead_of_through_them() {
        let a = rect(1, [0.0, 0.0], [200.0, 100.0]);
        let b = rect(2, [150.0, 110.0], [350.0, 210.0]);
        let arrow = elbow(3, [0.0, 0.0], [10.0, 10.0], 1, 2);
        let find = |key: u64| {
            [Some(&*a), Some(&*b)]
                .into_iter()
                .flatten()
                .find(|e| e.key == key)
        };
        let followed = follow(&arrow, find);
        let points = followed.route_points();
        assert!(points.len() > 4, "{points:?}");
        for shape in [&a, &b] {
            let (min, max) = shape.extent();
            for pair in points.windows(2) {
                let inside = pair[0][0].max(pair[1][0]) > min[0]
                    && pair[0][0].min(pair[1][0]) < max[0]
                    && pair[0][1].max(pair[1][1]) > min[1]
                    && pair[0][1].min(pair[1][1]) < max[1];
                assert!(!inside, "{pair:?} is through {min:?} {max:?}");
            }
        }
        // A bend of the arrow's own is kept as it is.
        let bent = Element {
            bend: 20.0,
            ..arrow.clone()
        };
        let kept = follow(&bent, find);
        assert_eq!(kept.route_points().len(), 4);
    }

    /// An elbow arrow tied to two shapes with a free one between them.
    fn between() -> (Vec<Arc<Element>>, Element) {
        let a = rect(1, [0.0, 0.0], [100.0, 100.0]);
        let b = rect(2, [400.0, 0.0], [500.0, 100.0]);
        let wall = rect(4, [220.0, -40.0], [280.0, 140.0]);
        (vec![a, b, wall], elbow(3, [0.0, 0.0], [10.0, 10.0], 1, 2))
    }

    fn through(points: &[Pt], shape: &Element) -> bool {
        let (min, max) = shape.extent();
        points.windows(2).any(|pair| {
            pair[0][0].max(pair[1][0]) > min[0]
                && pair[0][0].min(pair[1][0]) < max[0]
                && pair[0][1].max(pair[1][1]) > min[1]
                && pair[0][1].min(pair[1][1]) < max[1]
        })
    }

    #[test]
    fn an_elbow_arrow_goes_around_a_shape_that_is_in_its_way_and_not_tied_to() {
        let (stack, arrow) = between();
        let straight = follow(&arrow, |key| {
            stack.iter().find(|e| e.key == key).map(AsRef::as_ref)
        });
        assert!(through(&straight.route_points(), &stack[2]), "tied only");
        let around = follow_among(&arrow, &stack);
        let points = around.route_points();
        assert!(!through(&points, &stack[2]), "{points:?}");
        assert!(points.len() > 4, "{points:?}");
        assert_eq!(points.first(), straight.route_points().first());
        assert_eq!(points.last(), straight.route_points().last());
    }

    #[test]
    fn a_shape_that_is_out_of_the_way_or_a_frame_around_the_arrow_changes_nothing() {
        let (mut stack, arrow) = between();
        let alone = follow_among(&arrow, &stack[..2]);
        // Far from the way between the ends, and a frame that holds both ends.
        stack[2] = rect(4, [220.0, 1500.0], [280.0, 1600.0]);
        stack.push(rect(5, [-50.0, -50.0], [550.0, 150.0]));
        assert_eq!(follow_among(&arrow, &stack), alone);
    }

    #[test]
    fn an_arrow_tied_to_nothing_goes_through_what_is_there() {
        let (stack, _) = between();
        let mut free = elbow(3, [100.0, 50.0], [400.0, 50.0], 1, 2);
        free.start_bind = None;
        free.end_bind = None;
        let followed = follow_among(&free, &stack);
        assert!(through(&followed.route_points(), &stack[2]));
    }
}
