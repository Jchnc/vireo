//! Where over a group a dragged item would land.

use super::Side;

/// How close to an edge a point must be, as a share of the group, to
/// split there rather than join the group.
const EDGE_SHARE: f32 = 0.25;

/// A part of a group a drop can target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Zone {
    /// Into the group's own tabs.
    Center,
    /// Into a new group on this side.
    Edge(Side),
}

impl Zone {
    /// The zone under the point `(x, y)` of a group `width` by `height`:
    /// an edge when it is near enough to one, the nearest on corners.
    pub(crate) fn at(x: f32, y: f32, width: f32, height: f32) -> Self {
        if width <= 0.0 || height <= 0.0 {
            return Self::Center;
        }
        let (x, y) = (x / width, y / height);
        let edges = [
            (x, Side::Left),
            (1.0 - x, Side::Right),
            (y, Side::Top),
            (1.0 - y, Side::Bottom),
        ];
        let (distance, side) = edges
            .into_iter()
            .fold((f32::INFINITY, Side::Left), |best, edge| {
                if edge.0 < best.0 { edge } else { best }
            });
        if distance < EDGE_SHARE {
            Self::Edge(side)
        } else {
            Self::Center
        }
    }

    /// The part of a group `width` by `height` the zone highlights, as
    /// `(x, y, width, height)`: the half an edge zone would take.
    pub(crate) fn bounds(self, width: f32, height: f32) -> (f32, f32, f32, f32) {
        match self {
            Self::Center => (0.0, 0.0, width, height),
            Self::Edge(Side::Left) => (0.0, 0.0, width / 2.0, height),
            Self::Edge(Side::Right) => (width / 2.0, 0.0, width / 2.0, height),
            Self::Edge(Side::Top) => (0.0, 0.0, width, height / 2.0),
            Self::Edge(Side::Bottom) => (0.0, height / 2.0, width, height / 2.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f32 = 400.0;
    const H: f32 = 300.0;

    #[test]
    fn the_middle_joins_the_group() {
        assert_eq!(Zone::at(200.0, 150.0, W, H), Zone::Center);
        assert_eq!(Zone::at(110.0, 80.0, W, H), Zone::Center);
    }

    #[test]
    fn near_an_edge_splits_on_that_side() {
        assert_eq!(Zone::at(20.0, 150.0, W, H), Zone::Edge(Side::Left));
        assert_eq!(Zone::at(390.0, 150.0, W, H), Zone::Edge(Side::Right));
        assert_eq!(Zone::at(200.0, 10.0, W, H), Zone::Edge(Side::Top));
        assert_eq!(Zone::at(200.0, 295.0, W, H), Zone::Edge(Side::Bottom));
    }

    #[test]
    fn a_corner_goes_to_the_nearer_edge() {
        // 10 px from the left edge but 40 px from the top: a share of 0.025
        // against 0.13.
        assert_eq!(Zone::at(10.0, 40.0, W, H), Zone::Edge(Side::Left));
        assert_eq!(Zone::at(100.0, 5.0, W, H), Zone::Edge(Side::Top));
    }

    #[test]
    fn an_empty_group_has_only_a_center() {
        assert_eq!(Zone::at(0.0, 0.0, 0.0, 0.0), Zone::Center);
    }

    #[test]
    fn edge_zones_light_the_half_they_would_take() {
        assert_eq!(
            Zone::Edge(Side::Left).bounds(W, H),
            (0.0, 0.0, 200.0, 300.0)
        );
        assert_eq!(
            Zone::Edge(Side::Right).bounds(W, H),
            (200.0, 0.0, 200.0, 300.0)
        );
        assert_eq!(Zone::Edge(Side::Top).bounds(W, H), (0.0, 0.0, 400.0, 150.0));
        assert_eq!(
            Zone::Edge(Side::Bottom).bounds(W, H),
            (0.0, 150.0, 400.0, 150.0)
        );
        assert_eq!(Zone::Center.bounds(W, H), (0.0, 0.0, W, H));
    }
}
