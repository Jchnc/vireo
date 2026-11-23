//! The header of the bottom panel, switching between problems and the
//! terminal.

use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex};
use vireo_ui::gpui::{
    AnyElement, App, IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    div, px,
};
use vireo_ui::list::{TabItem, TabShape};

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
    let theme = cx.theme();
    let tab = |id: &'static str, label: String, tab: Tab| {
        let selected = tab == active;
        TabItem::new(id)
            .shape(TabShape::Underline)
            .label(label)
            .selected(selected)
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
            IconButton::new("bottom-close", IconName::X)
                .size(FieldSize::Small)
                .tooltip("Close Panel")
                .on_click(|_, window, cx| window.dispatch_action(Box::new(CloseBottomPanel), cx)),
        )
}
