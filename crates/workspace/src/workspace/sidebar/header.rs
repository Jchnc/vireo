//! The header every view of the left sidebar shares.
//!
//! One row, level with the tab bar: the view's title on the left and the
//! view's own tools on the right. The tools thin out into a "…" menu as the
//! sidebar narrows, so the title is never pushed out. Views are switched
//! from the view rail; with `workbench.view_rail` off a slim row of plain
//! icons under the title row switches them instead, so that the title still
//! says which folder or view this is.

use vireo_ui::form::FieldSize;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, Styled as _, div, px,
};

use vireo_ui::tool_strip::{Tool, ToolStrip};
use vireo_ui::zoom::{crisp, zoomed};

use super::Workspace;
use crate::settings;
use crate::tab_bar;

/// How many tools are drawn as buttons before the rest go to the menu.
const INLINE_TOOLS: usize = 3;
/// What the title keeps of the row, at a zoom of one, so that a name still reads.
const TITLE_ROOM: f32 = 76.0;
/// What the row's padding and the gap before the tools take, at a zoom of one.
const ROW_MARGIN: f32 = 22.0;
/// The height of the row of the switcher, at a zoom of one.
const SWITCHER_HEIGHT: f32 = 30.0;
/// The width of the accent mark under the view showing, in the switcher.
const MARK_WIDTH: f32 = 14.0;
/// The height of that mark.
const MARK_HEIGHT: f32 = 2.0;

impl Workspace {
    /// The header over the view shown: the row of `title` and `tools`, and
    /// when there is no rail the row that switches views under it.
    pub(super) fn render_sidebar_header(
        &self,
        title: SharedString,
        tools: Vec<Tool>,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let room = width.as_f32() - TITLE_ROOM - ROW_MARGIN;
        let row = h_flex()
            .h(crisp(tab_bar::height(cx)))
            .flex_none()
            .items_center()
            .gap_1()
            .pl(zoomed(12.0))
            .pr_1p5()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(zoomed(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(title),
            )
            .child(
                ToolStrip::new("sidebar-tools", tools)
                    .inline(INLINE_TOOLS)
                    .room(room),
            );
        v_flex()
            .flex_none()
            .border_b_1()
            .border_color(theme.sidebar_border)
            .child(row)
            .when(!settings::view_rail(cx), |header| {
                header.child(self.compact_switcher(cx))
            })
    }

    /// The views as plain small icons spread along the width of the
    /// sidebar, for the header of a sidebar without a rail. The view showing
    /// has an accent mark along the foot of its cell, as the tabs of the
    /// strip have.
    fn compact_switcher(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let accent = cx.theme().primary;
        let views: Vec<_> = self
            .shown_switches(cx)
            .into_iter()
            .map(|switch| {
                let shows = self.sidebar.view == switch.target;
                let cell = div()
                    .relative()
                    .flex_1()
                    .h(crisp(SWITCHER_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(switch.button(FieldSize::Small, shows, cx))
                    .when(shows, |slot| {
                        slot.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_1_2()
                                .ml(zoomed(-MARK_WIDTH / 2.0))
                                .w(zoomed(MARK_WIDTH))
                                .h(zoomed(MARK_HEIGHT))
                                .rounded_t(px(MARK_HEIGHT))
                                .bg(accent),
                        )
                    });
                let cell = switch.with_badge(cell, cx);
                switch.arrangeable(cell, cx)
            })
            .collect();
        let row = h_flex()
            .id("view-switcher")
            .w_full()
            .flex_none()
            .px_1()
            .children(views);
        Self::with_views_menu(row, cx)
    }
}
