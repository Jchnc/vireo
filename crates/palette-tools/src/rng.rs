//! Randomness: the operating system's for what is generated, a seeded
//! sequence for the tests.

/// A source of random bytes.
pub trait Rng {
    /// Fills `bytes` with random ones.
    fn fill(&mut self, bytes: &mut [u8]);
}

/// The operating system's cryptographically secure source.
#[derive(Debug, Default, Clone, Copy)]
pub struct OsRng;

impl Rng for OsRng {
    fn fill(&mut self, bytes: &mut [u8]) {
        getrandom::fill(bytes).expect("the system gives random bytes");
    }
}

impl dyn Rng + '_ {
    /// A random number of 64 bits.
    pub(crate) fn next_u64(&mut self) -> u64 {
        let mut bytes = [0; 8];
        self.fill(&mut bytes);
        u64::from_le_bytes(bytes)
    }

    /// A number from `0` up to but not including `bound`, every one as
    /// likely as the others: draws that would favor the low ones are
    /// thrown away.
    pub(crate) fn below(&mut self, bound: u64) -> u64 {
        if bound <= 1 {
            return 0;
        }
        let zone = u64::MAX - u64::MAX % bound;
        loop {
            let draw = self.next_u64();
            if draw < zone {
                return draw % bound;
            }
        }
    }

    /// A number from `low` to `high`, both included.
    pub(crate) fn between(&mut self, low: i64, high: i64) -> i64 {
        let (low, high) = if low <= high {
            (low, high)
        } else {
            (high, low)
        };
        let span = (i128::from(high) - i128::from(low) + 1) as u128;
        let offset = match u64::try_from(span) {
            Ok(span) => u128::from(self.below(span)),
            // The whole range of 64 bits.
            Err(_) => u128::from(self.next_u64()),
        };
        (i128::from(low) + offset as i128) as i64
    }

    /// One of `items`.
    pub(crate) fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }

    /// A number from 0 up to but not including 1.
    pub(crate) fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A repeatable sequence, to test what is generated.
#[cfg(test)]
pub(crate) struct Seeded(u64);

#[cfg(test)]
impl Seeded {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed)
    }
}

#[cfg(test)]
impl Rng for Seeded {
    /// The `SplitMix64` generator.
    fn fill(&mut self, bytes: &mut [u8]) {
        for chunk in bytes.chunks_mut(8) {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            chunk.copy_from_slice(&z.to_le_bytes()[..chunk.len()]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_stay_below_their_bound_and_cover_it() {
        let mut rng = Seeded::new(1);
        let rng: &mut dyn Rng = &mut rng;
        let mut seen = [false; 6];
        for _ in 0..200 {
            let n = rng.below(6);
            assert!(n < 6);
            seen[n as usize] = true;
        }
        assert!(seen.iter().all(|seen| *seen));
        assert_eq!(rng.below(0), 0);
        assert_eq!(rng.below(1), 0);
    }

    #[test]
    fn a_range_includes_both_ends_in_either_order() {
        let mut rng = Seeded::new(2);
        let rng: &mut dyn Rng = &mut rng;
        let draws: Vec<i64> = (0..200).map(|_| rng.between(5, -5)).collect();
        assert!(draws.iter().all(|n| (-5..=5).contains(n)));
        assert!(draws.contains(&-5) && draws.contains(&5));
        assert_eq!(rng.between(3, 3), 3);
        // The widest range does not overflow.
        rng.between(i64::MIN, i64::MAX);
    }

    #[test]
    fn units_lie_between_zero_and_one() {
        let mut rng = Seeded::new(3);
        let rng: &mut dyn Rng = &mut rng;
        assert!(
            (0..200)
                .map(|_| rng.unit())
                .all(|x| (0.0..1.0).contains(&x))
        );
    }

    #[test]
    fn the_system_source_gives_different_bytes() {
        let mut rng = OsRng;
        let (mut a, mut b) = ([0u8; 16], [0u8; 16]);
        rng.fill(&mut a);
        rng.fill(&mut b);
        assert_ne!(a, b);
    }
}
