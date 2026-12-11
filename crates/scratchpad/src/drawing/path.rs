//! What an element is drawn with: lines and curves in the canvas's own units, which the screen
//! and the exported picture both draw, so that one is not a guess at the other.

use super::geometry::{Pt, add, dot, length, lerp, rotate, sub};
use super::shape::{Element, Shape};
use super::style::{Dash, Fill, Head};

/// How opaque the tint of a solid fill is, which lets what is behind it and the lines of the
/// shape show and reads on a dark theme and on a light one.
pub const TINT_ALPHA: f32 = 0.24;
/// How thick the lines of a hatched fill are, in canvas units.
pub const HATCH_WIDTH: f32 = 1.4;
/// How far apart the lines of a hatched fill are at the least, in canvas units.
const HATCH_GAP: f32 = 9.0;
/// How many lines a hatched fill has at the most across a shape.
const HATCH_LINES: f32 = 60.0;
/// A quarter of a circle as a cubic curve.
const KAPPA: f32 = 0.552_285;

/// One piece of a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    /// Starts a line at a point.
    Move(Pt),
    /// A straight line to a point.
    Line(Pt),
    /// A curve to the third point, bent by the first two.
    Cubic(Pt, Pt, Pt),
    /// A straight line back to where the line started.
    Close,
}

/// Everything an element is drawn with. Each part has its own paint.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parts {
    /// Lines in the ink of the element, as thick as it says and broken up as it says.
    pub line: Vec<Seg>,
    /// Shapes filled in the ink of the element: the heads of arrows that are not open.
    pub solid: Vec<Seg>,
    /// The inside of the shape, tinted in the fill ink.
    pub tint: Vec<Seg>,
    /// Thin lines across the inside of the shape, in the fill ink.
    pub hatch: Vec<Seg>,
}

impl Parts {
    /// Whether there is nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.line.is_empty()
            && self.solid.is_empty()
            && self.tint.is_empty()
            && self.hatch.is_empty()
    }
}

impl Dash {
    /// How long the strokes and the gaps are for a line `width` thick: none for an unbroken line.
    pub fn pattern(self, width: f32) -> Option<[f32; 2]> {
        match self {
            Self::Solid => None,
            Self::Dashed => Some([(width * 4.0).max(9.0), (width * 2.5).max(6.0)]),
            Self::Dotted => Some([width.max(1.5) * 0.9, (width * 2.4).max(5.0)]),
        }
    }
}

/// The two ends of the open head of an arrow from `from` to `to` drawn with lines `width`
/// thick, which its tip joins: the lines of the head lean back from the tip by a quarter of a
/// turn less a little.
pub fn arrow_head(from: Pt, to: Pt, width: f32) -> [Pt; 2] {
    const SPREAD: f32 = 0.45;
    let angle = (to[1] - from[1]).atan2(to[0] - from[0]);
    let length = head_length(width);
    [SPREAD, -SPREAD].map(|spread| {
        let back = angle + std::f32::consts::PI + spread;
        [to[0] + length * back.cos(), to[1] + length * back.sin()]
    })
}

/// How long the head of an arrow is for a line `width` thick.
pub fn head_length(width: f32) -> f32 {
    (width * 4.0).max(12.0)
}

/// Shortens a route at its ends, by `inset_tail` at the start and by `inset_tip` at the end,
/// for the shaft to stop at the base of the heads that are solid. A run that is short keeps
/// what it has of a shaft.
fn shorten(route: &mut [Pt], inset_tail: f32, inset_tip: f32) {
    let last = route.len() - 1;
    let (tail, tip, second, penultimate) = (route[0], route[last], route[1], route[last - 1]);
    let (inset_tail, inset_tip) = if last == 1 {
        // One run takes both, which may not be more than it has.
        let (total, span) = (inset_tail + inset_tip, length(sub(tip, tail)));
        let share = if total > 0.0 {
            total.min(span * 0.9) / total
        } else {
            0.0
        };
        (inset_tail * share, inset_tip * share)
    } else {
        (inset_tail, inset_tip)
    };
    route[0] = toward(tail, second, inset_tail);
    route[last] = toward(tip, penultimate, inset_tip);
}

/// The point `by` from `from` on the way to `to`, but not further than most of the way.
fn toward(from: Pt, to: Pt, by: f32) -> Pt {
    let span = length(sub(to, from));
    if span <= f32::EPSILON {
        return from;
    }
    lerp(from, to, by.min(span * 0.9) / span)
}

/// A closed polyline as a path.
fn polygon(points: &[Pt]) -> Vec<Seg> {
    let mut segs = Vec::with_capacity(points.len() + 1);
    for (at, point) in points.iter().enumerate() {
        segs.push(if at == 0 {
            Seg::Move(*point)
        } else {
            Seg::Line(*point)
        });
    }
    segs.push(Seg::Close);
    segs
}

/// A circle as four curves.
fn circle(center: Pt, radius: f32) -> Vec<Seg> {
    ellipse_path(center, [radius, radius], 0.0)
}

/// An ellipse of the radii `radii` turned by `angle` about `center`, as four curves.
fn ellipse_path(center: Pt, radii: Pt, angle: f32) -> Vec<Seg> {
    let [rx, ry] = radii;
    let at = |x: f32, y: f32| {
        let turned = rotate([x, y], [0.0, 0.0], angle);
        add(center, turned)
    };
    vec![
        Seg::Move(at(rx, 0.0)),
        Seg::Cubic(at(rx, ry * KAPPA), at(rx * KAPPA, ry), at(0.0, ry)),
        Seg::Cubic(at(-rx * KAPPA, ry), at(-rx, ry * KAPPA), at(-rx, 0.0)),
        Seg::Cubic(at(-rx, -ry * KAPPA), at(-rx * KAPPA, -ry), at(0.0, -ry)),
        Seg::Cubic(at(rx * KAPPA, -ry), at(rx, -ry * KAPPA), at(rx, 0.0)),
        Seg::Close,
    ]
}

/// The radius of the rounded corners of a rectangle with half sides `half`.
pub fn corner_radius(half: Pt) -> f32 {
    (half[0].min(half[1]) * 0.5).min(28.0)
}

/// A rectangle with half sides `half`, with corners cut by `radius`, in the frame's turn.
pub(super) fn rect_path(to_canvas: &impl Fn(Pt) -> Pt, half: Pt, radius: f32) -> Vec<Seg> {
    let [hx, hy] = half;
    if radius < 0.5 {
        return polygon(&[[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]].map(to_canvas));
    }
    let r = radius.min(hx).min(hy);
    let k = r * KAPPA;
    let p = |x: f32, y: f32| to_canvas([x, y]);
    vec![
        Seg::Move(p(-hx + r, -hy)),
        Seg::Line(p(hx - r, -hy)),
        Seg::Cubic(p(hx - r + k, -hy), p(hx, -hy + r - k), p(hx, -hy + r)),
        Seg::Line(p(hx, hy - r)),
        Seg::Cubic(p(hx, hy - r + k), p(hx - r + k, hy), p(hx - r, hy)),
        Seg::Line(p(-hx + r, hy)),
        Seg::Cubic(p(-hx + r - k, hy), p(-hx, hy - r + k), p(-hx, hy - r)),
        Seg::Line(p(-hx, -hy + r)),
        Seg::Cubic(p(-hx, -hy + r - k), p(-hx + r - k, -hy), p(-hx + r, -hy)),
        Seg::Close,
    ]
}

/// The polylines a path is made of, its curves cut into straight pieces.
pub fn flatten(segs: &[Seg]) -> Vec<Vec<Pt>> {
    const STEPS: usize = 10;
    let mut lines: Vec<Vec<Pt>> = Vec::new();
    let mut start = [0.0, 0.0];
    for seg in segs {
        match *seg {
            Seg::Move(p) => {
                start = p;
                lines.push(vec![p]);
            }
            Seg::Line(p) => {
                if let Some(line) = lines.last_mut() {
                    line.push(p);
                }
            }
            Seg::Cubic(first, second, end) => {
                if let Some(line) = lines.last_mut() {
                    let from = line.last().copied().unwrap_or(start);
                    for step in 1..=STEPS {
                        #[allow(clippy::cast_precision_loss)]
                        let t = step as f32 / STEPS as f32;
                        line.push(cubic_at([from, first, second, end], t));
                    }
                }
            }
            Seg::Close => {
                if let Some(line) = lines.last_mut() {
                    line.push(start);
                }
            }
        }
    }
    lines
}

/// The point at `t`, from 0 to 1, of the curve from the first of four points to the last, which
/// the middle two bend.
fn cubic_at(points: [Pt; 4], t: f32) -> Pt {
    let [from, first, second, end] = points;
    let near = lerp(lerp(from, first, t), lerp(first, second, t), t);
    let far = lerp(lerp(first, second, t), lerp(second, end, t), t);
    lerp(near, far, t)
}

/// The most lines a shape is hatched with.
const MOST_HATCH: usize = 1000;

/// Straight lines across a convex polygon, slanted by `angle` and `gap` apart.
fn hatch(polygon: &[Pt], angle: f32, gap: f32) -> Vec<Seg> {
    let (sin, cos) = (angle - std::f32::consts::FRAC_PI_4).sin_cos();
    // Along the lines, and across them.
    let (along, across) = ([cos, sin], [-sin, cos]);
    let offsets: Vec<f32> = polygon.iter().map(|p| dot(*p, across)).collect();
    let (low, high) = offsets.iter().fold((f32::MAX, f32::MIN), |(low, high), o| {
        (low.min(*o), high.max(*o))
    });
    // Counted rather than stepped along: a float that is large enough does not change when `gap`
    // is added to it, and a loop that waits for it to pass `high` would never end.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let lines = (((high - low - gap / 2.0) / gap).ceil().max(0.0) as usize).min(MOST_HATCH);
    let mut segs = Vec::new();
    for line in 0..lines {
        #[allow(clippy::cast_precision_loss)]
        let at = low + gap / 2.0 + gap * line as f32;
        let mut reach: Option<(f32, f32)> = None;
        for (pair, offs) in polygon.windows(2).zip(offsets.windows(2)) {
            let (fa, fb) = (offs[0] - at, offs[1] - at);
            if (fa < 0.0) != (fb < 0.0) || fa == 0.0 {
                let t = if (fa - fb).abs() < f32::EPSILON {
                    0.0
                } else {
                    fa / (fa - fb)
                };
                let along_at = dot(lerp(pair[0], pair[1], t), along);
                reach = Some(reach.map_or((along_at, along_at), |(lo, hi)| {
                    (lo.min(along_at), hi.max(along_at))
                }));
            }
        }
        if let Some((lo, hi)) = reach
            && hi - lo > 0.5
        {
            let at_point = |along_at: f32| {
                [
                    along[0] * along_at + across[0] * at,
                    along[1] * along_at + across[1] * at,
                ]
            };
            segs.push(Seg::Move(at_point(lo)));
            segs.push(Seg::Line(at_point(hi)));
        }
    }
    segs
}

/// The head of an arrow at `tip`, for a line that arrives there going `toward`: the lines or the
/// solid shape it is drawn with, and how far the line must stop short of the tip.
fn head(
    kind: Head,
    tip: Pt,
    from: Pt,
    width: f32,
    line: &mut Vec<Seg>,
    solid: &mut Vec<Seg>,
) -> f32 {
    let length_ = head_length(width);
    let [left, right] = arrow_head(from, tip, width);
    match kind {
        Head::None => 0.0,
        Head::Arrow => {
            line.extend([Seg::Move(left), Seg::Line(tip), Seg::Line(right)]);
            0.0
        }
        Head::Triangle => {
            solid.extend(polygon(&[tip, left, right]));
            length_ * 0.8
        }
        Head::Dot => {
            let direction = sub(from, tip);
            let norm = length(direction).max(f32::EPSILON);
            let radius = length_ * 0.32;
            let center = [
                tip[0] + direction[0] / norm * radius,
                tip[1] + direction[1] / norm * radius,
            ];
            solid.extend(circle(center, radius));
            radius * 2.0
        }
        Head::Bar => {
            let direction = sub(tip, from);
            let norm = length(direction).max(f32::EPSILON);
            let across = [
                -direction[1] / norm * length_ * 0.5,
                direction[0] / norm * length_ * 0.5,
            ];
            line.extend([Seg::Move(add(tip, across)), Seg::Line(sub(tip, across))]);
            0.0
        }
    }
}

impl Element {
    /// What the element is drawn with, in canvas units.
    pub fn parts(&self) -> Parts {
        let mut parts = match &self.shape {
            Shape::Stroke { points } => self.stroke_parts(points),
            Shape::Arrow { .. } => self.arrow_parts(),
            Shape::Rect { .. } | Shape::Diamond { .. } | Shape::Ellipse { .. } => self.box_parts(),
            Shape::Text { .. } | Shape::Image { .. } => Parts::default(),
        };
        if self.sketchy && !matches!(self.shape, Shape::Stroke { .. }) {
            super::sketch::roughen(&mut parts, self.key);
        }
        parts
    }

    fn stroke_parts(&self, points: &[Pt]) -> Parts {
        let mut parts = Parts::default();
        let Some((first, rest)) = points.split_first() else {
            return parts;
        };
        if rest.iter().all(|p| sub(*p, *first) == [0.0, 0.0]) {
            parts.solid = circle(*first, self.width / 2.0);
            return parts;
        }
        parts.line.push(Seg::Move(*first));
        parts.line.extend(rest.iter().map(|p| Seg::Line(*p)));
        parts
    }

    /// An arrow: its shaft along its route, and its heads, which face along the first and the
    /// last run of the route.
    fn arrow_parts(&self) -> Parts {
        let mut parts = Parts::default();
        let mut route = self.route_points();
        let last = route.len().saturating_sub(1);
        if last == 0 {
            return parts;
        }
        let inset_tip = head(
            self.end_head,
            route[last],
            route[last - 1],
            self.width,
            &mut parts.line,
            &mut parts.solid,
        );
        let inset_tail = head(
            self.start_head,
            route[0],
            route[1],
            self.width,
            &mut parts.line,
            &mut parts.solid,
        );
        shorten(&mut route, inset_tail, inset_tip);
        let shaft = route.iter().enumerate().map(|(at, p)| {
            if at == 0 {
                Seg::Move(*p)
            } else {
                Seg::Line(*p)
            }
        });
        parts.line.splice(0..0, shaft);
        parts
    }

    fn box_parts(&self) -> Parts {
        let Some(frame) = self.frame() else {
            return Parts::default();
        };
        let to_canvas = |p: Pt| frame.to_canvas(p);
        let [hx, hy] = frame.half;
        let outline = match &self.shape {
            Shape::Rect { .. } => {
                let radius = if self.round {
                    corner_radius(frame.half)
                } else {
                    0.0
                };
                rect_path(&to_canvas, frame.half, radius)
            }
            Shape::Diamond { .. } => {
                polygon(&[[0.0, -hy], [hx, 0.0], [0.0, hy], [-hx, 0.0]].map(to_canvas))
            }
            _ => ellipse_path(frame.center, frame.half, frame.angle),
        };
        let mut parts = Parts::default();
        match self.fill {
            Fill::None => {}
            Fill::Solid => parts.tint.clone_from(&outline),
            Fill::Hatch => {
                if let Some(polygon) = flatten(&outline).first() {
                    let longest = (hx * 2.0).max(hy * 2.0);
                    let gap = HATCH_GAP.max(longest / HATCH_LINES);
                    parts.hatch = hatch(polygon, frame.angle, gap);
                }
            }
        }
        parts.line = outline;
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::style::Style;

    fn element(shape: Shape) -> Element {
        Element::new(1, shape, &Style::default())
    }

    fn rect(w: f32, h: f32) -> Element {
        element(Shape::rect([0.0, 0.0], [w, h]).expect("big enough"))
    }

    #[test]
    fn a_rectangle_is_drawn_as_a_closed_line() {
        let parts = rect(100.0, 50.0).parts();
        assert_eq!(parts.line.len(), 5);
        assert_eq!(parts.line[0], Seg::Move([0.0, 0.0]));
        assert_eq!(parts.line[4], Seg::Close);
        assert_eq!(parts.tint.len() + parts.hatch.len(), 0);
    }

    #[test]
    fn a_turned_rectangle_is_drawn_turned_about_its_middle() {
        let mut turned = rect(100.0, 100.0);
        turned.angle = std::f32::consts::FRAC_PI_2;
        let Seg::Move(first) = turned.parts().line[0] else {
            panic!("starts with a move");
        };
        assert!(
            (first[0] - 100.0).abs() < 1e-3 && first[1].abs() < 1e-3,
            "{first:?}"
        );
    }

    #[test]
    fn rounding_replaces_the_corners_with_curves() {
        let mut rounded = rect(100.0, 50.0);
        rounded.round = true;
        let segs = rounded.parts().line;
        assert_eq!(
            segs.iter().filter(|s| matches!(s, Seg::Cubic(..))).count(),
            4
        );
        let Seg::Move(start) = segs[0] else {
            panic!("starts with a move")
        };
        assert!(start[0] > 1.0, "the corner is cut: {start:?}");
    }

    #[test]
    fn a_diamond_has_its_corners_at_the_middles_of_its_box() {
        let diamond = element(Shape::diamond([0.0, 0.0], [100.0, 60.0]).expect("big enough"));
        let line = diamond.parts().line;
        assert_eq!(line[0], Seg::Move([50.0, 0.0]));
        assert_eq!(line[1], Seg::Line([100.0, 30.0]));
    }

    #[test]
    fn a_fill_is_a_tint_or_a_hatch_inside_the_line() {
        let mut solid = rect(100.0, 100.0);
        solid.fill = Fill::Solid;
        assert_ne!(solid.parts().tint.len(), 0);
        let mut hatched = rect(100.0, 100.0);
        hatched.fill = Fill::Hatch;
        let parts = hatched.parts();
        assert_eq!(parts.tint.len(), 0);
        assert!(parts.hatch.len() >= 2 * 8, "{}", parts.hatch.len());
        for pair in parts.hatch.chunks(2) {
            let (Seg::Move(a), Seg::Line(b)) = (pair[0], pair[1]) else {
                panic!("a line each");
            };
            for p in [a, b] {
                assert!(
                    p[0] > -0.01 && p[0] < 100.01 && p[1] > -0.01 && p[1] < 100.01,
                    "{p:?}"
                );
            }
        }
    }

    #[test]
    fn a_huge_hatched_shape_does_not_have_thousands_of_lines() {
        let mut huge = rect(20000.0, 20000.0);
        huge.fill = Fill::Hatch;
        assert!(huge.parts().hatch.len() < 2 * 600);
    }

    #[test]
    fn an_ellipse_is_four_curves() {
        let ellipse = element(Shape::ellipse([0.0, 0.0], [100.0, 50.0]).expect("big enough"));
        let curves = ellipse.parts().line;
        assert_eq!(
            curves
                .iter()
                .filter(|s| matches!(s, Seg::Cubic(..)))
                .count(),
            4
        );
    }

    #[test]
    fn an_arrow_has_a_shaft_and_the_two_lines_of_its_head() {
        let arrow = element(Shape::arrow([0.0, 0.0], [100.0, 0.0]).expect("long enough"));
        let line = arrow.parts().line;
        assert_eq!(line[0], Seg::Move([0.0, 0.0]));
        assert_eq!(line[1], Seg::Line([100.0, 0.0]));
        assert_eq!(line.len(), 5);
    }

    #[test]
    fn a_line_has_no_head_and_a_triangle_shortens_the_shaft() {
        let mut line = element(Shape::arrow([0.0, 0.0], [100.0, 0.0]).expect("long enough"));
        line.end_head = Head::None;
        assert_eq!(line.parts().line.len(), 2);
        line.end_head = Head::Triangle;
        let parts = line.parts();
        assert_ne!(parts.solid.len(), 0);
        let Seg::Line(end) = parts.line[1] else {
            panic!("a shaft")
        };
        assert!(
            end[0] < 100.0,
            "the shaft stops at the base of the head: {end:?}"
        );
    }

    fn elbow_arrow(from: Pt, to: Pt) -> Element {
        let style = Style {
            route: crate::drawing::Route::Elbow,
            ..Style::default()
        };
        Element::new(1, Shape::arrow(from, to).expect("long enough"), &style)
    }

    #[test]
    fn an_elbow_arrow_has_a_shaft_of_three_runs() {
        let line = elbow_arrow([0.0, 0.0], [100.0, 40.0]).parts().line;
        assert_eq!(line[0], Seg::Move([0.0, 0.0]));
        assert_eq!(line[1], Seg::Line([50.0, 0.0]));
        assert_eq!(line[2], Seg::Line([50.0, 40.0]));
        assert_eq!(line[3], Seg::Line([100.0, 40.0]));
        assert_eq!(line.len(), 4 + 3, "the shaft and the two lines of the head");
    }

    #[test]
    fn the_head_of_an_elbow_arrow_faces_along_its_last_run() {
        // It arrives going down, though the arrow as a whole goes right.
        let line = elbow_arrow([0.0, 0.0], [40.0, 100.0]).parts().line;
        let Seg::Move(left) = line[4] else {
            panic!("the head starts with a move");
        };
        assert!(
            left[1] < 100.0,
            "the head leans back up from the tip: {left:?}"
        );
        assert!((left[0] - 40.0).abs() < 12.0);
    }

    #[test]
    fn a_solid_head_shortens_the_last_run_of_an_elbow_arrow_only() {
        let mut arrow = elbow_arrow([0.0, 0.0], [100.0, 40.0]);
        arrow.end_head = Head::Triangle;
        let line = arrow.parts().line;
        assert_eq!(line[2], Seg::Line([50.0, 40.0]), "the bend stays");
        let Seg::Line(end) = line[3] else {
            panic!("a shaft");
        };
        assert!(end[0] < 100.0 && (end[1] - 40.0).abs() < 1e-3, "{end:?}");
    }

    #[test]
    fn heads_at_both_ends_are_drawn() {
        let mut both = element(Shape::arrow([0.0, 0.0], [100.0, 0.0]).expect("long enough"));
        both.start_head = Head::Dot;
        both.end_head = Head::Bar;
        let parts = both.parts();
        assert_ne!(parts.solid.len(), 0, "the dot");
        assert!(parts.line.len() >= 4, "the shaft and the bar");
    }

    #[test]
    fn a_dot_is_a_small_filled_circle() {
        let dot = element(Shape::Stroke {
            points: vec![[5.0, 5.0], [5.0, 5.0]],
        });
        let parts = dot.parts();
        assert_eq!(parts.line.len(), 0);
        assert_ne!(parts.solid.len(), 0);
    }

    #[test]
    fn text_and_pictures_have_nothing_but_themselves_to_draw() {
        let text = element(Shape::text([0.0, 0.0], "a", 20.0).expect("not blank"));
        assert!(text.parts().is_empty());
        assert!(
            element(Shape::image([0.0, 0.0], [10.0, 10.0], "a.png"))
                .parts()
                .is_empty()
        );
    }

    #[test]
    fn flattening_cuts_curves_into_lines_that_end_where_the_curve_does() {
        let ellipse = element(Shape::ellipse([0.0, 0.0], [100.0, 50.0]).expect("big enough"));
        let lines = flatten(&ellipse.parts().line);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].len() > 30);
        assert_eq!(lines[0].first(), lines[0].last());
    }

    #[test]
    fn a_dash_pattern_scales_with_the_line() {
        assert_eq!(Dash::Solid.pattern(2.0), None);
        let thin = Dash::Dashed.pattern(1.5).expect("dashed");
        let thick = Dash::Dashed.pattern(6.0).expect("dashed");
        assert!(thick[0] > thin[0]);
        assert!(Dash::Dotted.pattern(3.0).expect("dotted")[0] < thin[0]);
    }

    #[test]
    fn a_shape_far_from_the_origin_is_hatched_in_a_limited_number_of_lines() {
        // Past 2^27 an f32 does not change when 9 is added to it, which a loop that adds the gap
        // until it passes the end would never get out of.
        let far = 1.0e9;
        let polygon = [
            [far, far],
            [far + 100.0, far],
            [far + 100.0, far + 100.0],
            [far, far + 100.0],
            [far, far],
        ];
        assert!(hatch(&polygon, 0.0, 9.0).len() <= 2 * MOST_HATCH);
    }
}
