//! How an arrow gets from its start to its end: straight, or by right angles.
//!
//! An elbow arrow leaves along one axis, bends, runs across to the line of its end and bends
//! again to arrive along the same axis it left by. Which axis that is is part of the arrow, set
//! when its ends are put: by where the shapes it is tied to are when it is tied, and by where its
//! ends are when it is not. Tied, it leaves and arrives by the middle of a side of the shapes
//! that faces the other end, which is what [`follow`](super::bind::follow) puts its ends at.

use serde::{Deserialize, Serialize};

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

/// Whether an elbow arrow from `from` to `to` leaves along the vertical axis: when the way
/// across the canvas is longer up or down than sideways.
pub fn leaves_vertically(from: Pt, to: Pt) -> bool {
    (to[1] - from[1]).abs() > (to[0] - from[0]).abs()
}

/// Whether two coordinates are the same one, as far as a path is concerned.
fn same(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

/// The corners of the path an elbow arrow takes from `from` to `to`, the ends included, leaving
/// along the vertical axis when `vertical`. The bend is halfway; a path that is straight has
/// only its two ends.
pub fn elbow(from: Pt, to: Pt, vertical: bool) -> Vec<Pt> {
    let corners = if vertical {
        let middle = f32::midpoint(from[1], to[1]);
        [from, [from[0], middle], [to[0], middle], to]
    } else {
        let middle = f32::midpoint(from[0], to[0]);
        [from, [middle, from[1]], [middle, to[1]], to]
    };
    let mut path: Vec<Pt> = Vec::with_capacity(4);
    for corner in corners {
        if path.last() != Some(&corner) {
            path.push(corner);
        }
    }
    // A corner on the line between its neighbors is no corner.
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

impl Element {
    /// The corners of the path of an arrow, from its start to its end: two points when it is
    /// straight. Empty for what is not an arrow.
    pub fn route_points(&self) -> Vec<Pt> {
        match (&self.shape, self.route) {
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
        self
    }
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
}
