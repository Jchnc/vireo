//! How soon a tip comes up, which depends on whether the user has been reading tips.
//!
//! A tip that came up the moment the pointer touched a button would flash across the interface
//! while the pointer only travels, so the first one waits [`SHOW_AFTER`] for the pointer to rest.
//! Once one is up the user is reading, and the buttons beside it, along a toolbar, answer at
//! once. The same holds for a moment after the last tip went ([`COOLDOWN`]), time to get to the
//! next button. A press, a key or a menu sends everything back to waiting.

use std::time::{Duration, Instant};

/// How long the pointer rests on a button before the first tip comes up.
pub(super) const SHOW_AFTER: Duration = Duration::from_millis(500);
/// How long after a tip went the next one still comes up at once.
pub(super) const COOLDOWN: Duration = Duration::from_millis(400);

/// Whether tips are warm: one is up, or one just went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Warmup {
    /// A tip is up.
    showing: bool,
    /// When the last tip went, if the pointer has been among tips since.
    closed_at: Option<Instant>,
}

impl Warmup {
    /// How long the pointer has to rest on a button, at `now`, before its tip comes up.
    pub(super) fn wait(&self, now: Instant) -> Duration {
        if self.is_warm(now) {
            Duration::ZERO
        } else {
            SHOW_AFTER
        }
    }

    fn is_warm(&self, now: Instant) -> bool {
        self.showing
            || self
                .closed_at
                .is_some_and(|at| now.saturating_duration_since(at) < COOLDOWN)
    }

    /// A tip came up.
    pub(super) fn opened(&mut self) {
        self.showing = true;
        self.closed_at = None;
    }

    /// The tip went at `now` because the pointer left: the next one may come at once.
    pub(super) fn closed(&mut self, now: Instant) {
        self.showing = false;
        self.closed_at = Some(now);
    }

    /// The tip was sent away by a press, a key, a scroll or a menu: the next one waits.
    pub(super) fn cooled(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn later(from: Instant, millis: u64) -> Instant {
        from + Duration::from_millis(millis)
    }

    #[test]
    fn the_first_tip_waits_for_the_pointer_to_rest() {
        let now = Instant::now();
        assert_eq!(Warmup::default().wait(now), SHOW_AFTER);
    }

    #[test]
    fn while_a_tip_is_up_the_next_comes_at_once() {
        let now = Instant::now();
        let mut warmup = Warmup::default();
        warmup.opened();
        assert_eq!(warmup.wait(now), Duration::ZERO);
        assert_eq!(warmup.wait(later(now, 60_000)), Duration::ZERO);
    }

    #[test]
    fn the_next_tip_still_comes_at_once_for_a_moment_after_one_went() {
        let now = Instant::now();
        let mut warmup = Warmup::default();
        warmup.opened();
        warmup.closed(now);
        assert_eq!(warmup.wait(later(now, 1)), Duration::ZERO);
        assert_eq!(warmup.wait(later(now, 399)), Duration::ZERO);
        // Then the pointer has been away long enough to be travelling again.
        assert_eq!(warmup.wait(later(now, 400)), SHOW_AFTER);
        assert_eq!(warmup.wait(later(now, 5_000)), SHOW_AFTER);
    }

    #[test]
    fn a_press_a_key_or_a_menu_sends_the_tips_back_to_waiting() {
        let now = Instant::now();
        let mut warmup = Warmup::default();
        warmup.opened();
        warmup.cooled();
        assert_eq!(warmup.wait(now), SHOW_AFTER);
        warmup.opened();
        warmup.closed(now);
        warmup.cooled();
        assert_eq!(warmup.wait(later(now, 1)), SHOW_AFTER);
    }

    #[test]
    fn a_new_tip_ends_the_cool_down() {
        let now = Instant::now();
        let mut warmup = Warmup::default();
        warmup.closed(now);
        warmup.opened();
        // Open, so warm however long it has been.
        assert_eq!(warmup.wait(later(now, 10_000)), Duration::ZERO);
    }

    #[test]
    fn a_clock_that_went_back_does_not_panic() {
        let now = Instant::now();
        let mut warmup = Warmup::default();
        warmup.closed(later(now, 100));
        assert_eq!(warmup.wait(now), Duration::ZERO);
    }
}
