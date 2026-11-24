//! The toolbar that floats over the editors while a program is debugged: continue or pause,
//! the three ways to step, restart and stop.

use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex};
use vireo_ui::gpui::{
    Action, App, Div, Hsla, IntoElement, ParentElement as _, Styled as _, div, px,
};
use vireo_ui::zoom::zoomed;

use crate::actions::{
    PauseDebugging, RestartDebugging, StartDebugging, StepInto, StepOut, StepOver, StopDebugging,
};
use crate::debug::model::Phase;
use crate::keybindings::with_shortcut;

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

/// A thin rule between the groups of buttons.
fn divider(cx: &App) -> Div {
    div()
        .w(px(1.0))
        .h(zoomed(14.0))
        .mx_0p5()
        .bg(cx.theme().border)
}

/// The toolbar for a session in `phase`, as a layer over the window that leaves everything
/// beside the toolbar to the editors. `left` is the width of what lies to the left of the
/// editors, to center on them, and `top` how far down the window they begin.
pub(crate) fn toolbar(phase: Phase, (left, top): (f32, f32), cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let stopped = phase == Phase::Stopped;
    let running = phase == Phase::Running;
    let (go, go_icon, go_tip, go_tint) = if running {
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
    let pill = h_flex()
        .gap_0p5()
        .items_center()
        .p_0p5()
        .rounded_full()
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .shadow_md()
        .child(button(
            "debug-go",
            go_icon,
            go_tip,
            go,
            Some(go_tint),
            stopped || running,
            cx,
        ))
        .child(divider(cx))
        .child(button(
            "debug-step-over",
            IconName::RedoDot,
            "Step Over",
            &StepOver,
            Some(theme.primary),
            stopped,
            cx,
        ))
        .child(button(
            "debug-step-into",
            IconName::ArrowDownToDot,
            "Step Into",
            &StepInto,
            Some(theme.primary),
            stopped,
            cx,
        ))
        .child(button(
            "debug-step-out",
            IconName::ArrowUpFromDot,
            "Step Out",
            &StepOut,
            Some(theme.primary),
            stopped,
            cx,
        ))
        .child(divider(cx))
        .child(button(
            "debug-restart",
            IconName::RotateCcw,
            "Restart",
            &RestartDebugging,
            Some(theme.success),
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
        .justify_center()
        .child(pill)
}
