//! How an arrow gets from its start to its end: straight, or by right angles.
//!
//! An elbow arrow leaves along one axis, bends, runs across to the line of its end and bends
//! again to arrive along the same axis it left by. Which axis that is is part of the arrow, set
//! when its ends are put: by where the shapes it is tied to are when it is tied, and by where its
//! ends are when it is not. Tied, it leaves and arrives by the middle of a side of the shapes
//! that faces the other end, which is what [`follow`](super::bind::follow) puts its ends at.
//!
//! The run across is halfway by default and may be dragged to either side, which is the arrow's
//! `bend`. An arrow that has not been bent goes around the shapes in its way when halfway would
//! take it through them, the shapes it is tied to and the others near it: it leaves a little
//! way, finds its way between them and arrives from outside, which is kept in the arrow as its
//! `waypoints`. Each run between two corners of such a way can be dragged to either side too, and
//! how far each was is kept as the arrow's `shifts`.

use serde::{Deserialize, Serialize};

use super::detour::detour;
use super::geometry::Pt;
use super::shape::{Element, Shape};

/// How an arrow is drawn between its ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    /// A straight line.
    #[default]
    Straight,
    /// Lines at right angles to each other: along one axis, across, and along it again.
    Elbow,
}

impl Route {
    /// Every route, in the order they are offered.
    pub const ALL: [Self; 2] = [Self::Straight, Self::Elbow];

    /// The name of the route for a tooltip.
    pub fn label(self) -> &'static str {
        match self {
            Self::Straight => "Straight arrow",
            Self::Elbow => "Elbow arrow",
        }
    }
}

/// How far an arrow that goes around shapes runs straight out of the one it leaves and into the
/// one it arrives at, before it turns, in canvas units.
pub(super) const STUB: f32 = 18.0;
/// How far from the shapes the run that goes around them is, past the room they are given.
pub(super) const LANE: f32 = 9.0;

/// A box that an arrow does not cross: its top left corner and its bottom right.
pub type Block = (Pt, Pt);

/// Whether an elbow arrow from `from` to `to` leaves along the vertical axis: when the way
/// across the canvas is longer up or down than sideways.
pub fn leaves_vertically(from: Pt, to: Pt) -> bool {
    (to[1] - from[1]).abs() > (to[0] - from[0]).abs()
}

/// Whether two coordinates are the same one, as far as a path is concerned.
fn same(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

/// The path through `corners` without the corners that repeat one before or lie on the line
/// between their neighbors.
pub(super) fn cleaned(corners: &[Pt]) -> Vec<Pt> {
    let mut path: Vec<Pt> = Vec::with_capacity(corners.len());
    for corner in corners {
        if path.last() != Some(corner) {
            path.push(*corner);
        }
    }
    let mut at = 1;
    while at + 1 < path.len() {
        let (a, b, c) = (path[at - 1], path[at], path[at + 1]);
        let on_line =
            (same(a[0], b[0]) && same(b[0], c[0])) || (same(a[1], b[1]) && same(b[1], c[1]));
        if on_line {
            path.remove(at);
        } else {
            at += 1;
        }
    }
    path
}

/// The corners of the path an elbow arrow takes from `from` to `to`, the ends included, leaving
/// along the vertical axis when `vertical`. The bend is halfway; a path that is straight has
/// only its two ends.
pub fn elbow(from: Pt, to: Pt, vertical: bool) -> Vec<Pt> {
    bent(from, to, vertical, 0.0)
}

/// [`elbow`] with the run across moved `bend` from halfway.
pub fn bent(from: Pt, to: Pt, vertical: bool, bend: f32) -> Vec<Pt> {
    let corners = if vertical {
        let middle = f32::midpoint(from[1], to[1]) + bend;
        [from, [from[0], middle], [to[0], middle], to]
    } else {
        let middle = f32::midpoint(from[0], to[0]) + bend;
        [from, [middle, from[1]], [middle, to[1]], to]
    };
    cleaned(&corners)
}

/// Whether the run from `a` to `b`, which is along an axis, goes through the inside of `block`.
pub(super) fn crosses(a: Pt, b: Pt, (min, max): Block) -> bool {
    a[0].max(b[0]) > min[0]
        && a[0].min(b[0]) < max[0]
        && a[1].max(b[1]) > min[1]
        && a[1].min(b[1]) < max[1]
}

/// Whether the path goes through none of the blocks.
fn clear(path: &[Pt], blocks: &[Block]) -> bool {
    path.windows(2)
        .all(|run| !blocks.iter().any(|block| crosses(run[0], run[1], *block)))
}

/// The path an elbow arrow takes from `from` to `to`, leaving along the vertical axis when
/// `vertical`: [`bent`] by `bend`, and when it is not bent and goes through one of `blocks`, the
/// way around them. `forward` is which way along its axis the arrow leaves its shape. The plain
/// path is kept when there is no way around.
pub fn planned(
    (from, to): (Pt, Pt),
    (vertical, forward, bend): (bool, f32, f32),
    blocks: &[Block],
) -> Vec<Pt> {
    let direct = bent(from, to, vertical, bend);
    if bend != 0.0 || clear(&direct, blocks) {
        return direct;
    }
    detour((from, to), (vertical, forward), blocks).unwrap_or(direct)
}

/// The box of `element` grown by `room` on every side, which an arrow tied to it stays outside
/// of.
pub fn block_of(element: &Element, room: f32) -> Option<Block> {
    element.frame().map(|frame| {
        let (min, max) = frame.bounds();
        (
            [min[0] - room, min[1] - room],
            [max[0] + room, max[1] + room],
        )
    })
}

impl Element {
    /// The corners of the path of an arrow, from its start to its end: two points when it is
    /// straight. Empty for what is not an arrow.
    pub fn route_points(&self) -> Vec<Pt> {
        match (&self.shape, self.route) {
            (Shape::Arrow { from, to }, Route::Elbow) if !self.waypoints.is_empty() => {
                let mut path = vec![*from];
                path.extend(&self.waypoints);
                path.push(*to);
                path
            }
            (Shape::Arrow { from, to }, Route::Elbow) => elbow(*from, *to, self.vertical),
            (Shape::Arrow { from, to }, Route::Straight) => vec![*from, *to],
            _ => Vec::new(),
        }
    }

    /// The arrow with the axis an elbow leaves along worked out again from where its ends are;
    /// the same element for anything else. For an arrow whose ends are tied to shapes the axis
    /// comes from [`follow`](super::bind::follow) instead.
    #[must_use]
    pub fn aimed(mut self) -> Self {
        self.vertical = match (&self.shape, self.route) {
            (Shape::Arrow { from, to }, Route::Elbow) => leaves_vertically(*from, *to),
            _ => false,
        };
        self.routed(1.0, &[])
    }

    /// The arrow with the corners of its route worked out again for where its ends are, going
    /// around `blocks` when it leaves its shape `forward`, which is 1 or -1 along its axis. An
    /// arrow whose path is the usual one keeps no corners; so does what is not an elbow. Where
    /// blocks are given the runs of the way around them are moved by the arrow's `shifts`; when
    /// the way has more or fewer runs than it had, the shifts of the runs that are still there
    /// are kept (see [`carried`]). Without blocks nothing is known of what is around the arrow,
    /// and its shifts are left for when it is.
    #[must_use]
    pub fn routed(mut self, forward: f32, blocks: &[Block]) -> Self {
        self.waypoints.clear();
        if let (Shape::Arrow { from, to }, Route::Elbow) = (&self.shape, self.route) {
            let mut path = planned((*from, *to), (self.vertical, forward, self.bend), blocks);
            if !blocks.is_empty() {
                if self.bend == 0.0 && path.len() > 4 {
                    self.shifts = carried(&self.shifts, path.len() - 3);
                    path = shifted(&path, &self.shifts);
                } else {
                    self.shifts.clear();
                }
            }
            if path != elbow(*from, *to, self.vertical) {
                self.waypoints = path[1..path.len() - 1].to_vec();
            }
        }
        self
    }

    /// The runs of the route of an elbow arrow that are held to move it: each one between two
    /// corners that is not at an end of the arrow. The one run across of the usual path, and
    /// every such run of a way around shapes. A path with a corner only, which is what a run
    /// across dragged all the way to an end leaves, holds the run along that end, so that it can
    /// be dragged back. Empty for what is not an elbow, and for a path that has no corner.
    pub fn runs(&self) -> Vec<Run> {
        if self.route != Route::Elbow {
            return Vec::new();
        }
        let path = self.route_points();
        let run_at = |index: usize| {
            let (a, b) = (path[index], path[index + 1]);
            Run {
                index,
                middle: [f32::midpoint(a[0], b[0]), f32::midpoint(a[1], b[1])],
                vertical: same(a[0], b[0]),
                length: (b[0] - a[0]).abs() + (b[1] - a[1]).abs(),
            }
        };
        if path.len() == 3 {
            // One run is along the axis the arrow leaves by and the other across it.
            return (0..2)
                .map(run_at)
                .filter(|run| run.vertical != self.vertical)
                .collect();
        }
        (1..path.len().saturating_sub(2)).map(run_at).collect()
    }

    /// The arrow with its run `index` (see [`runs`](Self::runs)) put where the point `to` is
    /// across it, under the name `id`; the same element renamed for anything that is not an
    /// elbow. The one run across of the usual path is the arrow's `bend`; a run of a way around
    /// shapes is moved from where the search put it, which is what the arrow's `shifts` keep, and
    /// stays between the runs on either side of it.
    #[must_use]
    pub fn with_run_at(&self, index: usize, to: Pt, id: u64) -> Self {
        let mut next = self.clone();
        next.id = id;
        let (Shape::Arrow { from, to: end }, Route::Elbow) = (&self.shape, self.route) else {
            return next.routed(1.0, &[]);
        };
        let path = self.route_points();
        // The usual path has one run across, and so has what that was dragged to an end of.
        if matches!(path.len(), 3 | 4) {
            let (axis, wanted) = if self.vertical {
                (1, to[1])
            } else {
                (0, to[0])
            };
            next.bend = wanted - f32::midpoint(from[axis], end[axis]);
            next.shifts.clear();
            return next.routed(1.0, &[]);
        }
        if (1..path.len().saturating_sub(2)).contains(&index) {
            let runs = path.len() - 3;
            let mut shifts = if self.shifts.len() == runs {
                self.shifts.clone()
            } else {
                vec![0.0; runs]
            };
            let axis = across(path[index], path[index + 1]);
            shifts[index - 1] += slid(&path, index, to[axis] - path[index][axis]);
            next.shifts = shifts;
        }
        next
    }
}

/// A run of the route of an arrow that is held to move it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    /// Which run: the index in the path of the corner it starts at.
    pub index: usize,
    /// The middle of it, which is where it is held.
    pub middle: Pt,
    /// Whether it runs up and down, and so is moved sideways.
    pub vertical: bool,
    /// How long it is, in canvas units.
    pub length: f32,
}

/// The least a run beside the one that is moved is left, in canvas units: a corner is not dragged
/// over the next one, which would take the route back on itself.
const LEAST_RUN: f32 = 6.0;

/// How far the run `index` of `path` can be moved by `by` across itself: `by`, but not so far
/// that a run on either side of it is shorter than [`LEAST_RUN`], or turned over.
fn slid(path: &[Pt], index: usize, by: f32) -> f32 {
    // The runs on either side of it go across the way it is moved.
    let axis = across(path[index], path[index + 1]);
    let (before, after) = (
        path[index][axis] - path[index - 1][axis],
        path[index + 2][axis] - path[index + 1][axis],
    );
    // A run is turned over, or left too short, when the move takes more than it has, which
    // matters where it goes toward the corner at the other end of it.
    let (mut low, mut high) = (f32::MIN, f32::MAX);
    if before >= 0.0 {
        low = low.max(LEAST_RUN - before);
    } else {
        high = high.min(-LEAST_RUN - before);
    }
    if after >= 0.0 {
        high = high.min(after - LEAST_RUN);
    } else {
        low = low.max(after + LEAST_RUN);
    }
    // Where it is now is always a place it may stay, even when a run beside it is short.
    by.clamp(low.min(0.0), high.max(0.0))
}

/// The axis, 0 across and 1 down, that the run from `a` to `b` is moved along: sideways for a
/// run that goes up and down.
fn across(a: Pt, b: Pt) -> usize {
    usize::from(!same(a[0], b[0]))
}

/// The shifts for a way around shapes of `runs` runs between corners from the `shifts` of one
/// that had another number of them, which is how many runs there were when the shapes it goes
/// around were moved. The ways start and end along the same axis and turn at each run, so the
/// first runs of the two are alike and so are the last, and what lies between them is what
/// changes: the first runs keep their shifts, so do the last ones, and a run that is new in
/// between has none. Nothing is kept of a shift of a run that is gone, and nothing at all when
/// every shift is nought.
fn carried(shifts: &[f32], runs: usize) -> Vec<f32> {
    let kept = shifts.len().min(runs);
    let (head, tail) = (kept.div_ceil(2), kept / 2);
    let mut carried = vec![0.0; runs];
    carried[..head].copy_from_slice(&shifts[..head]);
    carried[runs - tail..].copy_from_slice(&shifts[shifts.len() - tail..]);
    if carried.iter().all(|shift| *shift == 0.0) {
        carried.clear();
    }
    carried
}

/// `path` with each of its runs between corners, those that are not at an end, moved by the
/// shift of the same place in `shifts`, as far as it can be (see [`slid`]).
fn shifted(path: &[Pt], shifts: &[f32]) -> Vec<Pt> {
    let mut moved = path.to_vec();
    for (index, shift) in (1..).zip(shifts) {
        let axis = across(moved[index], moved[index + 1]);
        let by = slid(&moved, index, *shift);
        moved[index][axis] += by;
        moved[index + 1][axis] += by;
    }
    cleaned(&moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::Style;

    fn arrow(from: Pt, to: Pt, route: Route) -> Element {
        let style = Style {
            route,
            ..Style::default()
        };
        Element::new(1, Shape::arrow(from, to).expect("long enough"), &style)
    }

    #[test]
    fn an_elbow_goes_along_across_and_along() {
        assert_eq!(
            elbow([0.0, 0.0], [100.0, 40.0], false),
            [[0.0, 0.0], [50.0, 0.0], [50.0, 40.0], [100.0, 40.0]]
        );
        assert_eq!(
            elbow([0.0, 0.0], [40.0, 100.0], true),
            [[0.0, 0.0], [0.0, 50.0], [40.0, 50.0], [40.0, 100.0]]
        );
    }

    #[test]
    fn an_elbow_between_ends_in_line_is_straight() {
        assert_eq!(
            elbow([0.0, 10.0], [100.0, 10.0], false),
            [[0.0, 10.0], [100.0, 10.0]]
        );
        assert_eq!(
            elbow([5.0, 0.0], [5.0, 80.0], true),
            [[5.0, 0.0], [5.0, 80.0]]
        );
        // Leaving along the axis it does not run along gives one bend less to draw.
        assert_eq!(elbow([5.0, 0.0], [5.0, 80.0], false).len(), 2);
    }

    #[test]
    fn the_path_is_always_made_of_horizontal_and_vertical_runs() {
        for (from, to) in [
            ([0.0, 0.0], [30.0, 90.0]),
            ([100.0, 100.0], [0.0, 20.0]),
            ([-5.0, 7.0], [60.0, -80.0]),
        ] {
            for vertical in [false, true] {
                let path = elbow(from, to, vertical);
                assert_eq!(path.first(), Some(&from));
                assert_eq!(path.last(), Some(&to));
                for pair in path.windows(2) {
                    assert!(
                        (pair[0][0] - pair[1][0]).abs() < 1e-3
                            || (pair[0][1] - pair[1][1]).abs() < 1e-3,
                        "{pair:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_axis_is_the_one_the_arrow_goes_further_along() {
        assert!(leaves_vertically([0.0, 0.0], [10.0, 50.0]));
        assert!(!leaves_vertically([0.0, 0.0], [50.0, 10.0]));
        assert!(
            !leaves_vertically([0.0, 0.0], [20.0, 20.0]),
            "a tie goes sideways"
        );
    }

    #[test]
    fn an_arrow_made_as_an_elbow_leaves_along_its_longer_way() {
        let tall = arrow([0.0, 0.0], [10.0, 80.0], Route::Elbow).aimed();
        assert!(tall.vertical);
        let points = tall.route_points();
        assert_eq!(points.len(), 4);
        assert_eq!(points[1], [0.0, 40.0]);
        let wide = arrow([0.0, 0.0], [80.0, 10.0], Route::Elbow).aimed();
        assert!(!wide.vertical);
        assert_eq!(wide.route_points()[1], [40.0, 0.0]);
    }

    #[test]
    fn a_straight_arrow_has_its_two_ends_and_a_rectangle_has_no_route() {
        let straight = arrow([0.0, 0.0], [10.0, 80.0], Route::Straight);
        assert_eq!(straight.route_points(), [[0.0, 0.0], [10.0, 80.0]]);
        let rect = Element::new(
            2,
            Shape::rect([0.0, 0.0], [10.0, 10.0]).expect("big"),
            &Style::default(),
        );
        assert_eq!(rect.route_points(), Vec::<Pt>::new());
    }

    #[test]
    fn the_route_is_kept_by_the_file_only_when_it_is_not_the_usual() {
        let straight = arrow([0.0, 0.0], [10.0, 80.0], Route::Straight);
        let text = serde_json::to_string(&straight).expect("serializes");
        assert!(
            !text.contains("route") && !text.contains("vertical"),
            "{text}"
        );
        let elbow = arrow([0.0, 0.0], [10.0, 80.0], Route::Elbow).aimed();
        let text = serde_json::to_string(&elbow).expect("serializes");
        assert!(text.contains(r#""route":"elbow""#), "{text}");
        assert_eq!(
            serde_json::from_str::<Element>(&text).expect("parses"),
            elbow
        );
    }

    #[test]
    fn dragging_the_run_across_moves_it_from_halfway() {
        assert_eq!(
            bent([0.0, 0.0], [100.0, 40.0], false, 20.0),
            [[0.0, 0.0], [70.0, 0.0], [70.0, 40.0], [100.0, 40.0]]
        );
        assert_eq!(
            bent([0.0, 0.0], [40.0, 100.0], true, -30.0),
            [[0.0, 0.0], [0.0, 20.0], [40.0, 20.0], [40.0, 100.0]]
        );
        // Dragged all the way to an end, the run along that end has no length left.
        assert_eq!(
            bent([0.0, 0.0], [100.0, 40.0], false, -50.0),
            [[0.0, 0.0], [0.0, 40.0], [100.0, 40.0]]
        );
    }

    fn run(arrow: &Element, index: usize) -> Run {
        arrow
            .runs()
            .into_iter()
            .find(|run| run.index == index)
            .expect("a run")
    }

    #[test]
    fn the_run_across_is_held_in_its_middle_and_dragged_to_a_point() {
        let arrow = arrow([0.0, 0.0], [100.0, 40.0], Route::Elbow).aimed();
        assert_eq!(
            arrow.runs(),
            [Run {
                index: 1,
                middle: [50.0, 20.0],
                vertical: true,
                length: 40.0
            }]
        );
        let dragged = arrow.with_run_at(1, [80.0, 500.0], 9);
        assert_eq!(dragged.id, 9);
        assert!((dragged.bend - 30.0).abs() < 1e-4);
        assert_eq!(dragged.route_points()[1], [80.0, 0.0]);
        assert_eq!(run(&dragged, 1).middle, [80.0, 20.0]);
        // Straight in line there is no run across to hold.
        let level = Element::new(
            1,
            Shape::arrow([0.0, 0.0], [100.0, 0.0]).expect("long"),
            &Style {
                route: Route::Elbow,
                ..Style::default()
            },
        )
        .aimed();
        assert_eq!(level.runs(), []);
        let straight = Element::new(
            1,
            Shape::arrow([0.0, 0.0], [100.0, 40.0]).expect("long"),
            &Style::default(),
        );
        assert_eq!(straight.runs(), []);
        assert_eq!(straight.with_run_at(1, [50.0, 0.0], 4).bend, 0.0);
    }

    #[test]
    fn a_run_across_dragged_to_an_end_is_still_held_to_bring_it_back() {
        let usual = arrow([0.0, 0.0], [100.0, 40.0], Route::Elbow).aimed();
        // Out to the end: the run along it is all that is left of the way across.
        let end = usual.with_run_at(1, [100.0, 0.0], 2);
        assert_eq!(
            end.route_points(),
            [[0.0, 0.0], [100.0, 0.0], [100.0, 40.0]]
        );
        let runs = end.runs();
        assert_eq!(
            runs,
            [Run {
                index: 1,
                middle: [100.0, 20.0],
                vertical: true,
                length: 40.0
            }]
        );
        // Dragged back, it is the usual path bent less.
        let back = end.with_run_at(runs[0].index, [30.0, 20.0], 3);
        assert_eq!(back.route_points()[1], [30.0, 0.0]);
        assert_eq!(back.route_points().len(), 4);
        // The same at the start, and for an arrow that leaves up or down.
        let start = usual.with_run_at(1, [0.0, 0.0], 2);
        assert_eq!(
            start.route_points(),
            [[0.0, 0.0], [0.0, 40.0], [100.0, 40.0]]
        );
        assert_eq!(start.runs().len(), 1);
        assert!(start.runs()[0].vertical);
        let tall = arrow([0.0, 0.0], [40.0, 100.0], Route::Elbow).aimed();
        let low = tall.with_run_at(1, [0.0, 100.0], 2);
        assert_eq!(low.route_points().len(), 3);
        let held = low.runs();
        assert_eq!(held.len(), 1);
        assert!(!held[0].vertical, "the run across a way that leaves down");
        let up = low.with_run_at(held[0].index, [0.0, 70.0], 3);
        assert_eq!(up.route_points()[1], [0.0, 70.0]);
    }

    #[test]
    fn the_shifts_of_the_runs_that_remain_are_kept_when_there_are_more_or_fewer_runs() {
        // Fewer runs: the ends keep theirs, what was in between goes.
        assert_eq!(carried(&[1.0, 2.0, 3.0, 4.0, 5.0], 3), [1.0, 2.0, 5.0]);
        assert_eq!(carried(&[1.0, 2.0, 3.0], 1), [1.0]);
        // More runs: the ones that are new have none.
        assert_eq!(carried(&[0.0, 31.0, 7.0], 5), [0.0, 31.0, 0.0, 0.0, 7.0]);
        assert_eq!(carried(&[4.0], 3), [4.0, 0.0, 0.0]);
        // The same number: all of them stay.
        assert_eq!(carried(&[1.0, 2.0, 3.0], 3), [1.0, 2.0, 3.0]);
        // Nothing moved, or nothing to move, is nothing to keep.
        assert_eq!(carried(&[0.0, 0.0, 0.0], 5), Vec::<f32>::new());
        assert_eq!(carried(&[], 3), Vec::<f32>::new());
    }

    #[test]
    fn moving_a_shape_so_the_way_around_has_more_corners_keeps_what_was_dragged() {
        let wall = ([100.0, -50.0], [140.0, 50.0]);
        let long = arrow([60.0, 0.0], [260.0, 0.0], Route::Elbow).aimed();
        let dragged = long
            .routed(1.0, &[wall])
            .with_run_at(1, [95.0, 0.0], 5)
            .routed(1.0, &[wall]);
        assert_eq!(dragged.shifts.len(), 3, "{:?}", dragged.route_points());
        assert!((dragged.route_points()[1][0] - 95.0).abs() < 1e-4);
        // Two shapes that the way goes between: more runs than it had, and the run out of the
        // start is still where it was dragged to.
        let zigzag = [
            ([100.0, -100.0], [140.0, 20.0]),
            ([160.0, -20.0], [200.0, 100.0]),
        ];
        let more = dragged.clone().routed(1.0, &zigzag);
        assert_eq!(more.route_points().len(), 8, "{:?}", more.route_points());
        assert_eq!(more.shifts.len(), 5);
        assert!((more.route_points()[1][0] - 95.0).abs() < 1e-4);
        // Back to the one shape, and the run is still where it was dragged to.
        let fewer = more.routed(1.0, &[wall]);
        assert_eq!(fewer.shifts.len(), 3);
        assert!((fewer.route_points()[1][0] - 95.0).abs() < 1e-4);
        // A route that has no way around any more has no runs to have been moved.
        let clear = dragged.routed(1.0, &[([500.0, 500.0], [510.0, 510.0])]);
        assert_eq!(clear.shifts, Vec::<f32>::new());
    }

    /// An arrow that has to go round a wall, and the wall: out of its start, down past the wall,
    /// along and up again into its end.
    fn round_a_wall() -> (Element, Vec<Block>) {
        let wall = vec![([100.0, -50.0], [140.0, 50.0])];
        let arrow = arrow([60.0, 0.0], [200.0, 0.0], Route::Elbow)
            .aimed()
            .routed(1.0, &wall);
        (arrow, wall)
    }

    #[test]
    fn every_run_of_a_way_around_shapes_is_held_but_the_ends() {
        let (arrow, _) = round_a_wall();
        assert_eq!(arrow.route_points().len(), 6, "{:?}", arrow.route_points());
        let runs = arrow.runs();
        assert_eq!(
            runs.iter().map(|run| run.index).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert!(runs[0].vertical && !runs[1].vertical && runs[2].vertical);
        assert_eq!(runs[1].middle, [136.5, 59.0]);
    }

    #[test]
    fn an_arrow_that_goes_around_shapes_is_as_big_as_its_way() {
        let (arrow, _) = round_a_wall();
        assert_eq!(arrow.extent(), ([60.0, 0.0], [200.0, 59.0]));
        let straight = Element {
            route: Route::Straight,
            ..arrow
        };
        assert_eq!(straight.extent(), ([60.0, 0.0], [200.0, 0.0]));
    }

    #[test]
    fn a_run_of_a_way_around_is_dragged_across_and_the_arrow_keeps_how_far() {
        let (arrow, wall) = round_a_wall();
        let dragged = arrow.with_run_at(2, [130.0, 90.0], 7);
        assert_eq!(dragged.id, 7);
        assert_eq!(dragged.shifts, [0.0, 31.0, 0.0]);
        assert_eq!(dragged.bend, 0.0, "the way around is not the usual bend");
        // The arrow is routed again from where its ends are, and the run is where it was put.
        let routed = dragged.clone().routed(1.0, &wall);
        assert_eq!(
            routed.route_points()[2][1],
            90.0,
            "{:?}",
            routed.route_points()
        );
        assert_eq!(routed.route_points().len(), 6);
        // Moving the shape that was gone round, so the way is the same, leaves it there; a
        // route that has no way around any more has no runs left to have been moved.
        let clear = routed
            .clone()
            .routed(1.0, &[([500.0, 500.0], [510.0, 510.0])]);
        assert_eq!(clear.route_points(), [[60.0, 0.0], [200.0, 0.0]]);
        assert_eq!(clear.shifts, Vec::<f32>::new());
        // Where its ends are being dragged nothing is known of what is around: the shifts stay.
        let longer = routed.with_end(false, [260.0, 0.0], None);
        assert_eq!(longer.shifts, [0.0, 31.0, 0.0]);
    }

    #[test]
    fn a_run_is_not_dragged_over_the_runs_beside_it() {
        let (arrow, wall) = round_a_wall();
        // The run along the bottom is not taken up past the line the ends are on.
        let up = arrow.with_run_at(2, [130.0, -100.0], 2).routed(1.0, &wall);
        assert!(
            (up.route_points()[2][1] - 6.0).abs() < 1e-3,
            "{:?}",
            up.route_points()
        );
        // The run out of the start is not taken past the one that goes along the bottom's end.
        let right = arrow.with_run_at(1, [400.0, 0.0], 2).routed(1.0, &wall);
        let corner = right.route_points()[1][0];
        assert!(corner > 91.0 && corner < 182.0 - 5.0, "{corner}");
        // Taken the other way, the run out of the start keeps its distance from the start.
        let left = arrow.with_run_at(1, [-400.0, 0.0], 2).routed(1.0, &wall);
        assert!((left.route_points()[1][0] - 66.0).abs() < 1e-3);
    }

    #[test]
    fn what_a_run_was_dragged_is_kept_in_the_file_only_when_there_is_some() {
        let (arrow, wall) = round_a_wall();
        let text = serde_json::to_string(&arrow).expect("serializes");
        assert!(!text.contains("shifts"), "{text}");
        let dragged = arrow.with_run_at(2, [130.0, -80.0], 2).routed(1.0, &wall);
        let text = serde_json::to_string(&dragged).expect("serializes");
        assert!(text.contains("shifts"), "{text}");
        assert_eq!(
            serde_json::from_str::<Element>(&text).expect("parses"),
            dragged
        );
    }

    #[test]
    fn a_route_around_shapes_leaves_and_arrives_outside_them_by_right_angles() {
        // Two boxes whose sides overlap sideways, with a gap between them one above the other:
        // an arrow tied to the right of the first and the left of the second would go through
        // both of them.
        let blocks = [
            ([0.0, 0.0], [200.0, 100.0]),
            ([150.0, 110.0], [350.0, 210.0]),
        ];
        let (from, to) = ([206.0, 50.0], [144.0, 160.0]);
        let direct = bent(from, to, false, 0.0);
        assert!(!clear(&direct, &blocks), "the plain route is through them");
        let path = planned((from, to), (false, 1.0, 0.0), &blocks);
        assert_eq!(path.first(), Some(&from));
        assert_eq!(path.last(), Some(&to));
        assert!(clear(&path, &blocks), "{path:?}");
        for pair in path.windows(2) {
            assert!(same(pair[0][0], pair[1][0]) || same(pair[0][1], pair[1][1]));
        }
        // It leaves going away from the first shape and arrives going into the second.
        assert!(path[1][0] > from[0]);
        assert!(path[path.len() - 2][0] < to[0]);
    }

    #[test]
    fn a_bent_route_and_a_route_that_is_clear_are_left_as_they_are() {
        let blocks = [([0.0, 0.0], [100.0, 100.0]), ([300.0, 0.0], [400.0, 100.0])];
        let (from, to) = ([106.0, 50.0], [294.0, 50.0]);
        assert_eq!(planned((from, to), (false, 1.0, 0.0), &blocks), [from, to]);
        let through = ([0.0, 0.0], [400.0, 100.0]);
        assert_eq!(
            planned((from, to), (false, 1.0, 10.0), &[through]),
            bent(from, to, false, 10.0),
            "a bend is the arrow's own choice"
        );
    }

    #[test]
    fn the_corners_of_an_arrow_are_kept_only_when_the_route_is_not_the_usual_one() {
        let plain = arrow([0.0, 0.0], [100.0, 40.0], Route::Elbow).aimed();
        assert_eq!(plain.waypoints.len(), 0);
        let bent = plain.with_run_at(1, [80.0, 0.0], 2);
        assert_eq!(bent.waypoints, [[80.0, 0.0], [80.0, 40.0]]);
        let text = serde_json::to_string(&bent).expect("serializes");
        assert!(
            text.contains("waypoints") && text.contains("bend"),
            "{text}"
        );
        assert_eq!(
            serde_json::from_str::<Element>(&text).expect("parses"),
            bent
        );
        let moved = bent.moved([10.0, 5.0], 3);
        assert_eq!(moved.route_points()[1], [90.0, 5.0]);
        assert!(
            !serde_json::to_string(&plain)
                .expect("serializes")
                .contains("waypoints")
        );
    }
}
