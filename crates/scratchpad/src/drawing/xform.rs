//! Boxes that may be turned, and the maps that carry one onto another: moving, resizing and
//! rotating what is picked are all the same thing, a map from the box around it to a new box.

use super::geometry::{Pt, rotate, sub};

/// The side below which a box is not made smaller by dragging, in canvas units.
pub const MIN_SIDE: f32 = 8.0;

/// A box that may be turned: the point it turns about, half of its width and height, and the
/// angle it is turned by, in radians clockwise as the canvas shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// The middle of the box, which is what it turns about.
    pub center: Pt,
    /// Half of its width and height.
    pub half: Pt,
    /// How far it is turned.
    pub angle: f32,
}

impl Frame {
    /// The upright box between two opposite corners.
    pub fn upright(min: Pt, max: Pt) -> Self {
        Self {
            center: [f32::midpoint(min[0], max[0]), f32::midpoint(min[1], max[1])],
            half: [(max[0] - min[0]).abs() / 2.0, (max[1] - min[1]).abs() / 2.0],
            angle: 0.0,
        }
    }

    /// The place on the canvas of a point given relative to the middle, in the box's own turn.
    pub fn to_canvas(&self, local: Pt) -> Pt {
        let turned = rotate(local, [0.0, 0.0], self.angle);
        [self.center[0] + turned[0], self.center[1] + turned[1]]
    }

    /// The place relative to the middle, in the box's own turn, of a point of the canvas.
    pub fn to_local(&self, p: Pt) -> Pt {
        rotate(sub(p, self.center), [0.0, 0.0], -self.angle)
    }

    /// The four corners on the canvas: top left, top right, bottom right, bottom left of the box
    /// as it is before it is turned.
    pub fn corners(&self) -> [Pt; 4] {
        let [hx, hy] = self.half;
        [[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]].map(|c| self.to_canvas(c))
    }

    /// The box of the canvas, not turned, that holds all of this one.
    pub fn bounds(&self) -> (Pt, Pt) {
        let (sin, cos) = self.angle.sin_cos();
        let reach = [
            self.half[0] * cos.abs() + self.half[1] * sin.abs(),
            self.half[0] * sin.abs() + self.half[1] * cos.abs(),
        ];
        (
            [self.center[0] - reach[0], self.center[1] - reach[1]],
            [self.center[0] + reach[0], self.center[1] + reach[1]],
        )
    }

    /// The same box moved by `delta`.
    #[must_use]
    pub fn moved(self, delta: Pt) -> Self {
        Self {
            center: [self.center[0] + delta[0], self.center[1] + delta[1]],
            ..self
        }
    }

    /// The same box turned further by `by`.
    #[must_use]
    pub fn turned(self, by: f32) -> Self {
        Self {
            angle: self.angle + by,
            ..self
        }
    }

    /// The place on the canvas of a handle of the box.
    pub fn handle_at(&self, handle: Handle) -> Pt {
        let [x, y] = handle.sides();
        self.to_canvas([x * self.half[0], y * self.half[1]])
    }
}

/// One of the eight places a box is held by to resize it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Handle {
    /// The top left corner.
    NorthWest,
    /// The middle of the top side.
    North,
    /// The top right corner.
    NorthEast,
    /// The middle of the right side.
    East,
    /// The bottom right corner.
    SouthEast,
    /// The middle of the bottom side.
    South,
    /// The bottom left corner.
    SouthWest,
    /// The middle of the left side.
    West,
}

impl Handle {
    /// Every handle, going clockwise from the top left.
    pub const ALL: [Self; 8] = [
        Self::NorthWest,
        Self::North,
        Self::NorthEast,
        Self::East,
        Self::SouthEast,
        Self::South,
        Self::SouthWest,
        Self::West,
    ];

    /// Which sides the handle is on, as -1 for the left or the top, 1 for the right or the
    /// bottom and 0 for neither.
    pub fn sides(self) -> [f32; 2] {
        match self {
            Self::NorthWest => [-1.0, -1.0],
            Self::North => [0.0, -1.0],
            Self::NorthEast => [1.0, -1.0],
            Self::East => [1.0, 0.0],
            Self::SouthEast => [1.0, 1.0],
            Self::South => [0.0, 1.0],
            Self::SouthWest => [-1.0, 1.0],
            Self::West => [-1.0, 0.0],
        }
    }

    /// Whether the handle is at a corner.
    pub fn is_corner(self) -> bool {
        let [x, y] = self.sides();
        x != 0.0 && y != 0.0
    }
}

/// The handle of `frame` within `reach` of `at`, the nearest when two are.
pub fn handle_at(frame: &Frame, at: Pt, reach: f32, corners_only: bool) -> Option<Handle> {
    Handle::ALL
        .into_iter()
        .filter(|handle| !corners_only || handle.is_corner())
        .map(|handle| {
            let place = frame.handle_at(handle);
            (handle, (at[0] - place[0]).hypot(at[1] - place[1]))
        })
        .filter(|(_, distance)| *distance <= reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(handle, _)| handle)
}

/// How far above the top side of a box the handle that turns it is, in canvas units at a zoom of
/// one; the interface divides by the zoom.
pub const TURN_REACH: f32 = 26.0;

/// Where the handle that turns `frame` is: above the middle of its top side, `gap` away.
pub fn turn_handle(frame: &Frame, gap: f32) -> Pt {
    frame.to_canvas([0.0, -frame.half[1] - gap])
}

/// A map from one box to another: a point at some place in the first goes to the same place in
/// the second, so that dragging a handle stretches everything in the box with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Map {
    /// The box before.
    pub from: Frame,
    /// The box after.
    pub to: Frame,
    /// Whether the map turns the box over along each of its sides, which dragging a handle
    /// past the other side does.
    pub flip: [bool; 2],
}

impl Map {
    /// The map that moves a box by `delta`.
    pub fn translation(frame: Frame, delta: Pt) -> Self {
        Self {
            from: frame,
            to: frame.moved(delta),
            flip: [false; 2],
        }
    }

    /// The map that moves everything by `delta`.
    pub fn shift(delta: Pt) -> Self {
        Self::translation(Frame::upright([0.0, 0.0], [1.0, 1.0]), delta)
    }

    /// The map that turns a box by `by` radians about its middle.
    pub fn rotation(frame: Frame, by: f32) -> Self {
        Self {
            from: frame,
            to: frame.turned(by),
            flip: [false; 2],
        }
    }

    /// The map that results from dragging `handle` of a box to the canvas point `to`: the side or
    /// the corner across stays where it is, or with `from_center` the middle of the box does, and
    /// the box grows to both sides of it. With `keep_ratio` the box keeps its proportions, and
    /// dragging past the side across turns the box over.
    pub fn resizing(
        frame: Frame,
        handle: Handle,
        to: Pt,
        (keep_ratio, from_center): (bool, bool),
    ) -> Self {
        let [sx, sy] = handle.sides();
        let pointer = frame.to_local(to);
        // The place of the side across, which is where the pointer is measured from, and how
        // many times the way from it to the pointer the box grows.
        let (anchor, growth) = if from_center {
            ([0.0, 0.0], 2.0)
        } else {
            ([-sx * frame.half[0], -sy * frame.half[1]], 1.0)
        };
        let mut span = [
            if sx == 0.0 {
                2.0 * frame.half[0]
            } else {
                (pointer[0] - anchor[0]) * sx * growth
            },
            if sy == 0.0 {
                2.0 * frame.half[1]
            } else {
                (pointer[1] - anchor[1]) * sy * growth
            },
        ];
        let flip = [span[0] < 0.0, span[1] < 0.0];
        span = [span[0].abs().max(MIN_SIDE), span[1].abs().max(MIN_SIDE)];
        if keep_ratio && frame.half[0] > 0.0 && frame.half[1] > 0.0 {
            let ratio = (span[0] / (2.0 * frame.half[0])).max(span[1] / (2.0 * frame.half[1]));
            span = [
                (2.0 * frame.half[0] * ratio).max(MIN_SIDE),
                (2.0 * frame.half[1] * ratio).max(MIN_SIDE),
            ];
        }
        // The middle of the new box in the old box's own turn: the old middle when it grows from
        // there, else halfway between the anchor and the far side, which is on the pointer's side
        // of the anchor.
        let way = |side: f32, flipped: bool| match (side == 0.0, flipped) {
            (true, _) => 0.0,
            (false, false) => side,
            (false, true) => -side,
        };
        let far = [
            anchor[0] + way(sx, flip[0]) * span[0],
            anchor[1] + way(sy, flip[1]) * span[1],
        ];
        let middle = if from_center {
            [0.0, 0.0]
        } else {
            [
                if sx == 0.0 {
                    0.0
                } else {
                    f32::midpoint(anchor[0], far[0])
                },
                if sy == 0.0 {
                    0.0
                } else {
                    f32::midpoint(anchor[1], far[1])
                },
            ]
        };
        Self {
            from: frame,
            to: Frame {
                center: frame.to_canvas(middle),
                half: [span[0] / 2.0, span[1] / 2.0],
                angle: frame.angle,
            },
            flip: [flip[0] && sx != 0.0, flip[1] && sy != 0.0],
        }
    }

    /// The place a canvas point goes to.
    pub fn point(&self, p: Pt) -> Pt {
        let local = self.from.to_local(p);
        let unit = [
            if self.from.half[0] > f32::EPSILON {
                local[0] / self.from.half[0]
            } else {
                0.0
            },
            if self.from.half[1] > f32::EPSILON {
                local[1] / self.from.half[1]
            } else {
                0.0
            },
        ];
        let sign = |flipped: bool| if flipped { -1.0 } else { 1.0 };
        self.to.to_canvas([
            unit[0] * sign(self.flip[0]) * self.to.half[0],
            unit[1] * sign(self.flip[1]) * self.to.half[1],
        ])
    }

    /// By how much the map stretches along the two sides of the box.
    pub fn stretch(&self) -> Pt {
        [
            if self.from.half[0] > f32::EPSILON {
                self.to.half[0] / self.from.half[0]
            } else {
                1.0
            },
            if self.from.half[1] > f32::EPSILON {
                self.to.half[1] / self.from.half[1]
            } else {
                1.0
            },
        ]
    }

    /// How far the map turns what it carries.
    pub fn turn(&self) -> f32 {
        self.to.angle - self.from.angle
    }

    /// Whether the map leaves everything where it is.
    pub fn is_identity(&self) -> bool {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        near(self.from.center[0], self.to.center[0])
            && near(self.from.center[1], self.to.center[1])
            && near(self.from.half[0], self.to.half[0])
            && near(self.from.half[1], self.to.half[1])
            && near(self.from.angle, self.to.angle)
            && self.flip == [false; 2]
    }
}

/// `angle` as the nearest multiple of `step`, for turning with a key held.
pub fn snapped_angle(angle: f32, step: f32) -> f32 {
    (angle / step).round() * step
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Pt, b: Pt) -> bool {
        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
    }

    fn frame() -> Frame {
        Frame::upright([100.0, 100.0], [300.0, 200.0])
    }

    #[test]
    fn a_frame_goes_to_the_canvas_and_back_whatever_its_turn() {
        let turned = frame().turned(0.7);
        let p = [123.0, 456.0];
        assert!(close(turned.to_canvas(turned.to_local(p)), p));
    }

    #[test]
    fn the_bounds_of_a_turned_frame_hold_its_corners() {
        let turned = frame().turned(std::f32::consts::FRAC_PI_2);
        let (min, max) = turned.bounds();
        assert!(
            close(min, [150.0, 50.0]) && close(max, [250.0, 250.0]),
            "{min:?} {max:?}"
        );
        for corner in frame().turned(0.4).corners() {
            let (min, max) = frame().turned(0.4).bounds();
            assert!(corner[0] >= min[0] - 1e-3 && corner[0] <= max[0] + 1e-3);
            assert!(corner[1] >= min[1] - 1e-3 && corner[1] <= max[1] + 1e-3);
        }
    }

    #[test]
    fn dragging_a_corner_keeps_the_opposite_corner_in_place() {
        let map = Map::resizing(frame(), Handle::SouthEast, [400.0, 260.0], (false, false));
        assert!(close(map.point([100.0, 100.0]), [100.0, 100.0]));
        assert!(close(map.point([300.0, 200.0]), [400.0, 260.0]));
        let map = Map::resizing(frame(), Handle::NorthWest, [50.0, 70.0], (false, false));
        assert!(close(map.point([300.0, 200.0]), [300.0, 200.0]));
        assert!(close(map.point([100.0, 100.0]), [50.0, 70.0]));
    }

    #[test]
    fn dragging_a_side_changes_only_that_side() {
        let map = Map::resizing(frame(), Handle::East, [500.0, 999.0], (false, false));
        assert!(close(map.point([300.0, 150.0]), [500.0, 150.0]));
        assert!(close(map.point([100.0, 100.0]), [100.0, 100.0]));
        assert!(close(map.point([100.0, 200.0]), [100.0, 200.0]));
    }

    #[test]
    fn dragging_past_the_opposite_side_turns_the_box_over_and_never_collapses_it() {
        let map = Map::resizing(frame(), Handle::SouthEast, [40.0, 30.0], (false, false));
        assert!(close(map.point([100.0, 100.0]), [100.0, 100.0]));
        assert!(close(map.point([300.0, 200.0]), [40.0, 30.0]));
        let tiny = Map::resizing(frame(), Handle::SouthEast, [100.0, 100.0], (false, false));
        assert!(
            tiny.to.half[0] * 2.0 >= MIN_SIDE - 1e-3 && tiny.to.half[1] * 2.0 >= MIN_SIDE - 1e-3
        );
    }

    #[test]
    fn keeping_the_ratio_follows_the_longer_way_the_pointer_went() {
        let map = Map::resizing(frame(), Handle::SouthEast, [500.0, 210.0], (true, false));
        assert!(
            close(map.point([300.0, 200.0]), [500.0, 300.0]),
            "{:?}",
            map.point([300.0, 200.0])
        );
    }

    #[test]
    fn dragging_a_corner_from_the_center_grows_the_box_to_both_sides() {
        let map = Map::resizing(frame(), Handle::SouthEast, [350.0, 225.0], (false, true));
        assert!(close(map.to.center, [200.0, 150.0]), "{:?}", map.to.center);
        assert!(close(map.point([300.0, 200.0]), [350.0, 225.0]));
        assert!(close(map.point([100.0, 100.0]), [50.0, 75.0]));
        // A side that is held alone changes alone, and the opposite side moves as far.
        let side = Map::resizing(frame(), Handle::East, [340.0, 999.0], (false, true));
        assert!(close(side.point([300.0, 150.0]), [340.0, 150.0]));
        assert!(close(side.point([100.0, 150.0]), [60.0, 150.0]));
        assert!(close(side.point([200.0, 100.0]), [200.0, 100.0]));
    }

    #[test]
    fn the_ratio_is_kept_when_resizing_from_the_center_too() {
        let map = Map::resizing(frame(), Handle::SouthEast, [400.0, 210.0], (true, true));
        let [sx, sy] = map.stretch();
        assert!((sx - sy).abs() < 1e-4, "{sx} {sy}");
        assert!(close(map.to.center, frame().center));
        // The way the pointer went further is the one that counts: 100 right of the middle.
        assert!((map.to.half[0] - 200.0).abs() < 1e-3, "{:?}", map.to.half);
    }

    #[test]
    fn a_turned_box_is_resized_from_its_center_in_its_own_turn() {
        let turned = frame().turned(std::f32::consts::FRAC_PI_2);
        let grown = turned.to_canvas([turned.half[0] + 30.0, turned.half[1]]);
        let map = Map::resizing(turned, Handle::SouthEast, grown, (false, true));
        assert!(close(map.to.center, turned.center));
        assert!((map.to.half[0] - (turned.half[0] + 30.0)).abs() < 1e-3);
        assert!((map.to.angle - turned.angle).abs() < f32::EPSILON);
    }

    #[test]
    fn a_turned_frame_is_resized_in_its_own_turn() {
        let turned = frame().turned(std::f32::consts::FRAC_PI_2);
        // Its south east corner, as the canvas shows it.
        let corner = turned.handle_at(Handle::SouthEast);
        let anchor = turned.handle_at(Handle::NorthWest);
        let grown = turned.to_canvas([turned.half[0] + 50.0, turned.half[1]]);
        let map = Map::resizing(turned, Handle::SouthEast, grown, (false, false));
        assert!(close(map.point(anchor), anchor), "the anchor stays");
        assert!(close(map.point(corner), grown));
        assert!((map.to.angle - turned.angle).abs() < f32::EPSILON);
    }

    #[test]
    fn turning_moves_points_about_the_middle() {
        let map = Map::rotation(frame(), std::f32::consts::FRAC_PI_2);
        assert!(close(map.point([200.0, 150.0]), [200.0, 150.0]));
        assert!(close(map.point([300.0, 150.0]), [200.0, 250.0]));
        assert!((map.turn() - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    }

    #[test]
    fn moving_is_the_map_that_adds_the_delta() {
        let map = Map::translation(frame(), [5.0, -7.0]);
        assert!(close(map.point([123.0, 456.0]), [128.0, 449.0]));
        assert!(!map.is_identity());
        assert!(Map::translation(frame(), [0.0, 0.0]).is_identity());
    }

    #[test]
    fn a_handle_is_held_within_reach_and_the_nearest_wins() {
        let frame = frame();
        assert_eq!(
            handle_at(&frame, [102.0, 98.0], 8.0, false),
            Some(Handle::NorthWest)
        );
        assert_eq!(
            handle_at(&frame, [200.0, 101.0], 8.0, false),
            Some(Handle::North)
        );
        assert_eq!(handle_at(&frame, [200.0, 101.0], 8.0, true), None);
        assert_eq!(handle_at(&frame, [200.0, 150.0], 8.0, false), None);
    }

    #[test]
    fn angles_snap_to_the_nearest_step() {
        let step = std::f32::consts::PI / 12.0;
        assert!((snapped_angle(0.30, step) - step).abs() < 1e-6);
        assert!(snapped_angle(0.05, step).abs() < 1e-6);
    }
}
