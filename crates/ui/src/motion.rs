//! How the interface moves: two lengths of time, two curves, the helpers that make a thing
//! appear, how a spring feels and how colors blend while they change.
//!
//! The scale is small on purpose. A small change, such as a menu, a tip or a popup appearing,
//! takes [`FAST`]; a larger one, such as a dialog, a notice or a panel, takes [`STANDARD`]. What
//! arrives eases out ([`enter`]) and what travels eases in and out ([`travel`]). Components do
//! not write a duration or a curve of their own: they use these, or [`appear`] and
//! [`fade_in`], which are built from them. The lengths are the ones of the component library's
//! theme tokens, which its dialogs, notices, dropdowns and tooltips take theirs from, so that
//! the whole window moves at the same two speeds.
//!
//! Nothing that moves holds up the interface. What appears starts part way, so that it is on
//! the screen and takes keys and clicks from its first frame, and it never moves what is under
//! the pointer.
//!
//! GPUI's animations already hold still when [`reduce_motion`](gpui_kit::App::reduce_motion)
//! is on: a switch then jumps to its new state and a spinner stops turning. What turns it on
//! is the `workbench.reduce_motion` setting, which follows the operating system by default
//! (see [`prefer`]).
//!
//! What goes round and round, a spinner or the pulse of a skeleton, is drawn at
//! [`LOOP_FPS`] frames a second instead of at the rate of the display. GPUI draws the
//! whole window for each frame of an animation, so a ring that turns at 144 Hz takes a
//! third of a core for as long as it is shown, where twenty turns of it look the same.
//! A frame of a loop only asks the view that shows it to be drawn again, so what a
//! window keeps in views that are cached stays as it was drawn.

use std::cell::Cell;
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::base::{apply_system_reduce_motion, set_reduce_motion_preference};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    Animation, AnimationElement, AnimationExt as _, App, ElementId, EntityId, Hsla, IntoElement,
    Rgba, SpringConfig, Styled, Window, WindowId, ease_in_out, ease_out_quint,
};

use crate::surface;

pub use gpui_kit::component::{DURATION_FAST as FAST, DURATION_NORMAL as STANDARD};

/// How much of its opacity what appears starts with, so that it is there from the first frame.
pub const APPEAR_FROM: f32 = 0.55;

/// The curve of what arrives: quick at first and settling slowly, which reads as an answer to
/// what the person just did.
pub fn enter() -> impl Fn(f32) -> f32 + 'static {
    ease_out_quint()
}

/// The curve of what travels from one place to another: slow at both ends.
#[must_use]
pub fn travel(progress: f32) -> f32 {
    ease_in_out(progress)
}

/// The opacity of what appears, `progress` of the way through.
#[must_use]
pub fn rise(progress: f32) -> f32 {
    APPEAR_FROM + (1.0 - APPEAR_FROM) * progress
}

/// `element` fading in over [`FAST`] when it is first drawn, for a piece of the window that is
/// shown. `id` tells it from the others and starts it again: the animation runs once for each
/// time the element is drawn after a frame without it. Reduce motion shows it at once.
pub fn fade_in<E>(element: E, id: impl Into<ElementId>) -> AnimationElement<E>
where
    E: Styled + IntoElement + 'static,
{
    element.with_animation(
        id,
        Animation::new(FAST).with_easing(enter()),
        |element, progress| element.opacity(rise(progress)),
    )
}

/// `element`, a floating surface made with [`surface::popover`], appearing over [`FAST`]: it
/// fades in and its shadow follows it, a little behind, so that the shadow is not seen through a
/// card that is still translucent. See [`fade_in`] for `id`.
pub fn appear<E>(element: E, id: impl Into<ElementId>, cx: &App) -> AnimationElement<E>
where
    E: Styled + IntoElement + 'static,
{
    let dark = cx.theme().is_dark();
    element.with_animation(
        id,
        Animation::new(FAST).with_easing(enter()),
        move |element, progress| {
            element
                .opacity(rise(progress))
                .shadow(surface::shadow_at(dark, progress.powi(3)))
        },
    )
}

/// Tells when a piece of the window that comes and goes has just been shown, so that it can
/// fade in then and not when the window opens with it already there.
#[derive(Debug, Default)]
pub struct Showings {
    was: Cell<Option<bool>>,
    times: Cell<u32>,
}

impl Showings {
    /// Notes whether the piece is `visible` in this frame. While it is visible after having been
    /// hidden at least once, answers how many times it was shown, which is the `id` to give
    /// [`fade_in`] so that each showing fades in; it answers nothing for a piece that has not
    /// been hidden since the window opened.
    pub fn seen(&self, visible: bool) -> Option<u32> {
        let was = self.was.replace(Some(visible));
        if visible && was == Some(false) {
            self.times.set(self.times.get() + 1);
        }
        (visible && self.times.get() > 0).then(|| self.times.get())
    }
}

/// What decides whether motion is reduced: the person's setting, or the system's.
pub use gpui_kit::base::ReduceMotionPreference as Preference;

/// Chooses what reduces motion: the person's setting, or the operating system's when it is
/// [`Preference::System`], which is read again each time this is called.
pub fn prefer(preference: Preference, cx: &mut App) {
    set_reduce_motion_preference(preference, cx);
}

/// Reads the operating system's setting again, for a window that went on while the person
/// changed it. It changes nothing while the person's own setting decides.
pub fn follow_system(cx: &mut App) {
    apply_system_reduce_motion(cx);
}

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
    fn the_scale_is_the_one_of_the_component_librarys_tokens() {
        let tokens = gpui_kit::component::MotionTokens::default();
        assert_eq!(tokens.duration_fast, FAST);
        assert_eq!(tokens.duration_normal, STANDARD);
        assert!(FAST < STANDARD);
        assert_eq!(FAST, Duration::from_millis(120));
        assert_eq!(STANDARD, Duration::from_millis(180));
    }

    #[test]
    fn what_appears_is_on_the_screen_from_its_first_frame() {
        assert!((rise(0.0) - APPEAR_FROM).abs() < 1e-6);
        assert!(rise(0.0) > 0.3, "it must not start out of sight");
        assert!((rise(1.0) - 1.0).abs() < 1e-6);
        assert!(rise(0.5) > rise(0.25));
    }

    #[test]
    fn the_curves_start_at_nothing_and_end_at_everything() {
        let arrive = enter();
        for curve in [&arrive as &dyn Fn(f32) -> f32, &travel] {
            assert!(curve(0.0).abs() < 1e-6);
            assert!((curve(1.0) - 1.0).abs() < 1e-6);
        }
        // What arrives has gone most of the way by half time; what travels, only half.
        assert!(arrive(0.5) > 0.9);
        assert!((travel(0.5) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_piece_that_was_there_from_the_start_does_not_fade_in() {
        let panel = Showings::default();
        assert_eq!(panel.seen(true), None);
        assert_eq!(panel.seen(true), None);
    }

    #[test]
    fn each_showing_of_a_piece_has_an_id_of_its_own() {
        let panel = Showings::default();
        assert_eq!(panel.seen(false), None);
        assert_eq!(panel.seen(true), Some(1));
        // Frames that go on drawing it keep the same animation.
        assert_eq!(panel.seen(true), Some(1));
        assert_eq!(panel.seen(false), None);
        assert_eq!(panel.seen(true), Some(2));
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
