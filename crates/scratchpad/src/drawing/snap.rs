//! Snapping: to the grid, and to the edges and middles of other elements while something is
//! moved, with the guides that show what it snapped to.

use super::geometry::Pt;

/// The distance between the lines of the grid, in canvas units.
pub const GRID: f32 = 20.0;

/// A point moved to the nearest crossing of the grid.
pub fn to_grid(p: Pt) -> Pt {
    p.map(|value| (value / GRID).round() * GRID)
}

/// A line drawn to show that something lines up with another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guide {
    /// Whether the line is vertical: it is horizontal otherwise.
    pub vertical: bool,
    /// Where it is across: the x of a vertical line, the y of a horizontal one.
    pub at: f32,
    /// Where it starts along its length.
    pub from: f32,
    /// Where it ends.
    pub to: f32,
}

/// What snapping a box that moves comes to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapped {
    /// How much further the box is to go to line up.
    pub delta: Pt,
    /// What it lines up with.
    pub guides: Vec<Guide>,
}

/// The places of a box that others line up with: its sides and its middle, along one axis.
fn marks(min: f32, max: f32) -> [f32; 3] {
    [min, f32::midpoint(min, max), max]
}

/// How the box `moving`, given by its top left and bottom right, lines up with the `others`
/// when it is within `threshold` of them: the nudge that makes it so, and the guides.
pub fn snap_box(moving: (Pt, Pt), others: &[(Pt, Pt)], threshold: f32) -> Snapped {
    let delta = [0, 1].map(|axis| {
        let own = marks(moving.0[axis], moving.1[axis]);
        let mut best: Option<f32> = None;
        for other in others {
            for mark in marks(other.0[axis], other.1[axis]) {
                for place in own {
                    let off = mark - place;
                    if off.abs() <= threshold && best.is_none_or(|b| off.abs() < b.abs()) {
                        best = Some(off);
                    }
                }
            }
        }
        best.unwrap_or(0.0)
    });
    let placed = (
        [moving.0[0] + delta[0], moving.0[1] + delta[1]],
        [moving.1[0] + delta[0], moving.1[1] + delta[1]],
    );
    let mut guides = Vec::new();
    for other in others {
        for axis in 0..2 {
            let across = 1 - axis;
            for mark in marks(other.0[axis], other.1[axis]) {
                if marks(placed.0[axis], placed.1[axis])
                    .iter()
                    .any(|place| (place - mark).abs() < 0.5)
                {
                    guides.push(Guide {
                        vertical: axis == 0,
                        at: mark,
                        from: placed.0[across].min(other.0[across]),
                        to: placed.1[across].max(other.1[across]),
                    });
                }
            }
        }
    }
    guides.dedup_by(|a, b| a.vertical == b.vertical && (a.at - b.at).abs() < 0.5);
    Snapped { delta, guides }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_goes_to_the_nearest_crossing() {
        assert_eq!(to_grid([9.0, 31.0]), [0.0, 40.0]);
        assert_eq!(to_grid([11.0, -9.0]), [20.0, -0.0]);
    }

    #[test]
    fn a_box_snaps_its_edge_to_the_edge_of_another_within_the_threshold() {
        let other = ([100.0, 0.0], [200.0, 50.0]);
        let snapped = snap_box(([203.0, 300.0], [260.0, 350.0]), &[other], 5.0);
        assert!((snapped.delta[0] + 3.0).abs() < 1e-4, "{:?}", snapped.delta);
        assert_eq!(snapped.delta[1], 0.0, "nothing near vertically");
        assert!(
            snapped
                .guides
                .iter()
                .any(|g| g.vertical && (g.at - 200.0).abs() < 1e-3)
        );
    }

    #[test]
    fn the_middles_line_up_too() {
        let other = ([0.0, 0.0], [100.0, 100.0]);
        let snapped = snap_box(([30.0, 203.0], [70.0, 243.0]), &[other], 6.0);
        // The middle of the box is at x = 50, as the other's is.
        assert!(snapped.delta[0].abs() < 1e-4);
        assert!(
            snapped
                .guides
                .iter()
                .any(|g| g.vertical && (g.at - 50.0).abs() < 1e-3)
        );
    }

    #[test]
    fn what_is_too_far_does_not_snap_and_has_no_guides() {
        let other = ([0.0, 0.0], [100.0, 100.0]);
        let snapped = snap_box(([500.0, 500.0], [550.0, 550.0]), &[other], 5.0);
        assert_eq!(snapped, Snapped::default());
    }

    #[test]
    fn the_nearest_of_several_candidates_wins() {
        let others = [([0.0, 0.0], [10.0, 10.0]), ([100.0, 0.0], [120.0, 10.0])];
        let snapped = snap_box(([103.0, 500.0], [160.0, 540.0]), &others, 6.0);
        assert!((snapped.delta[0] + 3.0).abs() < 1e-4);
    }
}
