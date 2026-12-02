//! What the performance overlay measures, kept as short rings of samples.
//!
//! Nothing here reads a clock: the caller passes the time, so the figures
//! can be tested and nothing runs unless the overlay is on.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Frames kept for the percentiles and the sparkline.
const FRAMES: usize = 120;
/// Keystrokes kept for their latest, average and worst.
const KEYS: usize = 12;
/// Keys waiting for a frame at once. More than a frame ever sees.
const MAX_PENDING_KEYS: usize = 16;
/// Frames kept between two reports; a window drawing faster than the
/// reports are read forgets the oldest.
const REPORTED_FRAMES: usize = 4096;
/// A key whose frame came later than this was not what the frame was drawn
/// for: the key changed nothing on screen, and a frame came by afterwards.
const MAX_KEY_LATENCY: Duration = Duration::from_millis(250);

/// The frames and keystrokes seen since the overlay was shown.
#[derive(Default)]
pub(super) struct Stats {
    /// The time each frame took to build and paint, oldest first.
    frames: VecDeque<Duration>,
    /// From each keystroke to the end of the frame that showed it.
    keys: VecDeque<Duration>,
    /// Keystrokes that no frame has shown yet.
    pending: Vec<Instant>,
    /// When the frame being built began.
    started: Option<Instant>,
    /// What the editors spent on the last frame that drew them.
    editor: Option<Duration>,
    /// Frames painted since the last [`Stats::take_report`].
    unreported: VecDeque<Duration>,
    /// The longest key wait since the last report.
    unreported_key: Option<Duration>,
    /// Every frame and key since [`Stats::start_capture`], for a scripted run.
    capture: Option<Capture>,
}

/// Every frame and key a scripted run saw between two points, in the order they came.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Capture {
    /// The time each frame took to build and paint.
    pub frames: Vec<Duration>,
    /// From each keystroke to the end of the frame that showed it.
    pub keys: Vec<Duration>,
    /// Frames that drew an editor.
    pub editor_frames: usize,
}

/// What the frames since the last report were like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Report {
    /// How many frames were painted; in an idle window, the wakeups.
    pub frames: usize,
    pub median: Duration,
    pub p95: Duration,
    pub worst: Duration,
    /// The longest a key waited for its frame, when keys were pressed.
    pub worst_key: Option<Duration>,
}

impl Stats {
    /// A frame begins to be built.
    pub(super) fn frame_started(&mut self, now: Instant) {
        self.started = Some(now);
    }

    /// A key arrived, and waits for the frame that shows what it did.
    pub(super) fn key_pressed(&mut self, now: Instant) {
        if self.pending.len() < MAX_PENDING_KEYS {
            self.pending.push(now);
        }
    }

    /// The frame that began at [`Stats::frame_started`] has been painted;
    /// `editor` is what the editors spent on it, zero when they were not
    /// drawn.
    pub(super) fn frame_painted(&mut self, now: Instant, editor: Duration) {
        if let Some(started) = self.started.take() {
            let time = now.saturating_duration_since(started);
            push(&mut self.frames, FRAMES, time);
            push(&mut self.unreported, REPORTED_FRAMES, time);
            if let Some(capture) = &mut self.capture {
                capture.frames.push(time);
                capture.editor_frames += usize::from(!editor.is_zero());
            }
        }
        for pressed in self.pending.drain(..) {
            let latency = now.saturating_duration_since(pressed);
            // A scripted run types keys that all change the text, so a late frame is theirs,
            // and is exactly what it looks for.
            if let Some(capture) = &mut self.capture {
                capture.keys.push(latency);
            }
            if latency <= MAX_KEY_LATENCY {
                push(&mut self.keys, KEYS, latency);
                self.unreported_key = self.unreported_key.max(Some(latency));
            }
        }
        if !editor.is_zero() {
            self.editor = Some(editor);
        }
    }

    /// Starts keeping every frame and key from now on, forgetting what an earlier capture held.
    pub(super) fn start_capture(&mut self) {
        self.capture = Some(Capture::default());
    }

    /// The frames with an editor in them that the running capture has kept.
    pub(super) fn captured_editor_frames(&self) -> usize {
        self.capture
            .as_ref()
            .map_or(0, |capture| capture.editor_frames)
    }

    /// Stops keeping them and hands back what was kept; nothing when no capture was started.
    pub(super) fn finish_capture(&mut self) -> Capture {
        self.capture.take().unwrap_or_default()
    }

    /// The frames painted since the last report, which starts over. `None`
    /// when the window did not draw: an idle one.
    pub(super) fn take_report(&mut self) -> Option<Report> {
        let mut times = Vec::from(std::mem::take(&mut self.unreported));
        times.sort_unstable();
        let at = |percent: usize| {
            let rank = (percent * times.len()).div_ceil(100).max(1);
            times.get(rank - 1).copied()
        };
        Some(Report {
            frames: times.len(),
            median: at(50)?,
            p95: at(95)?,
            worst: *times.last()?,
            worst_key: self.unreported_key.take(),
        })
    }

    /// The frame times, oldest first.
    pub(super) fn frames(&self) -> impl ExactSizeIterator<Item = Duration> + '_ {
        self.frames.iter().copied()
    }

    pub(super) fn last_frame(&self) -> Option<Duration> {
        self.frames.back().copied()
    }

    /// The frame time that `percent` of the recent frames were within.
    pub(super) fn frame_percentile(&self, percent: usize) -> Option<Duration> {
        let mut sorted: Vec<Duration> = self.frames().collect();
        sorted.sort_unstable();
        // Nearest rank: the smallest value with at least `percent` of the
        // samples at or below it.
        let rank = (percent * sorted.len()).div_ceil(100).max(1);
        sorted.get(rank - 1).copied()
    }

    /// What the editors spent on the last frame that drew them.
    pub(super) fn editor(&self) -> Option<Duration> {
        self.editor
    }

    pub(super) fn last_key(&self) -> Option<Duration> {
        self.keys.back().copied()
    }

    pub(super) fn average_key(&self) -> Option<Duration> {
        let count = u32::try_from(self.keys.len())
            .ok()
            .filter(|&count| count > 0)?;
        Some(self.keys.iter().sum::<Duration>() / count)
    }

    pub(super) fn worst_key(&self) -> Option<Duration> {
        self.keys.iter().max().copied()
    }
}

fn push(ring: &mut VecDeque<Duration>, capacity: usize, sample: Duration) {
    if ring.len() == capacity {
        ring.pop_front();
    }
    ring.push_back(sample);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    /// Paints a frame that took `millis`, `after` the clock's start.
    fn frame(stats: &mut Stats, clock: Instant, after: u64, millis: u64) {
        stats.frame_started(clock + ms(after));
        stats.frame_painted(clock + ms(after + millis), Duration::ZERO);
    }

    #[test]
    fn nothing_is_known_before_the_first_frame() {
        let stats = Stats::default();
        assert_eq!(stats.last_frame(), None);
        assert_eq!(stats.frame_percentile(50), None);
        assert_eq!(stats.last_key(), None);
        assert_eq!(stats.average_key(), None);
        assert_eq!(stats.worst_key(), None);
        assert_eq!(stats.editor(), None);
    }

    #[test]
    fn frames_are_timed_from_start_to_paint() {
        let (mut stats, clock) = (Stats::default(), Instant::now());
        frame(&mut stats, clock, 0, 7);
        frame(&mut stats, clock, 100, 3);
        assert_eq!(stats.last_frame(), Some(ms(3)));
        assert_eq!(stats.frames().collect::<Vec<_>>(), [ms(7), ms(3)]);
        // A paint with no start before it has nothing to measure.
        stats.frame_painted(clock + ms(500), Duration::ZERO);
        assert_eq!(stats.frames().len(), 2);
    }

    #[test]
    fn percentiles_use_the_nearest_rank() {
        let (mut stats, clock) = (Stats::default(), Instant::now());
        for millis in 1..=100 {
            frame(&mut stats, clock, millis * 200, millis);
        }
        // Only the last 120 are kept, and there are 100.
        assert_eq!(stats.frame_percentile(50), Some(ms(50)));
        assert_eq!(stats.frame_percentile(95), Some(ms(95)));
        assert_eq!(stats.frame_percentile(100), Some(ms(100)));
        assert_eq!(stats.frame_percentile(0), Some(ms(1)));
    }

    #[test]
    fn a_report_covers_the_frames_since_the_last_one() {
        let (mut stats, clock) = (Stats::default(), Instant::now());
        assert_eq!(stats.take_report(), None, "no frame, no report");
        for millis in 1..=20 {
            frame(&mut stats, clock, millis * 100, millis);
        }
        assert_eq!(
            stats.take_report(),
            Some(Report {
                frames: 20,
                median: ms(10),
                p95: ms(19),
                worst: ms(20),
                worst_key: None,
            })
        );
        assert_eq!(stats.take_report(), None, "reporting starts over");
        frame(&mut stats, clock, 5_000, 3);
        let report = stats.take_report().expect("one frame");
        assert_eq!((report.frames, report.worst), (1, ms(3)));

        stats.key_pressed(clock + ms(6_000));
        frame(&mut stats, clock, 6_001, 4);
        assert_eq!(stats.take_report().and_then(|r| r.worst_key), Some(ms(5)));
    }

    #[test]
    fn a_capture_keeps_everything_between_its_start_and_its_end() {
        let (mut stats, clock) = (Stats::default(), Instant::now());
        frame(&mut stats, clock, 0, 2);
        stats.start_capture();
        stats.key_pressed(clock + ms(100));
        stats.frame_started(clock + ms(101));
        stats.frame_painted(clock + ms(104), ms(1));
        frame(&mut stats, clock, 200, 5);
        let capture = stats.finish_capture();
        assert_eq!(capture.frames, [ms(3), ms(5)]);
        assert_eq!(capture.keys, [ms(4)]);
        assert_eq!(capture.editor_frames, 1);
        frame(&mut stats, clock, 300, 6);
        assert_eq!(stats.finish_capture(), Capture::default());
    }

    #[test]
    fn a_report_keeps_the_latest_frames_only() {
        let (mut stats, clock) = (Stats::default(), Instant::now());
        for index in 0..u64::try_from(REPORTED_FRAMES + 5).expect("fits") {
            frame(&mut stats, clock, index * 10, 1);
        }
        assert_eq!(
            stats.take_report().map(|report| report.frames),
            Some(REPORTED_FRAMES)
        );
    }

    #[test]
    fn a_single_frame_is_every_percentile() {
        let (mut stats, clock) = (Stats::default(), Instant::now());
        frame(&mut stats, clock, 0, 9);
        assert_eq!(stats.frame_percentile(50), Some(ms(9)));
        assert_eq!(stats.frame_percentile(95), Some(ms(9)));
    }

    #[test]
    fn the_oldest_frames_drop_out() {
        let (mut stats, clock) = (Stats::default(), Instant::now());
        for index in 0..u64::try_from(FRAMES + 30).expect("fits") {
            frame(&mut stats, clock, index * 100, 1 + index);
        }
        assert_eq!(stats.frames().len(), FRAMES);
        assert_eq!(stats.frames().next(), Some(ms(31)));
    }

    #[test]
    fn keys_wait_for_the_frame_that_follows_them() {
        let (mut stats, clock) = (Stats::default(), Instant::now());
        stats.key_pressed(clock + ms(10));
        stats.key_pressed(clock + ms(14));
        stats.frame_started(clock + ms(16));
        stats.frame_painted(clock + ms(24), Duration::ZERO);
        // 14 and 10 ms from the keys to the end of the frame.
        assert_eq!(stats.last_key(), Some(ms(10)));
        assert_eq!(stats.worst_key(), Some(ms(14)));
        assert_eq!(stats.average_key(), Some(ms(12)));
        // They were shown; a later frame owes them nothing.
        frame(&mut stats, clock, 100, 5);
        assert_eq!(stats.last_key(), Some(ms(10)));
    }

    #[test]
    fn a_key_that_changed_nothing_is_not_charged_to_a_late_frame() {
        let (mut stats, clock) = (Stats::default(), Instant::now());
        stats.key_pressed(clock);
        // The cursor blinked half a second later.
        frame(&mut stats, clock, 500, 4);
        assert_eq!(stats.last_key(), None);
        assert_eq!(stats.last_frame(), Some(ms(4)));
    }

    #[test]
    fn only_so_many_keys_wait_at_once() {
        let (mut stats, clock) = (Stats::default(), Instant::now());
        for _ in 0..100 {
            stats.key_pressed(clock);
        }
        stats.frame_started(clock);
        stats.frame_painted(clock + ms(1), Duration::ZERO);
        assert_eq!(stats.keys.len(), KEYS);
    }

    #[test]
    fn the_editor_time_is_the_last_one_seen() {
        let (mut stats, clock) = (Stats::default(), Instant::now());
        stats.frame_started(clock);
        stats.frame_painted(clock + ms(8), ms(3));
        // A frame that reused the editors says nothing new.
        frame(&mut stats, clock, 100, 2);
        assert_eq!(stats.editor(), Some(ms(3)));
        stats.frame_started(clock + ms(200));
        stats.frame_painted(clock + ms(210), ms(6));
        assert_eq!(stats.editor(), Some(ms(6)));
    }
}
