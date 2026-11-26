//! The arithmetic of drawing: distances and the smoothing of a freehand stroke.

/// A point on the canvas, in the canvas's own units.
pub type Pt = [f32; 2];

/// Points closer than this to the one before are dropped from a stroke, in screen pixels.
const MIN_STEP: f32 = 1.5;
/// How far the simplified stroke may stray from what the pointer did, in screen pixels.
const TOLERANCE: f32 = 0.8;
/// How many times the corners of the simplified stroke are cut.
const ROUNDS: usize = 2;

pub(crate) fn sub(a: Pt, b: Pt) -> Pt {
    [a[0] - b[0], a[1] - b[1]]
}

pub(crate) fn add(a: Pt, b: Pt) -> Pt {
    [a[0] + b[0], a[1] + b[1]]
}

pub(crate) fn dot(a: Pt, b: Pt) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

/// `p` turned about `center` by `angle` radians, clockwise as the canvas shows it: the canvas
/// counts down, so a positive angle turns what is at its right toward its bottom.
pub(crate) fn rotate(p: Pt, center: Pt, angle: f32) -> Pt {
    let (sin, cos) = angle.sin_cos();
    let d = sub(p, center);
    [
        center[0] + d[0] * cos - d[1] * sin,
        center[1] + d[0] * sin + d[1] * cos,
    ]
}

pub(crate) fn length(v: Pt) -> f32 {
    v[0].hypot(v[1])
}

pub(crate) fn lerp(a: Pt, b: Pt, t: f32) -> Pt {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// How far `p` is from the segment `a`–`b`.
pub(crate) fn distance_to_segment(p: Pt, a: Pt, b: Pt) -> f32 {
    let ab = sub(b, a);
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    if len2 <= f32::EPSILON {
        return length(sub(p, a));
    }
    let ap = sub(p, a);
    let t = ((ap[0] * ab[0] + ap[1] * ab[1]) / len2).clamp(0.0, 1.0);
    length(sub(p, lerp(a, b, t)))
}

/// Removes the points that a straight line between their neighbours would stand in for within
/// `tolerance` (Ramer–Douglas–Peucker). The ends stay.
pub fn simplify(points: &[Pt], tolerance: f32) -> Vec<Pt> {
    let n = points.len();
    if n < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut ranges = vec![(0, n - 1)];
    while let Some((first, last)) = ranges.pop() {
        let far = (first + 1..last)
            .map(|i| {
                (
                    i,
                    distance_to_segment(points[i], points[first], points[last]),
                )
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((at, distance)) = far
            && distance > tolerance
        {
            keep[at] = true;
            ranges.push((first, at));
            ranges.push((at, last));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(point, kept)| kept.then_some(*point))
        .collect()
}

/// Cuts the corners of a polyline `rounds` times (Chaikin), which turns the few points that
/// [`simplify`] leaves into a curve. The ends stay where they are.
pub fn smooth(points: &[Pt], rounds: usize) -> Vec<Pt> {
    let mut points = points.to_vec();
    for _ in 0..rounds {
        if points.len() < 3 {
            break;
        }
        let mut next = Vec::with_capacity(points.len() * 2);
        next.push(points[0]);
        for pair in points.windows(2) {
            next.push(lerp(pair[0], pair[1], 0.25));
            next.push(lerp(pair[0], pair[1], 0.75));
        }
        next.push(points[points.len() - 1]);
        points = next;
    }
    points
}

/// The points a finished freehand stroke is kept as, from the ones the pointer went through
/// while it was drawn at `zoom`: too close points dropped, the line simplified, its corners cut,
/// and every coordinate rounded to a tenth so the file stays small. A stroke that never moved is
/// a dot, which two points on top of each other stand for.
pub fn finish_stroke(raw: &[Pt], zoom: f32) -> Vec<Pt> {
    let zoom = zoom.max(f32::EPSILON);
    let mut spaced: Vec<Pt> = Vec::with_capacity(raw.len());
    for &point in raw {
        if spaced
            .last()
            .is_none_or(|&last| length(sub(point, last)) * zoom >= MIN_STEP)
        {
            spaced.push(point);
        }
    }
    // The pointer's last position is where the line ends, however close it is.
    // A stroke that went nowhere stays a dot at its start.
    if let (Some(&last), Some(&end)) = (spaced.last(), raw.last())
        && length(sub(end, last)) > f32::EPSILON
        && (spaced.len() > 1 || length(sub(end, last)) * zoom >= MIN_STEP)
    {
        spaced.push(end);
    }
    let mut points = smooth(&simplify(&spaced, TOLERANCE / zoom), ROUNDS);
    if points.len() == 1 {
        points.push(points[0]);
    }
    for point in &mut points {
        *point = point.map(|value| (value * 10.0).round() / 10.0);
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_is_measured_from_the_nearest_part_of_a_segment() {
        assert!((distance_to_segment([5.0, 3.0], [0.0, 0.0], [10.0, 0.0]) - 3.0).abs() < 1e-5);
        assert!((distance_to_segment([-3.0, 4.0], [0.0, 0.0], [10.0, 0.0]) - 5.0).abs() < 1e-5);
        assert!((distance_to_segment([3.0, 4.0], [0.0, 0.0], [0.0, 0.0]) - 5.0).abs() < 1e-5);
    }

    #[test]
    fn points_on_a_line_are_dropped_and_a_corner_is_kept() {
        let line: Vec<Pt> = (0..20u16).map(|i| [f32::from(i), 0.0]).collect();
        assert_eq!(simplify(&line, 0.1), vec![[0.0, 0.0], [19.0, 0.0]]);
        let corner: Vec<Pt> = (0..10u16)
            .map(|i| [f32::from(i), 0.0])
            .chain((1..10u16).map(|i| [9.0, f32::from(i)]))
            .collect();
        assert_eq!(
            simplify(&corner, 0.1),
            vec![[0.0, 0.0], [9.0, 0.0], [9.0, 9.0]]
        );
    }

    #[test]
    fn smoothing_keeps_the_ends_and_adds_points() {
        let corner = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
        let smooth = smooth(&corner, 2);
        assert_eq!(smooth.first(), Some(&[0.0, 0.0]));
        assert_eq!(smooth.last(), Some(&[10.0, 10.0]));
        assert!(smooth.len() > corner.len());
        assert!(!smooth.contains(&[10.0, 0.0]), "the corner is cut");
    }

    #[test]
    fn a_stroke_that_never_moved_is_a_dot() {
        let dot = finish_stroke(&[[4.0, 4.0], [4.2, 4.1]], 1.0);
        assert_eq!(dot.len(), 2);
        assert_eq!(dot[0], dot[1]);
    }

    #[test]
    fn a_stroke_keeps_where_the_pointer_ended() {
        let raw: Vec<Pt> = (0..=40u16).map(|i| [f32::from(i) * 0.5, 0.0]).collect();
        let stroke = finish_stroke(&raw, 1.0);
        assert_eq!(stroke.last(), Some(&[20.0, 0.0]));
        assert!(stroke.len() < raw.len());
    }

    #[test]
    fn coordinates_are_kept_to_a_tenth() {
        let stroke = finish_stroke(&[[0.123, 0.456], [50.789, 30.321]], 1.0);
        assert!(
            stroke
                .iter()
                .flatten()
                .all(|v| ((v * 10.0).round() / 10.0 - v).abs() < 1e-4)
        );
    }
}
