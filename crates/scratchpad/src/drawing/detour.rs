//! The way around shapes for an elbow arrow, found by a search over a sparse grid.
//!
//! The lines of the grid are only where a route could usefully turn: the lines the arrow leaves
//! and arrives by, a lane beside each side of each shape, and the middle of each gap between
//! shapes. Where lines cross are the nodes, so the grid is as many lines as there are shapes and
//! not as many as there are units of canvas, and a route is found in a fraction of a
//! millisecond for a handful of shapes. The search is A* over a node and the way it was entered
//! by, which is what makes a turn cost more than a straight run, so that a route prefers fewer
//! corners to a few units shorter.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use super::geometry::Pt;
use super::route::{Block, LANE, STUB, cleaned, crosses};

/// What a corner costs, as the length of route that is as bad, in canvas units.
const CORNER: f32 = 40.0;
/// Costs are counted in sixteenths of a canvas unit, which an integer holds.
const SCALE: f32 = 16.0;
/// The most nodes looked at before the search gives up, for a drawing where it cannot get out.
const MOST_NODES: usize = 20_000;
/// Two lines closer than this are one line.
const SAME: f32 = 0.01;
/// How far inside a block a point is before it is in it, so that a line along its edge is not.
const EDGE: f32 = 1e-3;

/// A way of going along a line of the grid: right, left, down, up.
type Dir = u8;
const RIGHT: Dir = 0;
const LEFT: Dir = 1;
const DOWN: Dir = 2;
const UP: Dir = 3;
/// What the end node is left by, which is no way along the grid.
const ARRIVED: Dir = 4;

/// The lines of the grid across one axis, from the least to the most.
fn lines(mut values: Vec<f32>) -> Vec<f32> {
    values.sort_by(f32::total_cmp);
    values.dedup_by(|a, b| (*a - *b).abs() < SAME);
    values
}

/// The lines of one axis: where `from` and `to` are, a lane outside each block, and the middle of
/// each gap between the blocks along the axis, when there is room in it for a lane.
fn axis_lines(key: usize, ends: [f32; 2], blocks: &[Block]) -> Vec<f32> {
    let mut values = ends.to_vec();
    let mut spans: Vec<(f32, f32)> = blocks.iter().map(|b| (b.0[key], b.1[key])).collect();
    for (low, high) in &spans {
        values.push(low - LANE);
        values.push(high + LANE);
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut reach = f32::MIN;
    for (low, high) in spans {
        if reach > f32::MIN && low - reach > 2.0 * LANE {
            values.push(f32::midpoint(reach, low));
        }
        reach = reach.max(high);
    }
    lines(values)
}

/// Whether the point is inside one of the blocks.
fn inside(p: Pt, blocks: &[Block]) -> bool {
    blocks.iter().any(|(min, max)| {
        p[0] > min[0] + EDGE && p[0] < max[0] - EDGE && p[1] > min[1] + EDGE && p[1] < max[1] - EDGE
    })
}

/// The grid: its lines and the blocks it goes around.
struct Grid<'a> {
    xs: Vec<f32>,
    ys: Vec<f32>,
    blocks: &'a [Block],
}

/// A place on the grid: the index of the line across and the one down.
type Node = (usize, usize);

impl Grid<'_> {
    fn at(&self, (x, y): Node) -> Pt {
        [self.xs[x], self.ys[y]]
    }

    fn index_of(lines: &[f32], value: f32) -> Option<usize> {
        lines.iter().position(|line| (line - value).abs() < SAME)
    }

    /// The node next to `node` going `dir`, when the run to it is clear of the blocks.
    fn step(&self, node: Node, dir: Dir) -> Option<Node> {
        let (x, y) = node;
        let next = match dir {
            RIGHT => (x + 1, y),
            LEFT => (x.checked_sub(1)?, y),
            DOWN => (x, y + 1),
            _ => (x, y.checked_sub(1)?),
        };
        if next.0 >= self.xs.len() || next.1 >= self.ys.len() {
            return None;
        }
        let (a, b) = (self.at(node), self.at(next));
        (!inside(b, self.blocks) && !self.blocks.iter().any(|block| crosses(a, b, *block)))
            .then_some(next)
    }
}

/// The direction an arrow leaves in, going `forward` along the axis it leaves by.
fn direction(vertical: bool, forward: f32) -> Dir {
    match (vertical, forward < 0.0) {
        (false, false) => RIGHT,
        (false, true) => LEFT,
        (true, false) => DOWN,
        (true, true) => UP,
    }
}

/// A state of the search: where it is and the way it came.
type State = (Node, Dir);

/// The path from `from` to `to` by right angles that leaves going `forward` along its axis, which
/// is up or down when `vertical` and to the left or the right otherwise, arrives going the same
/// way, and goes through none of `blocks`: the cheapest by its length and its corners. It runs
/// out of `from` and into `to` a short way before it turns. `None` when there is no way.
pub(super) fn detour(
    (from, to): (Pt, Pt),
    (vertical, forward): (bool, f32),
    blocks: &[Block],
) -> Option<Vec<Pt>> {
    let axis = usize::from(vertical);
    let mut out = from;
    out[axis] += forward * STUB;
    let mut into = to;
    into[axis] -= forward * STUB;
    if inside(out, blocks) || inside(into, blocks) {
        return None;
    }
    let grid = Grid {
        xs: axis_lines(0, [out[0], into[0]], blocks),
        ys: axis_lines(1, [out[1], into[1]], blocks),
        blocks,
    };
    let start = (
        Grid::index_of(&grid.xs, out[0])?,
        Grid::index_of(&grid.ys, out[1])?,
    );
    let goal = (
        Grid::index_of(&grid.xs, into[0])?,
        Grid::index_of(&grid.ys, into[1])?,
    );
    let heading = direction(vertical, forward);
    let corners = search(&grid, (start, heading), (goal, heading))?;
    let mut path = vec![from];
    path.extend(corners.into_iter().map(|node| grid.at(node)));
    path.push(to);
    Some(cleaned(&path))
}

/// The nodes of the cheapest way from `start`, entered going its way, to `goal`, which is left
/// going its way too, where each is a state.
fn search(grid: &Grid<'_>, start: State, goal: State) -> Option<Vec<Node>> {
    let costed = |length: f32| -> u32 {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let scaled = (length * SCALE) as u32;
        scaled
    };
    let aim = grid.at(goal.0);
    // What is left of the way to the goal at least: as the crow flies by right angles.
    let hope = |node: Node| {
        let p = grid.at(node);
        costed((p[0] - aim[0]).abs() + (p[1] - aim[1]).abs())
    };
    let mut best: HashMap<State, u32> = HashMap::from([(start, 0)]);
    let mut came: HashMap<State, State> = HashMap::new();
    let mut open = BinaryHeap::new();
    // The order they were found in breaks ties, so that the same drawing gives the same route.
    let mut found = 0_u32;
    open.push(Reverse((hope(start.0), found, 0_u32, start)));
    let mut looked = 0;
    while let Some(Reverse((_, _, cost, state))) = open.pop() {
        if best.get(&state).is_some_and(|known| *known < cost) {
            continue;
        }
        let (node, heading) = state;
        if node == goal.0 && heading == ARRIVED {
            return Some(nodes_of(&came, state));
        }
        looked += 1;
        if looked > MOST_NODES {
            return None;
        }
        let mut moves: Vec<(State, u32)> = Vec::with_capacity(4);
        if node == goal.0 {
            // Arriving going any other way than the goal is left by costs a corner.
            let turn = if heading == goal.1 { 0.0 } else { CORNER };
            moves.push(((node, ARRIVED), costed(turn)));
        }
        for dir in [RIGHT, LEFT, DOWN, UP] {
            // Doubling back is no route.
            if heading < ARRIVED && heading ^ 1 == dir {
                continue;
            }
            let Some(next) = grid.step(node, dir) else {
                continue;
            };
            let (a, b) = (grid.at(node), grid.at(next));
            let run = (b[0] - a[0]).abs() + (b[1] - a[1]).abs();
            let turn = if dir == heading { 0.0 } else { CORNER };
            moves.push(((next, dir), costed(run + turn)));
        }
        for (next, step) in moves {
            let cost = cost + step;
            if best.get(&next).is_none_or(|known| cost < *known) {
                best.insert(next, cost);
                came.insert(next, state);
                found += 1;
                open.push(Reverse((cost + hope(next.0), found, cost, next)));
            }
        }
    }
    None
}

/// The nodes the search passed through to get to `end`, from the first.
fn nodes_of(came: &HashMap<State, State>, end: State) -> Vec<Node> {
    let mut nodes = vec![end.0];
    let mut at = end;
    while let Some(before) = came.get(&at) {
        if before.0 != at.0 {
            nodes.push(before.0);
        }
        at = *before;
    }
    nodes.reverse();
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goes_through(path: &[Pt], blocks: &[Block]) -> bool {
        path.windows(2)
            .any(|run| blocks.iter().any(|block| crosses(run[0], run[1], *block)))
    }

    fn right_angles(path: &[Pt]) -> bool {
        path.windows(2).all(|pair| {
            (pair[0][0] - pair[1][0]).abs() < 1e-3 || (pair[0][1] - pair[1][1]).abs() < 1e-3
        })
    }

    #[test]
    fn a_way_around_a_shape_in_the_middle_goes_beside_it() {
        let wall = ([100.0, -50.0], [140.0, 50.0]);
        let (from, to) = ([60.0, 0.0], [200.0, 0.0]);
        let path = detour((from, to), (false, 1.0), &[wall]).expect("a way");
        assert_eq!(path.first(), Some(&from));
        assert_eq!(path.last(), Some(&to));
        assert!(!goes_through(&path, &[wall]), "{path:?}");
        assert!(right_angles(&path), "{path:?}");
        // It runs out of the start before it turns, and into the end.
        assert!(path[1][0] >= from[0] + STUB - 1e-3);
        assert!(path[path.len() - 2][0] <= to[0] - STUB + 1e-3);
        // Four corners, the least that gets round: up, along, back.
        assert_eq!(path.len(), 6, "{path:?}");
    }

    #[test]
    fn the_way_between_two_shapes_is_taken_when_it_is_the_shortest() {
        let above = ([100.0, -200.0], [140.0, -20.0]);
        let below = ([100.0, 20.0], [140.0, 200.0]);
        let (from, to) = ([60.0, 0.0], [200.0, 0.0]);
        let path = detour((from, to), (false, 1.0), &[above, below]).expect("a way");
        assert_eq!(path, [from, to], "straight through the gap");
    }

    #[test]
    fn a_way_clears_every_shape_in_a_crowd() {
        // A grid of boxes with lanes between them, the ends on either side.
        let mut blocks = Vec::new();
        for column in 0..4 {
            for row in 0..4 {
                #[allow(clippy::cast_precision_loss)]
                let (x, y) = (100.0 + column as f32 * 80.0, row as f32 * 80.0 - 120.0);
                blocks.push(([x, y], [x + 50.0, y + 50.0]));
            }
        }
        let (from, to) = ([40.0, 20.0], [480.0, 60.0]);
        let path = detour((from, to), (false, 1.0), &blocks).expect("a way");
        assert!(!goes_through(&path, &blocks), "{path:?}");
        assert!(right_angles(&path), "{path:?}");
        assert_eq!(path.first(), Some(&from));
        assert_eq!(path.last(), Some(&to));
    }

    #[test]
    fn an_arrow_leaving_upward_goes_round_on_the_vertical_axis() {
        let wall = ([-50.0, 100.0], [50.0, 140.0]);
        let (from, to) = ([0.0, 60.0], [0.0, 200.0]);
        let path = detour((from, to), (true, 1.0), &[wall]).expect("a way");
        assert!(!goes_through(&path, &[wall]), "{path:?}");
        assert!(path[1][1] >= from[1] + STUB - 1e-3, "it leaves downward");
        // Backward along the axis leaves the other way.
        let back = detour(([0.0, 200.0], [0.0, 60.0]), (true, -1.0), &[wall]).expect("a way");
        assert!(back[1][1] <= 200.0 - STUB + 1e-3, "{back:?}");
    }

    #[test]
    fn no_way_is_found_for_a_start_that_is_walled_in() {
        let around = [
            ([40.0, -60.0], [60.0, 60.0]),
            ([-60.0, -60.0], [-40.0, 60.0]),
            ([-60.0, -60.0], [60.0, -40.0]),
            ([-60.0, 40.0], [60.0, 60.0]),
        ];
        assert_eq!(
            detour(([0.0, 0.0], [300.0, 0.0]), (false, 1.0), &around),
            None
        );
        // An end inside a shape is no start either.
        let all = ([-1000.0, -1000.0], [1000.0, 1000.0]);
        assert_eq!(
            detour(([0.0, 0.0], [300.0, 0.0]), (false, 1.0), &[all]),
            None
        );
    }

    #[test]
    fn the_same_drawing_gives_the_same_route() {
        let blocks = [
            ([100.0, -60.0], [140.0, 60.0]),
            ([200.0, -10.0], [240.0, 100.0]),
        ];
        let way = || detour(([60.0, 0.0], [300.0, 20.0]), (false, 1.0), &blocks);
        assert_eq!(way(), way());
    }

    #[test]
    fn a_search_through_a_hundred_shapes_is_quick() {
        let mut blocks = Vec::new();
        for column in 0..12 {
            for row in 0..9 {
                #[allow(clippy::cast_precision_loss)]
                let (x, y) = (100.0 + column as f32 * 70.0, row as f32 * 70.0 - 300.0);
                blocks.push(([x, y], [x + 40.0, y + 40.0]));
            }
        }
        let started = std::time::Instant::now();
        let path = detour(([40.0, 0.0], [980.0, 30.0]), (false, 1.0), &blocks).expect("a way");
        assert!(!goes_through(&path, &blocks));
        assert!(
            started.elapsed() < std::time::Duration::from_millis(500),
            "{:?}",
            started.elapsed()
        );
    }
}
