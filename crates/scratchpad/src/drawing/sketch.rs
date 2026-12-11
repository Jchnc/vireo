//! The hand-drawn look: lines that wander a little off the straight, the same way every time an
//! element is drawn, so that it does not shimmer when it is moved, resized or exported.

use super::geometry::{lerp, sub};
use super::path::{Parts, Seg, flatten};

/// How long a piece of a straight line is before it is allowed to wander, in canvas units.
const PIECE: f32 = 26.0;
/// The most pieces a line is split into, however long it is.
const MOST_PIECES: usize = 512;
/// How far a piece may stray from the straight line, in canvas units.
const WANDER: f32 = 1.1;
/// How far the end of a line may stray, in canvas units.
const SLIP: f32 = 0.8;

/// Makes the lines of `parts` wander. What is made of the same `seed` wanders the same way.
pub fn roughen(parts: &mut Parts, seed: u64) {
    parts.line = wander(&parts.line, seed);
    parts.hatch = wander(&parts.hatch, seed ^ 0x9e37_79b9_7f4a_7c15);
}

/// A number from -1 to 1 that depends on `seed` and `step` alone.
fn noise(seed: u64, step: u64) -> f32 {
    let mut z = seed.wrapping_add(step.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    #[allow(clippy::cast_precision_loss)]
    let unit = (z >> 40) as f32 / (1u64 << 24) as f32;
    unit * 2.0 - 1.0
}

fn wander(segs: &[Seg], seed: u64) -> Vec<Seg> {
    let mut out = Vec::with_capacity(segs.len() * 2);
    let mut step = 0_u64;
    let mut next = |scale: f32| {
        step += 1;
        noise(seed, step) * scale
    };
    for line in flatten(segs) {
        let Some(first) = line.first() else { continue };
        out.push(Seg::Move([first[0] + next(SLIP), first[1] + next(SLIP)]));
        for pair in line.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let delta = sub(b, a);
            let length = delta[0].hypot(delta[1]);
            if length < f32::EPSILON {
                continue;
            }
            let normal = [-delta[1] / length, delta[0] / length];
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let pieces = ((length / PIECE).ceil() as usize).clamp(1, MOST_PIECES);
            for piece in 1..=pieces {
                #[allow(clippy::cast_precision_loss)]
                let t = piece as f32 / pieces as f32;
                let on = lerp(a, b, t);
                let off = if piece == pieces {
                    next(SLIP)
                } else {
                    next(WANDER)
                };
                let along = if piece == pieces { next(SLIP) } else { 0.0 };
                out.push(Seg::Line([
                    on[0] + normal[0] * off + delta[0] / length * along,
                    on[1] + normal[1] * off + delta[1] / length * along,
                ]));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::geometry::Pt;
    use crate::drawing::shape::{Element, Shape};
    use crate::drawing::style::Style;

    fn rect() -> Element {
        let mut rect = Element::new(
            3,
            Shape::rect([0.0, 0.0], [200.0, 100.0]).expect("big enough"),
            &Style::default(),
        );
        rect.sketchy = true;
        rect
    }

    /// Whether a point is where it would be without the hand, give or take `by`.
    fn near(a: Pt, b: Pt, by: f32) -> bool {
        (a[0] - b[0]).abs() <= by && (a[1] - b[1]).abs() <= by
    }

    #[test]
    fn a_sketchy_shape_wanders_a_little_and_always_the_same_way() {
        let (first, second) = (rect().parts(), rect().parts());
        assert_eq!(first, second);
        let mut clean = rect();
        clean.sketchy = false;
        assert_ne!(first.line, clean.parts().line);
        let Seg::Move(start) = first.line[0] else {
            panic!("starts with a move")
        };
        assert!(near(start, [0.0, 0.0], 2.0), "{start:?}");
    }

    #[test]
    fn a_long_line_is_cut_into_pieces_that_can_wander() {
        let parts = rect().parts();
        assert!(parts.line.len() > 10, "{}", parts.line.len());
    }

    #[test]
    fn different_elements_wander_differently() {
        let mut other = rect();
        other.key = 99;
        assert_ne!(rect().parts().line, other.parts().line);
    }

    #[test]
    fn the_noise_stays_within_one() {
        assert!((0..1000).all(|step| noise(7, step).abs() <= 1.0));
    }

    #[test]
    fn a_line_of_any_length_is_cut_into_a_limited_number_of_pieces() {
        let mut huge = rect();
        huge.shape = Shape::Rect {
            min: [0.0, 0.0],
            max: [1.0e30, 1.0e30],
        };
        let parts = huge.parts();
        assert!(
            parts.line.len() <= 4 * (MOST_PIECES + 1) + 2,
            "{}",
            parts.line.len()
        );
    }
}
