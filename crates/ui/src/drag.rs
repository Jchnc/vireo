//! How fast a view scrolls while a drag is held beyond one of its edges.

/// Scroll speed in pixels per tick for a pointer `distance` beyond an edge.
#[must_use]
pub fn speed(distance: f32, line_height: f32) -> f32 {
    let lines = (distance.abs() / line_height).min(8.0) + 1.0;
    distance.signum() * lines * line_height * 0.25
}

/// How far to scroll in one tick of a drag along one axis, where the pointer is at `position`
/// and the content shows between `low` and `high`: nothing while the pointer is inside, and the
/// farther beyond an edge it is, the more, also when it is far outside the window. Negative
/// scrolls back, towards `low`.
#[must_use]
pub fn step(position: f32, low: f32, high: f32, line_height: f32) -> f32 {
    let beyond = if position < low {
        position - low
    } else if position > high {
        position - high
    } else {
        return 0.0;
    };
    speed(beyond, line_height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_speeds_up_with_distance_and_keeps_direction() {
        assert!(speed(40.0, 20.0) > speed(5.0, 20.0));
        assert!(speed(-40.0, 20.0) < 0.0);
    }

    #[test]
    fn a_drag_scrolls_only_beyond_an_edge_and_toward_it() {
        // Content between 100 and 500: still inside, on either edge.
        assert!(step(300.0, 100.0, 500.0, 20.0).abs() < f32::EPSILON);
        assert!(step(100.0, 100.0, 500.0, 20.0).abs() < f32::EPSILON);
        assert!(step(500.0, 100.0, 500.0, 20.0).abs() < f32::EPSILON);
        // Above or left of it scrolls back, below or right of it forward.
        assert!(step(90.0, 100.0, 500.0, 20.0) < 0.0);
        assert!(step(510.0, 100.0, 500.0, 20.0) > 0.0);
    }

    #[test]
    fn a_drag_keeps_scrolling_with_the_pointer_outside_the_window() {
        // Far above the window, where positions are negative, it still scrolls up, and faster
        // than just over the edge.
        let near = step(80.0, 100.0, 500.0, 20.0);
        let far = step(-300.0, 100.0, 500.0, 20.0);
        assert!(far < near && near < 0.0);
        assert!(step(5000.0, 100.0, 500.0, 20.0) > 0.0);
    }
}
