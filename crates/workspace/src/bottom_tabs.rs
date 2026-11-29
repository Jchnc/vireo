//! The header of the bottom panel: tabs switching between problems and the
//! terminal, and the buttons that maximize and close it.

use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex};
use vireo_ui::gpui::{
    AnyElement, App, IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
};
use vireo_ui::list::{TabItem, TabShape};

use crate::actions::{
    CloseBottomPanel, ToggleDebugConsole, ToggleMaximizedPanel, ToggleProblems, ToggleTerminal,
};
use crate::keybindings::with_shortcut;
use vireo_ui::zoom::crisp;

pub(crate) const HEIGHT: f32 = 30.0;

/// Which view of the bottom panel is showing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Problems,
    Terminal,
    DebugConsole,
}

/// Tabs on the left, `extra` buttons, a maximize or restore button and a
/// close button on the right. `maximized` is whether the panel fills the
/// window's body.
pub(crate) fn header(
    active: Tab,
    problems: usize,
    extra: Option<AnyElement>,
    maximized: bool,
    cx: &App,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let tab = |id: &'static str, label: String, tab: Tab| {
        let selected = tab == active;
        TabItem::new(id)
            .shape(TabShape::Pill)
            .label(label)
            .selected(selected)
            .on_click(move |_, window, cx| match tab {
                Tab::Problems if !selected => window.dispatch_action(Box::new(ToggleProblems), cx),
                Tab::Terminal if !selected => window.dispatch_action(Box::new(ToggleTerminal), cx),
                Tab::DebugConsole if !selected => {
                    window.dispatch_action(Box::new(ToggleDebugConsole), cx);
                }
                _ => {}
            })
    };
    let problems_label = if problems == 0 {
        "Problems".to_owned()
    } else {
        format!("Problems {problems}")
    };
    h_flex()
        .h(crisp(HEIGHT))
        .flex_none()
        .px_2()
        .gap_1()
        .items_center()
        .border_t_1()
        .border_color(theme.border)
        // In a panel too narrow for all of them the last tab is cut off, not the buttons.
        .child(
            h_flex()
                .min_w_0()
                .overflow_hidden()
                .gap_1()
                .items_center()
                .child(tab("bottom-problems", problems_label, Tab::Problems))
                .child(tab("bottom-terminal", "Terminal".to_owned(), Tab::Terminal))
                .child(tab(
                    "bottom-debug-console",
                    "Debug Console".to_owned(),
                    Tab::DebugConsole,
                )),
        )
        // What the panel adds shares the rest of the row and gives way before the buttons.
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .justify_end()
                .children(extra),
        )
        .child(
            h_flex()
                .flex_none()
                .gap_0p5()
                .child(
                    IconButton::new("bottom-maximize", maximize_icon(maximized))
                        .size(FieldSize::Small)
                        .tooltip(with_shortcut(
                            maximize_tip(maximized),
                            &ToggleMaximizedPanel,
                            cx,
                        ))
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(ToggleMaximizedPanel), cx);
                        }),
                )
                .child(
                    IconButton::new("bottom-close", IconName::X)
                        .size(FieldSize::Small)
                        .tooltip("Close Panel")
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(CloseBottomPanel), cx);
                        }),
                ),
        )
}

fn maximize_icon(maximized: bool) -> IconName {
    if maximized {
        IconName::Minimize2
    } else {
        IconName::Maximize2
    }
}

fn maximize_tip(maximized: bool) -> &'static str {
    if maximized {
        "Restore Panel Size"
    } else {
        "Maximize Panel"
    }
}
