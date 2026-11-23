//! The header of the bottom panel, switching between problems and the
//! terminal.

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::tooltip::Tooltip;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use vireo_ui::gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use crate::actions::{CloseBottomPanel, ToggleProblems, ToggleTerminal};

pub(crate) const HEIGHT: f32 = 30.0;

/// Which view of the bottom panel is showing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Problems,
    Terminal,
}

/// Tabs on the left, `extra` buttons and a close button on the right.
pub(crate) fn header(
    active: Tab,
    problems: usize,
    extra: Option<AnyElement>,
    cx: &App,
) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let tab = |id: &'static str, label: String, tab: Tab| {
        let selected = tab == active;
        let underline = theme.primary;
        div()
            .id(id)
            .h_full()
            .flex()
            .items_center()
            .px_1()
            .border_b_1()
            .border_color(if selected {
                underline
            } else {
                theme.transparent
            })
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if selected {
                theme.foreground
            } else {
                theme.muted_foreground
            })
            .hover(|style| style.text_color(theme.foreground))
            .child(label)
            .on_click(move |_, window, cx| match tab {
                Tab::Problems if !selected => window.dispatch_action(Box::new(ToggleProblems), cx),
                Tab::Terminal if !selected => window.dispatch_action(Box::new(ToggleTerminal), cx),
                _ => {}
            })
    };
    let problems_label = if problems == 0 {
        "PROBLEMS".to_owned()
    } else {
        format!("PROBLEMS {problems}")
    };
    let hover = theme.list_hover;
    h_flex()
        .h(px(HEIGHT))
        .flex_none()
        .px_3()
        .gap_3()
        .border_t_1()
        .border_color(theme.border)
        .child(tab("bottom-problems", problems_label, Tab::Problems))
        .child(tab("bottom-terminal", "TERMINAL".to_owned(), Tab::Terminal))
        .child(div().flex_1())
        .children(extra)
        .child(
            div()
                .id("bottom-close")
                .flex()
                .items_center()
                .justify_center()
                .size(px(22.0))
                .rounded(px(4.0))
                .text_color(theme.muted_foreground)
                .hover(move |style| style.bg(hover))
                .child(Icon::new(IconName::X).with_size(px(14.0)))
                .tooltip(|window, cx| Tooltip::new("Close Panel").build(window, cx))
                .on_click(|_, window, cx| window.dispatch_action(Box::new(CloseBottomPanel), cx)),
        )
}
