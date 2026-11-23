//! Where the pointer is heading, so that a submenu stays open while the pointer crosses the rows
//! between its parent row and the submenu itself.

/// A point in window space, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Xy {
    pub(super) x: f32,
    pub(super) y: f32,
}

impl Xy {
    pub(super) fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// A rectangle in window space, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Area {
    pub(super) left: f32,
    pub(super) top: f32,
    pub(super) right: f32,
    pub(super) bottom: f32,
}

impl Area {
    fn contains(self, point: Xy) -> bool {
        (self.left..=self.right).contains(&point.x) && (self.top..=self.bottom).contains(&point.y)
    }
}

/// The last two places the pointer was seen, which give the direction it moves in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Trail {
    from: Xy,
    to: Xy,
}

impl Trail {
    /// Notes that the pointer moved to `at`.
    pub(super) fn push(&mut self, at: Xy) {
        if at != self.to {
            self.from = self.to;
            self.to = at;
        }
    }

    /// The step the pointer is taking to reach `now`. `now` may be ahead of the trail, since
    /// the events that note it and that react to it arrive in either order.
    pub(super) fn course(&self, now: Xy) -> (Xy, Xy) {
        if now == self.to {
            (self.from, now)
        } else {
            (self.to, now)
        }
    }
}

/// Whether a pointer that moved from `from` to `to` is on its way into `target`, or already in
/// it: `to` lies in the triangle from `from` to the edge of `target` that faces it.
pub(super) fn heading_into(from: Xy, to: Xy, target: Area) -> bool {
    if target.contains(to) {
        return true;
    }
    let edge = if from.x <= target.left {
        target.left
    } else if from.x >= target.right {
        target.right
    } else {
        return false;
    };
    // A pointer that starts on the edge has no triangle to travel in.
    if (from.x - edge).abs() < f32::EPSILON {
        return false;
    }
    in_triangle(
        to,
        from,
        Xy::new(edge, target.top),
        Xy::new(edge, target.bottom),
    )
}

/// Which side of the line from `b` to `c` the point `a` is on.
fn side(a: Xy, b: Xy, c: Xy) -> f32 {
    (a.x - c.x) * (b.y - c.y) - (b.x - c.x) * (a.y - c.y)
}

/// Whether `point` lies in the triangle `a`, `b`, `c`, edges included.
fn in_triangle(point: Xy, a: Xy, b: Xy, c: Xy) -> bool {
    let signs = [side(point, a, b), side(point, b, c), side(point, c, a)];
    let negative = signs.iter().any(|sign| *sign < 0.0);
    let positive = signs.iter().any(|sign| *sign > 0.0);
    !(negative && positive)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A submenu of 200 by 100 to the right of x = 100, beginning at y = 50.
    const RIGHT: Area = Area {
        left: 100.0,
        top: 50.0,
        right: 300.0,
        bottom: 150.0,
    };

    #[test]
    fn a_pointer_crossing_toward_the_submenu_is_heading_into_it() {
        // From a row at the left, moving right and slightly down.
        assert!(heading_into(
            Xy::new(40.0, 60.0),
            Xy::new(60.0, 70.0),
            RIGHT
        ));
        // Cutting across the rows beneath the parent row, still inside the cone.
        assert!(heading_into(
            Xy::new(40.0, 60.0),
            Xy::new(80.0, 110.0),
            RIGHT
        ));
    }

    #[test]
    fn a_pointer_leaving_the_cone_is_not() {
        // Straight down, to the next row.
        assert!(!heading_into(
            Xy::new(40.0, 60.0),
            Xy::new(40.0, 90.0),
            RIGHT
        ));
        // Steeply down, below where the submenu's edge is reached.
        assert!(!heading_into(
            Xy::new(40.0, 60.0),
            Xy::new(50.0, 200.0),
            RIGHT
        ));
        // Back and away.
        assert!(!heading_into(
            Xy::new(40.0, 60.0),
            Xy::new(10.0, 60.0),
            RIGHT
        ));
    }

    #[test]
    fn a_pointer_in_the_submenu_is_in_it() {
        assert!(heading_into(
            Xy::new(90.0, 60.0),
            Xy::new(150.0, 80.0),
            RIGHT
        ));
    }

    #[test]
    fn a_submenu_to_the_left_works_the_same_way() {
        let left = Area {
            left: 0.0,
            top: 50.0,
            right: 100.0,
            bottom: 150.0,
        };
        assert!(heading_into(
            Xy::new(160.0, 60.0),
            Xy::new(140.0, 70.0),
            left
        ));
        assert!(!heading_into(
            Xy::new(160.0, 60.0),
            Xy::new(160.0, 90.0),
            left
        ));
    }

    #[test]
    fn a_pointer_level_with_the_submenu_has_no_cone() {
        // Starting on the edge, or above the submenu's own span, there is nothing to cross.
        assert!(!heading_into(
            Xy::new(100.0, 60.0),
            Xy::new(120.0, 400.0),
            RIGHT
        ));
        assert!(!heading_into(
            Xy::new(150.0, 20.0),
            Xy::new(160.0, 10.0),
            RIGHT
        ));
    }

    #[test]
    fn the_trail_gives_the_step_in_either_order_of_events() {
        let mut trail = Trail::default();
        trail.push(Xy::new(10.0, 10.0));
        trail.push(Xy::new(20.0, 12.0));
        // The reaction came after the note.
        assert_eq!(
            trail.course(Xy::new(20.0, 12.0)),
            (Xy::new(10.0, 10.0), Xy::new(20.0, 12.0))
        );
        // The reaction came before the note.
        assert_eq!(
            trail.course(Xy::new(30.0, 14.0)),
            (Xy::new(20.0, 12.0), Xy::new(30.0, 14.0))
        );
        // Repeats of one spot leave the direction alone.
        trail.push(Xy::new(20.0, 12.0));
        assert_eq!(trail.from, Xy::new(10.0, 10.0));
    }
}
