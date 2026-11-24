//! What the panel shows where there is no list of tests: while the tools
//! build and list them, when they found none, when they could not, and when
//! the filter keeps none.

use vireo_ui::form::{Button, ButtonKind};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::spinner::Spinner;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, ParentElement as _, Styled as _, div,
};

use super::{Load, TestEvent, TestPanel};
use crate::scm_panel::state_card;
use vireo_ui::zoom::zoomed;

impl TestPanel {
    /// The card that stands for the list while there is none to show.
    pub(super) fn state(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let empty = self.suite.is_empty();
        match self.load {
            Load::Idle | Load::Listing if empty => Some(
                state_card(
                    IconName::FlaskConical,
                    theme.primary,
                    "Listing tests",
                    "Building the tests and asking each tool for its list. A first run can take a minute.",
                    &theme,
                )
                .child(
                    div()
                        .mt_2()
                        .child(Spinner::new().with_size(zoomed(16.0)).color(theme.muted_foreground)),
                )
                .into_any_element(),
            ),
            Load::Ready if empty && self.problems.is_empty() => Some(
                state_card(
                    IconName::FlaskConical,
                    theme.muted_foreground,
                    "No tests found",
                    &self.none_found(),
                    &theme,
                )
                .child(Self::retry_button(cx))
                .into_any_element(),
            ),
            Load::Ready if empty => {
                let (tool, reason) = self.problems.first().cloned().unwrap_or_default();
                Some(
                    state_card(
                        IconName::TriangleAlert,
                        theme.warning,
                        &format!("{tool} could not list its tests"),
                        "",
                        &theme,
                    )
                    .child(reason_box(&reason, cx))
                    .child(Self::retry_button(cx))
                    .into_any_element(),
                )
            }
            _ if self.rows.is_empty() => Some(
                state_card(
                    IconName::SearchX,
                    theme.muted_foreground,
                    "No tests match",
                    "Change the filter to see more of them.",
                    &theme,
                )
                .into_any_element(),
            ),
            _ => None,
        }
    }

    /// Why there is nothing to list: no tool has tests here, or one has none.
    fn none_found(&self) -> String {
        if self.tools.is_empty() {
            "Vireo lists the tests of Cargo and pytest projects. Open a folder that has either."
                .to_owned()
        } else {
            format!(
                "{} lists no tests in this folder.",
                self.tools.join(" and ")
            )
        }
    }

    fn retry_button(cx: &mut Context<Self>) -> Div {
        div().mt_3().child(
            Button::new("tests-retry", "List Tests Again")
                .kind(ButtonKind::Secondary)
                .icon(IconName::RefreshCw)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(TestEvent::Discover))),
        )
    }

    /// A line over the list for each tool that could not list its tests,
    /// while others could.
    pub(super) fn render_problems(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.suite.is_empty() || self.problems.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let lines = self.problems.iter().map(|(tool, _)| {
            h_flex()
                .gap_1p5()
                .items_center()
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .with_size(zoomed(13.0))
                        .text_color(theme.warning),
                )
                .child(format!("{tool} could not list its tests"))
        });
        Some(
            v_flex()
                .mx_2()
                .mt_2()
                .px_2()
                .py_1p5()
                .gap_0p5()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.warning.opacity(0.35))
                .bg(theme.warning.opacity(0.08))
                .text_size(zoomed(12.0))
                .font_weight(FontWeight::MEDIUM)
                .children(lines)
                .into_any_element(),
        )
    }
}

/// The reason, in the code font, cut to a few lines.
fn reason_box(reason: &str, cx: &mut Context<TestPanel>) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    div()
        .mt_2()
        .w_full()
        .max_h(zoomed(160.0))
        .overflow_hidden()
        .p_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary.opacity(0.5))
        .font_family(theme.mono_font_family.clone())
        .text_size(zoomed(11.5))
        .text_color(theme.muted_foreground)
        .child(reason.to_owned())
}
