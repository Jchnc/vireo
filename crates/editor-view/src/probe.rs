//! A stopwatch on the editors' layout and painting, for the performance
//! overlay.
//!
//! It is off unless something asks for it; until then each phase of the
//! editor element costs one relaxed load of a flag. While it is on, the time
//! the editors spend building and painting a frame adds up in a counter that
//! [`take`] empties.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

static ENABLED: AtomicBool = AtomicBool::new(false);
static NANOS: AtomicU64 = AtomicU64::new(0);

/// Starts or stops timing the editors. Stopping forgets what was counted.
pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
    NANOS.store(0, Ordering::Relaxed);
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
        Self(ENABLED.load(Ordering::Relaxed).then(Instant::now))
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

    // The flag and the counter are shared by the whole process, so the cases
    // run in one test.
    #[test]
    fn spans_count_only_while_timing_is_on() {
        set_enabled(false);
        drop(Span::start());
        assert_eq!(take(), Duration::ZERO);

        set_enabled(true);
        {
            let _span = Span::start();
            std::thread::sleep(Duration::from_millis(2));
        }
        let counted = take();
        assert!(counted >= Duration::from_millis(2), "{counted:?}");
        assert_eq!(take(), Duration::ZERO, "taking empties the counter");

        // A span that began while timing was off counts nothing when it ends.
        set_enabled(false);
        let span = Span::start();
        set_enabled(true);
        drop(span);
        assert_eq!(take(), Duration::ZERO);

        // Stopping forgets what was counted.
        {
            let _span = Span::start();
            std::thread::sleep(Duration::from_millis(1));
        }
        set_enabled(false);
        assert_eq!(take(), Duration::ZERO);
    }
}
