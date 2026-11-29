//! The toolbar that floats over the editors while a program is debugged: what the program is
//! doing, continue or pause, the three ways to step, restart and stop.

use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, App, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled, div, px,
};
use vireo_ui::surface::{Surface, popover};
use vireo_ui::zoom::zoomed;

use crate::actions::{
    PauseDebugging, RestartDebugging, StartDebugging, StepInto, StepOut, StepOver, StopDebugging,
};
use crate::debug::model::Phase;
use crate::keybindings::with_shortcut;

/// What is left clear of the toolbar on either side of the editors, in pixels at a zoom of one.
const MARGIN: f32 = 8.0;

/// How wide the toolbar is, at a zoom of one, with the word beside the dot, the grip and no
/// name of a program; and what each of the three costs.
const FULL_WIDTH: f32 = 250.0;
const WORD_WIDTH: f32 = 50.0;
const GRIP_WIDTH: f32 = 18.0;
const NAME_WIDTH: f32 = 164.0;

/// How much of itself the toolbar draws, as the room the editors leave it allows: it gives up
/// the name of the program first, then the word beside its dot, then the grip, and goes on
/// being a row of buttons after that.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Look {
    /// Everything, with the name of the program of a session of several.
    Named,
    /// The word beside the dot and the grip.
    Full,
    /// The dot alone, and the grip.
    Dot,
    /// The dot and the buttons.
    Bare,
    /// The same, and still too wide: it starts where the editors do instead of in their middle.
    Cramped,
}

impl Look {
    /// The look for `room` pixels, at a zoom of one, from the left of the editors to the right
    /// of the window; `named` is whether the session has several programs.
    fn within(room: f32, named: bool) -> Self {
        let room = room - 2.0 * MARGIN;
        let tiers = [
            (Self::Named, FULL_WIDTH + NAME_WIDTH),
            (Self::Full, FULL_WIDTH),
            (Self::Dot, FULL_WIDTH - WORD_WIDTH),
            (Self::Bare, FULL_WIDTH - WORD_WIDTH - GRIP_WIDTH),
        ];
        tiers
            .into_iter()
            .find(|&(look, width)| (named || look != Self::Named) && width <= room)
            .map_or(Self::Cramped, |(look, _)| look)
    }

    fn name(self) -> bool {
        self == Self::Named
    }

    fn word(self) -> bool {
        self <= Self::Full
    }

    fn grip(self) -> bool {
        self <= Self::Dot
    }
}

/// One button: dispatches `action` and says so, with its shortcut, when rested on.
fn button(
    id: &'static str,
    icon: IconName,
    tip: &'static str,
    action: &dyn Action,
    tint: Option<Hsla>,
    enabled: bool,
    cx: &App,
) -> IconButton {
    let dispatched = action.boxed_clone();
    let button = IconButton::new(id, icon)
        .size(FieldSize::Small)
        .disabled(!enabled)
        .tooltip(with_shortcut(tip, action, cx))
        .on_click(move |_, window, cx| window.dispatch_action(dispatched.boxed_clone(), cx));
    match tint {
        Some(tint) => button.text_color(tint),
        None => button,
    }
}

/// The button that pauses a running program and continues a paused one.
fn go_button(phase: Phase, cx: &App) -> IconButton {
    let theme = cx.theme();
    let running = phase == Phase::Running;
    let (action, icon, tip, tint) = if running {
        (
            &PauseDebugging as &dyn Action,
            IconName::Pause,
            "Pause",
            theme.warning,
        )
    } else {
        (
            &StartDebugging as &dyn Action,
            IconName::Play,
            "Continue",
            theme.success,
        )
    };
    button(
        "debug-go",
        icon,
        tip,
        action,
        Some(tint),
        running || phase == Phase::Stopped,
        cx,
    )
}

/// What the program is doing, as a dot and a word, which keep their width so that the buttons
/// beside them do not move when the word changes.
fn state(phase: Phase, word: bool, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (color, label) = match phase {
        Phase::Stopped => (theme.warning, "Paused"),
        Phase::Running => (theme.success, "Running"),
        Phase::Starting | Phase::Idle => (theme.primary, "Starting"),
    };
    h_flex()
        .w(zoomed(if word { 72.0 } else { 22.0 }))
        .pl_2()
        .gap_1p5()
        .items_center()
        .text_size(zoomed(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.muted_foreground)
        .child(div().size(zoomed(6.0)).flex_none().rounded_full().bg(color))
        .when(word, |row| row.child(label))
}

/// The program of the session the buttons act on, when it has more than one: its name, which
/// gives way to the buttons when it is long.
fn target_name(name: &str, cx: &App) -> impl IntoElement + use<> {
    div()
        .max_w(zoomed(150.0))
        .px_1p5()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .text_size(zoomed(12.0))
        .text_color(cx.theme().muted_foreground)
        .child(name.to_owned())
}

/// A thin rule between the groups of buttons.
fn divider(cx: &App) -> Div {
    div()
        .w(px(1.0))
        .h(zoomed(14.0))
        .mx_0p5()
        .bg(cx.theme().border)
}

/// The toolbar for a session in `phase`, as a layer over the window that leaves everything
/// beside the toolbar to the editors. `target` names the program the buttons act on, when
/// the session has several. `left` is the width of what lies to the left of the editors, to
/// center on them, and `top` how far down the window they begin; `room` is the width, at a
/// zoom of one, from the left of the editors to the right of the window, which the toolbar
/// shows less of when it is short.
pub(crate) fn toolbar(
    phase: Phase,
    target: Option<&str>,
    (left, top): (f32, f32),
    room: f32,
    cx: &App,
) -> impl IntoElement + use<> {
    let look = Look::within(room, target.is_some());
    let theme = cx.theme();
    let stopped = phase == Phase::Stopped;
    let pill = popover(h_flex(), theme, Surface::Small)
        .gap_0p5()
        .items_center()
        .p_0p5()
        .rounded_full()
        // A click on the toolbar is not a click on the code under it.
        .occlude()
        .when(look.grip(), |pill| {
            pill.child(vireo_ui::occlusion::occluder(zoomed(16.0)))
        })
        .child(state(phase, look.word(), cx))
        .children(
            target
                .filter(|_| look.name())
                .map(|name| target_name(name, cx)),
        )
        .child(divider(cx))
        .child(go_button(phase, cx))
        .child(divider(cx))
        .child(button(
            "debug-step-over",
            IconName::RedoDot,
            "Step Over",
            &StepOver,
            None,
            stopped,
            cx,
        ))
        .child(button(
            "debug-step-into",
            IconName::ArrowDownToDot,
            "Step Into",
            &StepInto,
            None,
            stopped,
            cx,
        ))
        .child(button(
            "debug-step-out",
            IconName::ArrowUpFromDot,
            "Step Out",
            &StepOut,
            None,
            stopped,
            cx,
        ))
        .child(divider(cx))
        .child(button(
            "debug-restart",
            IconName::RotateCcw,
            "Restart",
            &RestartDebugging,
            None,
            true,
            cx,
        ))
        .child(button(
            "debug-stop",
            IconName::Square,
            "Stop",
            &StopDebugging,
            Some(theme.danger),
            true,
            cx,
        ));
    div()
        .absolute()
        .top(zoomed(top))
        .left(zoomed(left))
        .right_0()
        .flex()
        .overflow_hidden()
        .when(look == Look::Cramped, |row| {
            row.justify_start().pl(zoomed(MARGIN))
        })
        .when(look != Look::Cramped, Styled::justify_center)
        .child(pill)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_window_shows_all_of_it() {
        assert_eq!(Look::within(900.0, true), Look::Named);
    }

    #[test]
    fn the_name_of_the_program_goes_first() {
        let room = FULL_WIDTH + 2.0 * MARGIN + 20.0;
        assert_eq!(Look::within(room, true), Look::Full);
    }

    #[test]
    fn then_the_word_and_then_the_grip() {
        let without_word = FULL_WIDTH - WORD_WIDTH + 2.0 * MARGIN;
        assert_eq!(Look::within(without_word, false), Look::Dot);
        assert_eq!(Look::within(without_word - GRIP_WIDTH, false), Look::Bare);
    }

    #[test]
    fn a_row_of_buttons_that_is_still_too_wide_starts_at_the_left() {
        assert_eq!(Look::within(100.0, true), Look::Cramped);
    }

    #[test]
    fn a_session_of_one_program_has_no_name_to_give_up() {
        let look = Look::within(900.0, false);
        assert_eq!(look, Look::Full);
        assert!(look.word() && look.grip() && !look.name());
    }

    #[test]
    fn what_a_look_draws() {
        assert!(Look::Named.name() && Look::Named.word() && Look::Named.grip());
        assert!(!Look::Dot.word() && Look::Dot.grip());
        assert!(!Look::Bare.grip() && !Look::Cramped.grip());
    }
}
