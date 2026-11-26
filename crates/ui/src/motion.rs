//! What the controls that move share: how a spring feels, and how colors blend while
//! they change.
//!
//! GPUI's animations already hold still when [`reduce_motion`](gpui_kit::App::reduce_motion)
//! is on, which the `workbench.reduce_motion` setting turns on for the whole application: a
//! switch then jumps to its new state and a spinner stops turning.
//!
//! What goes round and round, a spinner or the pulse of a skeleton, is drawn at
//! [`LOOP_FPS`] frames a second instead of at the rate of the display. GPUI draws the
//! whole window for each frame of an animation, so a ring that turns at 144 Hz takes a
//! third of a core for as long as it is shown, where twenty turns of it look the same.
//! A frame of a loop only asks the view that shows it to be drawn again, so what a
//! window keeps in views that are cached stays as it was drawn.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::{App, EntityId, Hsla, Rgba, SpringConfig, Window, WindowId};

/// How many times a second what loops is drawn.
pub const LOOP_FPS: u64 = 20;

/// The time between two frames of what loops.
const LOOP_STEP: Duration = Duration::from_millis(1000 / LOOP_FPS);

/// How far through a loop of `period` it is, `elapsed` after it began: a share from 0 up
/// to 1, in whole steps of the frame, so that what loops stands still between two frames.
#[must_use]
pub fn turn_at(elapsed: Duration, period: Duration) -> f32 {
    let step = LOOP_STEP.as_millis();
    let millis = elapsed.as_millis() / step * step;
    let period = period.as_millis().max(1);
    let into = u16::try_from(millis % period).unwrap_or(u16::MAX);
    f32::from(into) / f32::from(u16::try_from(period).unwrap_or(u16::MAX))
}

/// How far through a loop of `period` it is now. Every loop that has the same period is at
/// the same place, so spinners turn together.
#[must_use]
pub fn turn(period: Duration) -> f32 {
    static BEGAN: OnceLock<Instant> = OnceLock::new();
    turn_at(BEGAN.get_or_init(Instant::now).elapsed(), period)
}

/// Draws the view that is drawing now again at the next frame of what loops, for something
/// in it that has to keep turning. Called for each such thing in each frame, it asks once.
pub fn keep_looping(window: &Window, cx: &App) {
    static WAITING: Mutex<Option<HashSet<(WindowId, EntityId)>>> = Mutex::new(None);
    if cx.reduce_motion() {
        return;
    }
    let key = (window.window_handle().window_id(), window.current_view());
    let first = WAITING
        .lock()
        .is_ok_and(|mut waiting| waiting.get_or_insert_with(HashSet::new).insert(key));
    if !first {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(LOOP_STEP).await;
        if let Ok(mut waiting) = WAITING.lock()
            && let Some(waiting) = waiting.as_mut()
        {
            waiting.remove(&key);
        }
        cx.update(|cx| cx.notify(key.1));
    })
    .detach();
}

/// The spring that moves a knob, a thumb or a highlight to where it belongs: quick, and
/// settling with the smallest overshoot.
pub const SNAP: SpringConfig = SpringConfig::new(700.0, 42.0, 1.0);

/// The color `t` of the way from `from` to `to`, `t` being clamped to `0..=1`.
///
/// The blend is made in RGB, which keeps the middle of two colors from passing through
/// a hue neither of them has, as it does in HSL.
#[must_use]
pub fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let (a, b) = (Rgba::from(from), Rgba::from(to));
    let step = |from: f32, to: f32| from + (to - from) * t;
    Hsla::from(Rgba {
        r: step(a.r, b.r),
        g: step(a.g, b.g),
        b: step(a.b, b.b),
        a: step(a.a, b.a),
    })
}

#[cfg(test)]
mod tests {
    use gpui_kit::{hsla, rgb};

    use super::*;

    #[test]
    fn a_loop_stands_still_between_two_frames_and_wraps_at_its_period() {
        let turn = Duration::from_millis(900);
        let at = |millis| turn_at(Duration::from_millis(millis), turn);
        assert!((at(0) - 0.0).abs() < 1e-6);
        // Frames are 50 ms apart: nothing moves before the next one.
        assert!((at(49) - 0.0).abs() < 1e-6);
        assert!((at(50) - 50.0 / 900.0).abs() < 1e-6);
        assert!((at(99) - at(50)).abs() < 1e-6);
        // Half way through, and around again.
        assert!((at(450) - 0.5).abs() < 1e-6);
        assert!((at(900) - 0.0).abs() < 1e-6);
        assert!((at(1350) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_loop_has_whole_frames_when_its_period_is_a_whole_number_of_them() {
        // A spinner's turn of 900 ms has 18 frames, a skeleton's pulse of 1,600 ms has 32.
        for period in [900_u64, 1600] {
            let frames: HashSet<u32> = (0..period)
                .map(|millis| {
                    let turn = Duration::from_millis(period);
                    turn_at(Duration::from_millis(millis), turn).to_bits()
                })
                .collect();
            let count = u64::try_from(frames.len()).expect("a few frames");
            assert_eq!(count, period / 50, "{period}");
        }
    }

    #[test]
    fn the_ends_of_a_mix_are_its_colors() {
        let (red, blue) = (hsla(0.0, 1.0, 0.5, 1.0), hsla(0.66, 1.0, 0.5, 1.0));
        assert_eq!(Rgba::from(mix(red, blue, 0.0)), Rgba::from(red));
        let end = Rgba::from(mix(red, blue, 1.0));
        let blue = Rgba::from(blue);
        assert!((end.r - blue.r).abs() < 1e-4 && (end.b - blue.b).abs() < 1e-4);
    }

    #[test]
    fn the_middle_of_black_and_white_is_gray() {
        let middle = Rgba::from(mix(
            Hsla::from(rgb(0x0000_0000)),
            Hsla::from(rgb(0x00ff_ffff)),
            0.5,
        ));
        assert!((middle.r - 0.5).abs() < 1e-3);
        assert!((middle.g - 0.5).abs() < 1e-3);
    }

    #[test]
    fn a_mix_stays_between_its_ends() {
        let (a, b) = (hsla(0.1, 0.5, 0.2, 0.0), hsla(0.1, 0.5, 0.8, 1.0));
        assert_eq!(mix(a, b, -3.0).a, mix(a, b, 0.0).a);
        assert!((mix(a, b, 7.0).a - 1.0).abs() < 1e-4);
    }
}
