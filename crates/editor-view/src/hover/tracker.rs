//! When the hover popup opens and closes, as a state machine without clocks
//! or windows: the view feeds it pointer positions and elapsed delays and
//! does what it answers.

use std::ops::Range;
use std::time::Duration;

use vireo_ui::gpui::{Bounds, Pixels, px};

/// How long the pointer rests on a word before its popup opens.
pub(super) const SHOW_DELAY: Duration = Duration::from_millis(350);
/// How long the popup stays after the pointer left both word and popup,
/// time to get from one to the other.
pub(super) const GRACE: Duration = Duration::from_millis(300);

/// Slack around the strip between a word and its popup.
const CORRIDOR_SLACK: f32 = 3.0;

/// A wait the view starts on the tracker's behalf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Delay {
    /// Before opening.
    Show,
    /// Before closing.
    Grace,
}

impl Delay {
    pub(super) fn duration(self) -> Duration {
        match self {
            Delay::Show => SHOW_DELAY,
            Delay::Grace => GRACE,
        }
    }
}

/// Where the pointer is, as far as the popup is concerned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Pointer {
    /// Over a word or diagnostic spanning this range of the text.
    Word(Range<usize>),
    /// In the strip between the open popup's word and the popup.
    Corridor,
    /// Over the popup.
    Popup,
    /// Anywhere else.
    Away,
}

/// What the view does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Nothing,
    /// Start the wait, replacing any running one.
    Wait(Delay),
    /// Stop the running wait.
    CancelWait,
    /// Request and show the popup for this range.
    Open(Range<usize>),
    /// Remove the popup.
    Close,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    /// The pointer rests on a word; the popup opens when the wait ends.
    Pending(Range<usize>),
    Open {
        range: Range<usize>,
        /// The pointer left; the popup closes when the wait ends.
        leaving: bool,
    },
}

#[derive(Debug, Default)]
pub(super) struct Tracker {
    phase: Phase,
    /// Set by a click in the popup or by asking for it from the keyboard:
    /// the pointer no longer decides.
    pinned: bool,
}

fn overlap(a: &Range<usize>, b: &Range<usize>) -> bool {
    (a.start < b.end && b.start < a.end) || a == b
}

impl Tracker {
    pub(super) fn is_open(&self) -> bool {
        matches!(self.phase, Phase::Open { .. })
    }

    #[cfg(test)]
    fn is_pinned(&self) -> bool {
        self.pinned
    }

    /// The range the open popup describes.
    pub(super) fn range(&self) -> Option<&Range<usize>> {
        match &self.phase {
            Phase::Open { range, .. } => Some(range),
            _ => None,
        }
    }

    pub(super) fn pointer(&mut self, pointer: Pointer) -> Step {
        match (&mut self.phase, pointer) {
            (Phase::Idle, Pointer::Word(word)) => {
                self.phase = Phase::Pending(word);
                Step::Wait(Delay::Show)
            }
            (Phase::Idle, _) => Step::Nothing,
            (Phase::Pending(pending), Pointer::Word(word)) => {
                // Moving across the letters of one word starts nothing new.
                if overlap(pending, &word) {
                    Step::Nothing
                } else {
                    *pending = word;
                    Step::Wait(Delay::Show)
                }
            }
            (Phase::Pending(_), _) => {
                self.phase = Phase::Idle;
                Step::CancelWait
            }
            (Phase::Open { range, leaving }, Pointer::Word(word)) if overlap(range, &word) => {
                Self::stay(leaving)
            }
            (Phase::Open { leaving, .. }, Pointer::Corridor | Pointer::Popup) => {
                Self::stay(leaving)
            }
            (Phase::Open { leaving, .. }, Pointer::Word(_) | Pointer::Away) => {
                if self.pinned || *leaving {
                    Step::Nothing
                } else {
                    *leaving = true;
                    Step::Wait(Delay::Grace)
                }
            }
        }
    }

    /// The pointer is back on the word or the popup: stop a pending close.
    fn stay(leaving: &mut bool) -> Step {
        if std::mem::take(leaving) {
            Step::CancelWait
        } else {
            Step::Nothing
        }
    }

    /// A wait ended. `pointer_over_popup` is where the pointer is now, since
    /// it may have come to rest there without moving.
    pub(super) fn elapsed(&mut self, delay: Delay, pointer_over_popup: bool) -> Step {
        match (&self.phase, delay) {
            (Phase::Pending(range), Delay::Show) => {
                let range = range.clone();
                self.phase = Phase::Open {
                    range: range.clone(),
                    leaving: false,
                };
                Step::Open(range)
            }
            (Phase::Open { leaving: true, .. }, Delay::Grace) if !self.pinned => {
                if pointer_over_popup {
                    return self.pointer(Pointer::Popup);
                }
                self.phase = Phase::Idle;
                Step::Close
            }
            _ => Step::Nothing,
        }
    }

    /// Opens for `range` at once and keeps the popup until dismissed.
    pub(super) fn show_now(&mut self, range: Range<usize>) -> Step {
        self.phase = Phase::Open {
            range: range.clone(),
            leaving: false,
        };
        self.pinned = true;
        Step::Open(range)
    }

    /// The popup was clicked: it stays until dismissed.
    pub(super) fn pin(&mut self) -> Step {
        self.pinned = true;
        match &mut self.phase {
            Phase::Open { leaving, .. } => Self::stay(leaving),
            _ => Step::Nothing,
        }
    }

    /// Closes for good: Escape, typing, scrolling, a click elsewhere.
    pub(super) fn dismiss(&mut self) -> Step {
        let was_open = self.is_open();
        *self = Self::default();
        if was_open {
            Step::Close
        } else {
            Step::CancelWait
        }
    }
}

/// The strip between a hovered word and its popup. A pointer in it is on
/// its way from one to the other, so it does not count as leaving.
pub(super) fn corridor(word: Bounds<Pixels>, popup: Bounds<Pixels>) -> Bounds<Pixels> {
    let (top, bottom) = if popup.top() >= word.bottom() {
        (word.bottom(), popup.top())
    } else {
        (popup.bottom(), word.top())
    };
    let slack = px(CORRIDOR_SLACK);
    Bounds::from_corners(
        vireo_ui::gpui::point(word.left().min(popup.left()), top - slack),
        vireo_ui::gpui::point(word.right().max(popup.right()), bottom + slack),
    )
}

#[cfg(test)]
mod tests {
    use vireo_ui::gpui::{point, size};

    use super::*;

    fn word(start: usize, end: usize) -> Pointer {
        Pointer::Word(start..end)
    }

    /// A tracker with the popup open on `3..8`.
    fn open() -> Tracker {
        let mut tracker = Tracker::default();
        tracker.pointer(word(3, 8));
        assert_eq!(tracker.elapsed(Delay::Show, false), Step::Open(3..8));
        tracker
    }

    #[test]
    fn resting_on_a_word_opens_after_the_delay() {
        let mut tracker = Tracker::default();
        assert_eq!(tracker.pointer(word(3, 8)), Step::Wait(Delay::Show));
        assert_eq!(tracker.elapsed(Delay::Show, false), Step::Open(3..8));
        assert!(tracker.is_open());
        assert_eq!(tracker.range(), Some(&(3..8)));
    }

    #[test]
    fn moving_within_a_word_does_not_restart_the_wait() {
        let mut tracker = Tracker::default();
        tracker.pointer(word(3, 8));
        assert_eq!(tracker.pointer(word(3, 8)), Step::Nothing);
        assert_eq!(tracker.pointer(word(3, 8)), Step::Nothing);
        assert_eq!(tracker.pointer(word(10, 12)), Step::Wait(Delay::Show));
        assert_eq!(tracker.elapsed(Delay::Show, false), Step::Open(10..12));
    }

    #[test]
    fn leaving_before_the_delay_opens_nothing() {
        let mut tracker = Tracker::default();
        tracker.pointer(word(3, 8));
        assert_eq!(tracker.pointer(Pointer::Away), Step::CancelWait);
        assert_eq!(tracker.elapsed(Delay::Show, false), Step::Nothing);
        assert!(!tracker.is_open());
    }

    #[test]
    fn leaving_the_word_closes_after_the_grace_period() {
        let mut tracker = open();
        assert_eq!(tracker.pointer(Pointer::Away), Step::Wait(Delay::Grace));
        assert_eq!(tracker.pointer(Pointer::Away), Step::Nothing);
        assert_eq!(tracker.elapsed(Delay::Grace, false), Step::Close);
        assert!(!tracker.is_open());
    }

    #[test]
    fn reaching_the_popup_in_time_keeps_it_open() {
        let mut tracker = open();
        tracker.pointer(Pointer::Away);
        assert_eq!(tracker.pointer(Pointer::Popup), Step::CancelWait);
        assert_eq!(tracker.elapsed(Delay::Grace, false), Step::Nothing);
        assert!(tracker.is_open());
        // Leaving it again starts a fresh grace period.
        assert_eq!(tracker.pointer(Pointer::Away), Step::Wait(Delay::Grace));
    }

    #[test]
    fn the_corridor_and_the_word_itself_keep_it_open() {
        let mut tracker = open();
        assert_eq!(tracker.pointer(Pointer::Corridor), Step::Nothing);
        tracker.pointer(Pointer::Away);
        assert_eq!(tracker.pointer(Pointer::Corridor), Step::CancelWait);
        tracker.pointer(Pointer::Away);
        assert_eq!(tracker.pointer(word(4, 6)), Step::CancelWait);
    }

    #[test]
    fn another_word_counts_as_leaving() {
        let mut tracker = open();
        assert_eq!(tracker.pointer(word(20, 24)), Step::Wait(Delay::Grace));
        assert_eq!(tracker.elapsed(Delay::Grace, false), Step::Close);
    }

    #[test]
    fn a_pointer_resting_on_the_popup_keeps_it_when_the_wait_ends() {
        let mut tracker = open();
        tracker.pointer(Pointer::Away);
        assert_eq!(tracker.elapsed(Delay::Grace, true), Step::CancelWait);
        assert!(tracker.is_open());
    }

    #[test]
    fn a_pinned_popup_ignores_the_pointer() {
        let mut tracker = open();
        tracker.pointer(Pointer::Popup);
        tracker.pin();
        assert_eq!(tracker.pointer(Pointer::Away), Step::Nothing);
        assert_eq!(tracker.pointer(word(20, 24)), Step::Nothing);
        assert_eq!(tracker.elapsed(Delay::Grace, false), Step::Nothing);
        assert!(tracker.is_open());
        assert_eq!(tracker.dismiss(), Step::Close);
        assert!(!tracker.is_pinned());
    }

    #[test]
    fn pinning_cancels_a_pending_close() {
        let mut tracker = open();
        tracker.pointer(Pointer::Away);
        assert_eq!(tracker.pin(), Step::CancelWait);
    }

    #[test]
    fn showing_from_the_keyboard_pins() {
        let mut tracker = Tracker::default();
        assert_eq!(tracker.show_now(5..5), Step::Open(5..5));
        assert!(tracker.is_open() && tracker.is_pinned());
        assert_eq!(tracker.pointer(Pointer::Away), Step::Nothing);
    }

    #[test]
    fn dismissing_resets_everything() {
        let mut tracker = Tracker::default();
        assert_eq!(tracker.dismiss(), Step::CancelWait);
        tracker.pointer(word(3, 8));
        assert_eq!(tracker.dismiss(), Step::CancelWait);
        assert_eq!(tracker.elapsed(Delay::Show, false), Step::Nothing);
    }

    #[test]
    fn the_corridor_spans_the_gap_on_either_side() {
        let word = Bounds::new(point(px(100.0), px(50.0)), size(px(40.0), px(20.0)));
        let below = Bounds::new(point(px(92.0), px(72.0)), size(px(300.0), px(100.0)));
        let strip = corridor(word, below);
        assert!(strip.contains(&point(px(120.0), px(71.0))));
        assert!(strip.contains(&point(px(300.0), px(71.0))));
        assert!(!strip.contains(&point(px(120.0), px(90.0))));
        assert!(!strip.contains(&point(px(120.0), px(40.0))));

        let above = Bounds::new(point(px(92.0), px(-50.0)), size(px(300.0), px(98.0)));
        let strip = corridor(word, above);
        assert!(strip.contains(&point(px(120.0), px(49.0))));
        assert!(!strip.contains(&point(px(120.0), px(60.0))));
    }
}
