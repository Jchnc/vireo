//! Whether somebody is working in a window, which work behind it gives way to.
//!
//! Reading every file of a folder to index it takes a processor's time for as
//! long as it runs. While the user types or scrolls that time is the window's,
//! and while they are away, or in another program, nothing wants it, so the
//! work can take as much as it likes. The window tells when it saw a key, a
//! click or a scroll and whether it is the one in front; work behind it asks
//! [`busy`] between two of its steps.

use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

/// How long after a key, a click or a scroll the user counts as working: the
/// pause between two bursts of typing, and the time a scroll rests.
pub const BUSY_FOR: Duration = Duration::from_millis(1500);

/// When the last input was, in milliseconds after the first look at the clock,
/// plus one; zero when there was none.
static LAST_INPUT: AtomicU64 = AtomicU64::new(0);

/// Whether a window of the program is in front. A window that has not said it
/// is not does not count as away.
static IN_FRONT: AtomicBool = AtomicBool::new(true);

fn clock() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

fn millis_since_start(at: Instant) -> u64 {
    u64::try_from(at.saturating_duration_since(clock()).as_millis())
        .unwrap_or(u64::MAX - 1)
        .saturating_add(1)
}

/// Notes that a key, a click or a scroll reached a window just now.
pub fn note_input() {
    LAST_INPUT.store(millis_since_start(Instant::now()), Ordering::Relaxed);
}

/// Notes whether a window of the program is the one in front.
pub fn set_in_front(in_front: bool) {
    IN_FRONT.store(in_front, Ordering::Relaxed);
}

/// Whether the user is working in a window now: one is in front and had input
/// within [`BUSY_FOR`].
pub fn busy() -> bool {
    busy_at(Instant::now())
}

fn busy_at(now: Instant) -> bool {
    let last = LAST_INPUT.load(Ordering::Relaxed);
    IN_FRONT.load(Ordering::Relaxed)
        && last != 0
        && millis_since_start(now).saturating_sub(last)
            < u64::try_from(BUSY_FOR.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// The state is the process's, so the tests that change it take turns.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    #[test]
    fn the_user_is_busy_for_a_while_after_input_and_not_when_away() {
        let _turn = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_in_front(true);
        LAST_INPUT.store(0, Ordering::Relaxed);
        let now = Instant::now();
        assert!(!busy_at(now), "nothing was typed yet");

        note_input();
        assert!(busy());
        assert!(busy_at(Instant::now() + BUSY_FOR / 2));
        assert!(!busy_at(Instant::now() + BUSY_FOR * 2));

        set_in_front(false);
        assert!(!busy(), "another program is in front");
        set_in_front(true);
    }
}
