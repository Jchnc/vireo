//! Popups that open when the pointer rests on something, stay while it
//! travels into them, and close once it is gone: tooltips, the editor's hover
//! popup and its blame card. [`Tracker`] is the state machine, without clocks
//! or windows; [`Sticky`] pairs it with the wait and the popup's bounds, and
//! the owner does what it answers.

use std::ops::Range;
use std::time::Duration;

use gpui_kit::{Bounds, Context, Keystroke, Pixels, Point, Task, Window, point, px};

/// How long the pointer rests on its target before the popup opens.
pub const SHOW_DELAY: Duration = Duration::from_millis(350);
/// How long the popup stays after the pointer left both target and popup,
/// time to get from one to the other.
pub const GRACE: Duration = Duration::from_millis(300);

/// Slack around the strip between a target and its popup.
const CORRIDOR_SLACK: f32 = 3.0;

/// What a popup is for: a word, a diagnostic or the blame text.
pub trait Target: Clone {
    /// Whether `other` is the same thing, so that moving from one to the
    /// other starts nothing new.
    fn same_as(&self, other: &Self) -> bool;
}

/// A word or diagnostic spanning this range of the text; ranges that
/// overlap are one target.
impl Target for Range<usize> {
    fn same_as(&self, other: &Self) -> bool {
        (self.start < other.end && other.start < self.end) || self == other
    }
}

/// A wait the view starts on the tracker's behalf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delay {
    /// Before opening.
    Show,
    /// Before closing.
    Grace,
}

impl Delay {
    /// How long the wait lasts.
    pub fn duration(self) -> Duration {
        match self {
            Delay::Show => SHOW_DELAY,
            Delay::Grace => GRACE,
        }
    }
}

/// Where the pointer is, as far as the popup is concerned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pointer<T> {
    /// Over a target.
    Over(T),
    /// In the strip between the open popup's target and the popup.
    Corridor,
    /// Over the popup.
    Popup,
    /// Anywhere else.
    Away,
}

/// What the view does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step<T> {
    /// Nothing to do.
    Nothing,
    /// Start the wait, replacing any running one.
    Wait(Delay),
    /// Stop the running wait.
    CancelWait,
    /// Request and show the popup for this target.
    Open(T),
    /// Remove the popup.
    Close,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase<T> {
    Idle,
    /// The pointer rests on a target; the popup opens when the wait ends.
    Pending(T),
    Open {
        target: T,
        /// The pointer left; the popup closes when the wait ends.
        leaving: bool,
    },
}

/// When a popup opens and closes, from where the pointer is.
#[derive(Debug)]
pub struct Tracker<T> {
    phase: Phase<T>,
    /// Set by a click in the popup or by asking for it from the keyboard:
    /// the pointer no longer decides.
    pinned: bool,
}

impl<T> Default for Tracker<T> {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            pinned: false,
        }
    }
}

impl<T: Target> Tracker<T> {
    /// Whether nothing is pending or open.
    pub fn is_idle(&self) -> bool {
        matches!(self.phase, Phase::Idle)
    }

    /// Whether the popup is up.
    pub fn is_open(&self) -> bool {
        matches!(self.phase, Phase::Open { .. })
    }

    /// Whether a click or the keyboard pinned the popup.
    pub fn is_pinned(&self) -> bool {
        self.pinned
    }

    /// What the open popup describes.
    pub fn target(&self) -> Option<&T> {
        match &self.phase {
            Phase::Open { target, .. } => Some(target),
            _ => None,
        }
    }

    /// The pointer moved to `pointer`.
    pub fn pointer(&mut self, pointer: Pointer<T>) -> Step<T> {
        match (&mut self.phase, pointer) {
            (Phase::Idle, Pointer::Over(target)) => {
                self.phase = Phase::Pending(target);
                Step::Wait(Delay::Show)
            }
            (Phase::Idle, _) => Step::Nothing,
            (Phase::Pending(pending), Pointer::Over(target)) => {
                // Moving across the letters of one word starts nothing new.
                if pending.same_as(&target) {
                    Step::Nothing
                } else {
                    *pending = target;
                    Step::Wait(Delay::Show)
                }
            }
            (Phase::Pending(_), _) => {
                self.phase = Phase::Idle;
                Step::CancelWait
            }
            (Phase::Open { target, leaving }, Pointer::Over(over)) if target.same_as(&over) => {
                Self::stay(leaving)
            }
            (Phase::Open { leaving, .. }, Pointer::Corridor | Pointer::Popup) => {
                Self::stay(leaving)
            }
            (Phase::Open { leaving, .. }, Pointer::Over(_) | Pointer::Away) => {
                if self.pinned || *leaving {
                    Step::Nothing
                } else {
                    *leaving = true;
                    Step::Wait(Delay::Grace)
                }
            }
        }
    }

    /// The pointer is back on the target or the popup: stop a pending close.
    fn stay(leaving: &mut bool) -> Step<T> {
        if std::mem::take(leaving) {
            Step::CancelWait
        } else {
            Step::Nothing
        }
    }

    /// A wait ended. `pointer_over_popup` is where the pointer is now, since
    /// it may have come to rest there without moving.
    pub fn elapsed(&mut self, delay: Delay, pointer_over_popup: bool) -> Step<T> {
        match (&self.phase, delay) {
            (Phase::Pending(target), Delay::Show) => {
                let target = target.clone();
                self.phase = Phase::Open {
                    target: target.clone(),
                    leaving: false,
                };
                Step::Open(target)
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

    /// Opens for `target` at once and keeps the popup until dismissed.
    pub fn show_now(&mut self, target: T) -> Step<T> {
        self.phase = Phase::Open {
            target: target.clone(),
            leaving: false,
        };
        self.pinned = true;
        Step::Open(target)
    }

    /// The popup was clicked: it stays until dismissed.
    pub fn pin(&mut self) -> Step<T> {
        self.pinned = true;
        match &mut self.phase {
            Phase::Open { leaving, .. } => Self::stay(leaving),
            _ => Step::Nothing,
        }
    }

    /// Closes for good: Escape, typing, scrolling, a click elsewhere.
    pub fn dismiss(&mut self) -> Step<T> {
        let was_open = self.is_open();
        *self = Self::default();
        if was_open {
            Step::Close
        } else {
            Step::CancelWait
        }
    }
}

/// A [`Tracker`] with the wait it asks for and where its popup was drawn.
pub struct Sticky<T> {
    /// What the pointer's whereabouts mean for the popup.
    pub tracker: Tracker<T>,
    /// The running delay: before opening, or before closing.
    timer: Option<Task<()>>,
    /// Where the popup was drawn last frame.
    bounds: Option<Bounds<Pixels>>,
    /// How long the pointer rests before the popup opens; owners that want it calmer than the
    /// editor's popups, as tips do, change it.
    pub show_delay: Duration,
    /// How long the popup stays after the pointer left it and its target.
    pub grace: Duration,
}

impl<T> Default for Sticky<T> {
    fn default() -> Self {
        Self {
            tracker: Tracker::default(),
            timer: None,
            bounds: None,
            show_delay: Delay::Show.duration(),
            grace: Delay::Grace.duration(),
        }
    }
}

impl<T: Target> Sticky<T> {
    /// A popup that opens once the pointer has rested for `show_delay`.
    pub fn after(show_delay: Duration) -> Self {
        Self {
            show_delay,
            ..Self::default()
        }
    }

    /// Remembers where the popup was drawn, or that it is gone.
    pub fn set_bounds(&mut self, bounds: Option<Bounds<Pixels>>) {
        self.bounds = bounds;
    }

    /// Whether `position` is over the popup, where it was drawn.
    pub fn over_popup(&self, position: Point<Pixels>) -> bool {
        self.bounds.is_some_and(|bounds| bounds.contains(&position))
    }

    /// Whether `position` is between the popup and `target`, where it was
    /// drawn.
    pub fn in_corridor(&self, position: Point<Pixels>, target: Bounds<Pixels>) -> bool {
        self.bounds
            .is_some_and(|popup| corridor(target, popup).contains(&position))
    }

    /// Does the waiting the tracker asked for, calling `on_elapsed` on the
    /// owner when a wait ends. What the owner must do itself, opening or
    /// closing the popup, is handed back.
    pub fn settle<V: 'static>(
        &mut self,
        step: Step<T>,
        window: &mut Window,
        cx: &mut Context<V>,
        on_elapsed: fn(&mut V, Delay, &mut Window, &mut Context<V>),
    ) -> Option<Step<T>> {
        match step {
            Step::Nothing => None,
            Step::CancelWait => {
                self.timer = None;
                None
            }
            Step::Wait(delay) => {
                let wait = self.wait_for(delay);
                self.timer = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        on_elapsed(this, delay, window, cx);
                    });
                }));
                None
            }
            Step::Open(_) => {
                self.timer = None;
                Some(step)
            }
            Step::Close => Some(step),
        }
    }

    /// How long the wait `delay` lasts for this popup.
    pub fn wait_for(&self, delay: Delay) -> Duration {
        match delay {
            Delay::Show => self.show_delay,
            Delay::Grace => self.grace,
        }
    }

    /// A wait ended, with the pointer at `pointer`.
    pub fn elapsed(&mut self, delay: Delay, pointer: Point<Pixels>) -> Step<T> {
        self.timer = None;
        let over_popup = self.over_popup(pointer);
        self.tracker.elapsed(delay, over_popup)
    }

    /// Removes the popup and forgets what led to it; whether it was open.
    pub fn reset(&mut self) -> bool {
        let was_open = self.tracker.is_open();
        self.tracker.dismiss();
        self.timer = None;
        self.bounds = None;
        was_open
    }
}

/// Whether `keystroke` types or edits text, which a popup gives way to
/// instead of keeping the pointer's company.
#[must_use]
pub fn types_text(keystroke: &Keystroke) -> bool {
    let modifiers = keystroke.modifiers;
    if modifiers.control || modifiers.platform || modifiers.alt {
        return false;
    }
    keystroke.key_char.is_some()
        || matches!(
            keystroke.key.as_str(),
            "left" | "right" | "backspace" | "delete" | "enter" | "tab"
        )
}

/// The strip between a target and its popup. A pointer in it is on its way
/// from one to the other, so it does not count as leaving.
pub fn corridor(target: Bounds<Pixels>, popup: Bounds<Pixels>) -> Bounds<Pixels> {
    let (top, bottom) = if popup.top() >= target.bottom() {
        (target.bottom(), popup.top())
    } else {
        (popup.bottom(), target.top())
    };
    let slack = px(CORRIDOR_SLACK);
    Bounds::from_corners(
        point(target.left().min(popup.left()), top - slack),
        point(target.right().max(popup.right()), bottom + slack),
    )
}

#[cfg(test)]
mod tests {
    use gpui_kit::size;

    use super::*;

    type Words = Tracker<Range<usize>>;

    fn word(start: usize, end: usize) -> Pointer<Range<usize>> {
        Pointer::Over(start..end)
    }

    /// A tracker with the popup open on `3..8`.
    fn open() -> Words {
        let mut tracker = Words::default();
        tracker.pointer(word(3, 8));
        assert_eq!(tracker.elapsed(Delay::Show, false), Step::Open(3..8));
        tracker
    }

    #[test]
    fn resting_on_a_word_opens_after_the_delay() {
        let mut tracker = Words::default();
        assert_eq!(tracker.pointer(word(3, 8)), Step::Wait(Delay::Show));
        assert_eq!(tracker.elapsed(Delay::Show, false), Step::Open(3..8));
        assert!(tracker.is_open());
        assert_eq!(tracker.target(), Some(&(3..8)));
    }

    #[test]
    fn moving_within_a_word_does_not_restart_the_wait() {
        let mut tracker = Words::default();
        tracker.pointer(word(3, 8));
        assert_eq!(tracker.pointer(word(3, 8)), Step::Nothing);
        assert_eq!(tracker.pointer(word(3, 8)), Step::Nothing);
        assert_eq!(tracker.pointer(word(10, 12)), Step::Wait(Delay::Show));
        assert_eq!(tracker.elapsed(Delay::Show, false), Step::Open(10..12));
    }

    #[test]
    fn leaving_before_the_delay_opens_nothing() {
        let mut tracker = Words::default();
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
        let mut tracker = Words::default();
        assert_eq!(tracker.show_now(5..5), Step::Open(5..5));
        assert!(tracker.is_open() && tracker.is_pinned());
        assert_eq!(tracker.pointer(Pointer::Away), Step::Nothing);
    }

    #[test]
    fn dismissing_resets_everything() {
        let mut tracker = Words::default();
        assert_eq!(tracker.dismiss(), Step::CancelWait);
        tracker.pointer(word(3, 8));
        assert_eq!(tracker.dismiss(), Step::CancelWait);
        assert_eq!(tracker.elapsed(Delay::Show, false), Step::Nothing);
    }

    /// A target without extent, such as the blame text: the only one there is.
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Only;

    impl Target for Only {
        fn same_as(&self, _: &Self) -> bool {
            true
        }
    }

    #[test]
    fn a_single_target_follows_the_same_timing() {
        let mut tracker = Tracker::<Only>::default();
        assert_eq!(
            tracker.pointer(Pointer::Over(Only)),
            Step::Wait(Delay::Show)
        );
        assert_eq!(tracker.pointer(Pointer::Over(Only)), Step::Nothing);
        assert_eq!(tracker.elapsed(Delay::Show, false), Step::Open(Only));
        assert_eq!(tracker.pointer(Pointer::Away), Step::Wait(Delay::Grace));
        // The pointer gets to the popup before the grace period ends.
        assert_eq!(tracker.pointer(Pointer::Popup), Step::CancelWait);
        tracker.pin();
        assert_eq!(tracker.pointer(Pointer::Away), Step::Nothing);
        assert_eq!(tracker.dismiss(), Step::Close);
    }

    #[test]
    fn an_owner_can_lengthen_the_waits() {
        let sticky = Sticky::<Only>::default();
        assert_eq!(sticky.wait_for(Delay::Show), SHOW_DELAY);
        assert_eq!(sticky.wait_for(Delay::Grace), GRACE);
        let mut slow = Sticky::<Only>::after(Duration::from_millis(500));
        assert_eq!(slow.wait_for(Delay::Show), Duration::from_millis(500));
        assert_eq!(slow.wait_for(Delay::Grace), GRACE);
        slow.grace = Duration::from_millis(80);
        assert_eq!(slow.wait_for(Delay::Grace), Duration::from_millis(80));
    }

    #[test]
    fn overlapping_ranges_are_one_target() {
        assert!((3..8).same_as(&(7..9)));
        assert!((3..3).same_as(&(3..3)));
        assert!(!(3..8).same_as(&(8..9)));
    }

    #[test]
    fn typing_and_editing_keys_replace_a_popup() {
        let key = |text: &'static str| Keystroke::parse(text).expect("a keystroke");
        assert!(types_text(&Keystroke {
            key_char: Some("a".into()),
            ..key("a")
        }));
        assert!(types_text(&key("backspace")));
        assert!(types_text(&key("shift-left")));
        assert!(!types_text(&key("ctrl-c")));
        assert!(!types_text(&key("alt-left")));
        assert!(!types_text(&key("escape")));
        assert!(!types_text(&key("up")));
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
