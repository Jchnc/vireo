//! The card under the list that tells why the selected test failed.

use vireo_ui::form::{Button, ButtonKind, FieldSize};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::{TestEvent, TestPanel};
use crate::testing::model::{Failure, Status};
use vireo_ui::zoom::zoomed;

/// The tallest the message grows before it scrolls.
const MESSAGE_HEIGHT: f32 = 150.0;

impl TestPanel {
    /// The failure of the selected test, with where it happened.
    pub(super) fn render_detail(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = self.selected.as_deref()?;
        let at = self.tree.find(key)?;
        // A filter may have hidden what is selected.
        if !self.rows.contains(&at) {
            return None;
        }
        let node = self.tree.node(at)?;
        let case = self.suite.cases().get(node.cases.start)?;
        let outcome = self.suite.outcome(node.cases.start);
        let failure: &Failure = outcome.failure.as_ref()?;
        if node.is_group() || outcome.status != Status::Failed {
            return None;
        }
        let theme = cx.theme().clone();
        let place = failure.place.clone();
        let title = h_flex()
            .gap_1p5()
            .items_center()
            .child(
                Icon::new(IconName::CircleX)
                    .with_size(zoomed(14.0))
                    .flex_none()
                    .text_color(theme.danger),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(case.name.clone()),
            );
        let message = div()
            .id("test-failure")
            .max_h(zoomed(MESSAGE_HEIGHT))
            .overflow_y_scroll()
            .font_family(theme.mono_font_family.clone())
            .text_size(zoomed(11.5))
            .text_color(theme.foreground)
            .child(failure.message.clone());
        let mut buttons = h_flex().gap_1().items_center();
        if let Some(place) = place {
            let path = self.path_of(&place);
            let label = format!(
                "{}:{}",
                path.file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
                place.line
            );
            buttons = buttons.child(
                Button::new("test-failure-place", label)
                    .kind(ButtonKind::Secondary)
                    .size(FieldSize::Small)
                    .icon(IconName::CornerDownRight)
                    .tooltip("Go to Where It Failed")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(TestEvent::Open {
                            path: path.clone(),
                            line: place.line as usize,
                            column: place.column as usize,
                        });
                    })),
            );
        }
        buttons = buttons.child(
            Button::new("test-failure-output", "Output")
                .kind(ButtonKind::Ghost)
                .size(FieldSize::Small)
                .icon(IconName::SquareTerminal)
                .tooltip("Show the Output of the Run")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(TestEvent::ShowOutput))),
        );
        Some(
            v_flex()
                .flex_none()
                .m_2()
                .p_2()
                .gap_1p5()
                .rounded(theme.radius + px(2.0))
                .border_1()
                .border_color(theme.danger.opacity(0.4))
                .bg(theme.danger.opacity(0.08))
                .child(title)
                .child(message)
                .child(buttons)
                .into_any_element(),
        )
    }
}
