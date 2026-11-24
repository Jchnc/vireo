//! A stopwatch on the editors' layout and painting, for the performance
//! overlay.
//!
//! It is off unless something asks for it; until then each phase of the
//! editor element costs one relaxed load of a counter. While at least one
//! [`Guard`] from [`enable`] is alive, the time the editors spend building
//! and painting a frame adds up in a counter that [`take`] empties.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// How many guards are alive.
static USERS: AtomicUsize = AtomicUsize::new(0);
static NANOS: AtomicU64 = AtomicU64::new(0);

/// Keeps the timing on while it lives.
#[must_use = "the timing stops when the guard is dropped"]
#[derive(Debug)]
pub struct Guard(());

/// Starts timing the editors, until the guard is dropped. Several guards can
/// be alive at once, and timing lasts until the last one goes.
pub fn enable() -> Guard {
    USERS.fetch_add(1, Ordering::Relaxed);
    Guard(())
}

impl Drop for Guard {
    fn drop(&mut self) {
        if USERS.fetch_sub(1, Ordering::Relaxed) == 1 {
            NANOS.store(0, Ordering::Relaxed);
        }
    }
}

/// The time the editors have spent laying out and painting since the last
/// call, which is the cost of the last frame that drew them. Zero when no
/// editor was drawn, as in a frame that reused them.
pub fn take() -> Duration {
    Duration::from_nanos(NANOS.swap(0, Ordering::Relaxed))
}

/// Counts the time from its creation to its drop, when timing is on.
pub(crate) struct Span(Option<Instant>);

impl Span {
    pub(crate) fn start() -> Self {
        Self((USERS.load(Ordering::Relaxed) > 0).then(Instant::now))
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some(start) = self.0 {
            let nanos = u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX);
            NANOS.fetch_add(nanos, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spend(millis: u64) {
        let _span = Span::start();
        std::thread::sleep(Duration::from_millis(millis));
    }

    // The counters are shared by the whole process, so the cases run in one
    // test.
    #[test]
    fn spans_count_only_while_a_guard_lives() {
        spend(1);
        assert_eq!(take(), Duration::ZERO, "nothing was asked for");

        let guard = enable();
        spend(2);
        let counted = take();
        assert!(counted >= Duration::from_millis(2), "{counted:?}");
        assert_eq!(take(), Duration::ZERO, "taking empties the counter");

        // Timing lasts until the last guard goes, whatever order they go in.
        let second = enable();
        drop(guard);
        spend(1);
        assert!(take() >= Duration::from_millis(1));
        drop(second);
        spend(1);
        assert_eq!(take(), Duration::ZERO);

        // A span that began while timing was off counts nothing when it ends.
        let span = Span::start();
        let guard = enable();
        drop(span);
        assert_eq!(take(), Duration::ZERO);

        // The last guard forgets what was counted.
        spend(1);
        drop(guard);
        assert_eq!(take(), Duration::ZERO);
    }
}
