//! The frame each child of a strip gets, so that the label and the tabs of a
//! tab group together make one capsule.
//!
//! A strip is a flat row, which keeps its children's places measurable for
//! drops, so a capsule is cut into pieces: the label has the rounded start,
//! the last tab the rounded end, and the tabs between them only the lines
//! along top and bottom. The pieces overlap by a pixel so no seam shows.

use vireo_ui::gpui::Styled;

use super::style::{BORDER, Capsule, Metrics};
use vireo_ui::zoom::{crisp, zoomed};

/// How far a piece reaches over the one before it.
const OVERLAP: f32 = 1.0;

/// Where a child stands in a strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Seat {
    /// A tab that is in no tab group.
    Outside,
    /// The label that starts a tab group, collapsed over its tabs or not. A
    /// group with no name shows a dot, which sits in the round end.
    Label { collapsed: bool, dot: bool },
    /// A tab of a tab group, the last of them or not.
    Inside { last: bool },
}

/// An end of a capsule: whether it is rounded, and whether a line runs along
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Edge {
    pub round: bool,
    pub line: bool,
}

impl Edge {
    /// A rounded end with a line along it.
    const CLOSED: Self = Self {
        round: true,
        line: true,
    };
}

/// What a seat looks like, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Frame {
    pub left: f32,
    pub right: f32,
    /// The space outside a capsule's end, so that it keeps its distance from the tabs beside it
    /// as the tabs keep it from each other.
    pub margin_left: f32,
    pub margin_right: f32,
    /// How far it reaches back over its neighbor.
    pub overlap: f32,
    /// Its height; `None` for the height of what it holds.
    pub height: Option<f32>,
    /// Whether it is part of a capsule, and so tinted and ruled.
    pub capsule: bool,
    pub start: Edge,
    pub end: Edge,
}

impl Seat {
    /// The frame of the seat in a strip with `metrics`; `dot` is the width of
    /// the dot that stands for a name.
    pub(super) fn frame(self, metrics: &Metrics, dot: f32) -> Frame {
        let half = metrics.half_gap();
        let plain = Frame {
            left: half,
            right: half,
            margin_left: 0.0,
            margin_right: 0.0,
            overlap: 0.0,
            height: None,
            capsule: false,
            start: Edge::default(),
            end: Edge::default(),
        };
        let capsule = Frame {
            height: Some(metrics.capsule()),
            capsule: true,
            ..plain
        };
        match self {
            Self::Outside => plain,
            Self::Label {
                collapsed: false,
                dot: true,
            } => Frame {
                left: (metrics.capsule() - 2.0 * BORDER - dot) / 2.0,
                margin_left: half,
                start: Edge::CLOSED,
                ..capsule
            },
            Self::Label { collapsed, .. } => {
                let lead = metrics.label_lead();
                Frame {
                    left: lead,
                    right: if collapsed { lead } else { half },
                    margin_left: half,
                    margin_right: if collapsed { half } else { 0.0 },
                    start: Edge::CLOSED,
                    end: if collapsed {
                        Edge::CLOSED
                    } else {
                        Edge::default()
                    },
                    ..capsule
                }
            }
            Self::Inside { last } => Frame {
                right: if last { metrics.inset } else { half },
                margin_right: if last { half } else { 0.0 },
                overlap: OVERLAP,
                end: if last { Edge::CLOSED } else { Edge::default() },
                ..capsule
            },
        }
    }
}

/// Gives `element` the frame of `seat`, tinted with `tint` if it is part of
/// a capsule.
pub(super) fn frame_element<E: Styled>(
    element: E,
    seat: Seat,
    tint: Option<Capsule>,
    metrics: &Metrics,
    dot: f32,
) -> E {
    let frame = seat.frame(metrics, dot);
    let mut element = element
        .pl(zoomed(frame.left))
        .pr(zoomed(frame.right))
        .ml(zoomed(frame.margin_left - frame.overlap))
        .mr(zoomed(frame.margin_right));
    if let Some(height) = frame.height {
        element = element.h(crisp(height));
    }
    let Some(tint) = tint.filter(|_| frame.capsule) else {
        return element;
    };
    let radius = zoomed(metrics.capsule_radius());
    element = element
        .bg(tint.fill)
        .border_color(tint.edge)
        .border_t_1()
        .border_b_1();
    if frame.start.line {
        element = element.border_l_1();
    }
    if frame.end.line {
        element = element.border_r_1();
    }
    if frame.start.round {
        element = element.rounded_tl(radius).rounded_bl(radius);
    }
    if frame.end.round {
        element = element.rounded_tr(radius).rounded_br(radius);
    }
    element
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::TabStyle;

    fn metrics() -> Metrics {
        TabStyle::Pills.metrics()
    }

    #[test]
    fn a_loose_tab_is_only_spaced_from_its_neighbors() {
        let frame = Seat::Outside.frame(&metrics(), 12.0);
        assert!(!frame.capsule && frame.height.is_none());
        assert!((frame.left + frame.right - metrics().gap).abs() < f32::EPSILON);
    }

    #[test]
    fn an_open_capsule_is_rounded_only_at_its_two_ends() {
        let m = metrics();
        let label = Seat::Label {
            collapsed: false,
            dot: false,
        }
        .frame(&m, 12.0);
        let middle = Seat::Inside { last: false }.frame(&m, 12.0);
        let last = Seat::Inside { last: true }.frame(&m, 12.0);
        assert_eq!((label.start, label.end), (Edge::CLOSED, Edge::default()));
        assert_eq!(
            (middle.start, middle.end),
            (Edge::default(), Edge::default())
        );
        assert_eq!((last.start, last.end), (Edge::default(), Edge::CLOSED));
        for piece in [label, middle, last] {
            assert!(piece.capsule);
            assert_eq!(piece.height, Some(m.capsule()));
        }
    }

    #[test]
    fn pieces_after_the_label_overlap_so_that_no_seam_shows() {
        let m = metrics();
        assert!(
            Seat::Label {
                collapsed: false,
                dot: false
            }
            .frame(&m, 12.0)
            .overlap
            .abs()
                < f32::EPSILON
        );
        assert!(Seat::Inside { last: false }.frame(&m, 12.0).overlap >= 1.0);
        assert!(Seat::Inside { last: true }.frame(&m, 12.0).overlap >= 1.0);
    }

    #[test]
    fn a_collapsed_group_is_a_whole_capsule_around_its_label() {
        let m = metrics();
        let frame = Seat::Label {
            collapsed: true,
            dot: false,
        }
        .frame(&m, 12.0);
        assert_eq!((frame.start, frame.end), (Edge::CLOSED, Edge::CLOSED));
        assert!((frame.left - frame.right).abs() < f32::EPSILON);
        // Collapsed, the group shows its count, so even an unnamed one is no dot.
        let unnamed = Seat::Label {
            collapsed: true,
            dot: true,
        }
        .frame(&m, 12.0);
        assert!((unnamed.left - frame.left).abs() < f32::EPSILON);
    }

    #[test]
    fn a_dot_sits_in_the_middle_of_the_round_end() {
        let m = metrics();
        let frame = Seat::Label {
            collapsed: false,
            dot: true,
        }
        .frame(&m, 12.0);
        // Its center is a radius from the start, as the capsule's curve is.
        let center = BORDER + frame.left + 6.0;
        assert!((center - m.capsule() / 2.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_capsule_is_as_far_from_the_tabs_beside_it_as_they_are_from_each_other() {
        let m = metrics();
        let loose = Seat::Outside.frame(&m, 12.0);
        let open = Seat::Label {
            collapsed: false,
            dot: false,
        }
        .frame(&m, 12.0);
        let closed = Seat::Label {
            collapsed: true,
            dot: false,
        }
        .frame(&m, 12.0);
        let last = Seat::Inside { last: true }.frame(&m, 12.0);
        // Between two loose tabs: the room each keeps on its side.
        let between = loose.right + loose.left;
        assert!((between - m.gap).abs() < f32::EPSILON);
        // Before a capsule, whether it is open or collapsed.
        assert!((loose.right + open.margin_left - between).abs() < f32::EPSILON);
        assert!((loose.right + closed.margin_left - between).abs() < f32::EPSILON);
        // After a capsule: its last tab, or its collapsed label.
        assert!((last.margin_right + loose.left - between).abs() < f32::EPSILON);
        assert!((closed.margin_right + loose.left - between).abs() < f32::EPSILON);
        // Between two capsules.
        assert!((closed.margin_right + open.margin_left - between).abs() < f32::EPSILON);
    }

    #[test]
    fn the_last_tab_keeps_its_inset_from_the_round_end() {
        let m = metrics();
        let last = Seat::Inside { last: true }.frame(&m, 12.0);
        assert!((last.right - m.inset).abs() < f32::EPSILON);
    }
}
